use super::*;
use crate::store::{self, ItemGroup};
use postgres::Transaction;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TableViewQuery {
    pub view_id: Option<Uuid>,
    pub settings: Option<ViewSettings>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TableViewGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub total_count: usize,
    pub subitem_count: usize,
    pub source_group_id: Option<String>,
    pub status_column_id: Option<Uuid>,
    pub status_label_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TableRow {
    pub id: Uuid,
    pub title: String,
    pub revision: i64,
    pub group_id: String,
    pub parent_item_id: Option<Uuid>,
}

pub struct TableProjection {
    pub saved_view: SavedView,
    pub board_revision: i64,
    pub search_revision: Uuid,
    pub groups: Vec<ItemGroup>,
    pub view_groups: Vec<TableViewGroup>,
    pub summaries: Vec<store::GroupColumnSummary>,
    pub issues: Vec<String>,
}

pub struct TablePage {
    pub offset: i64,
    pub board_revision: i64,
    pub view_revision: i64,
    pub search_revision: Uuid,
    pub items: Vec<TableRow>,
}

pub struct TableSelection {
    pub board_revision: i64,
    pub view_revision: i64,
    pub search_revision: Uuid,
    pub items: Vec<TableRow>,
}

pub struct TableRangeSelection {
    pub selection: TableSelection,
    pub groups: Vec<(String, Vec<Uuid>)>,
}

struct Plan {
    saved: SavedView,
    settings: ViewSettings,
    board_revision: i64,
    fingerprint: Uuid,
    cte: String,
    parameters: Vec<Box<dyn ToSql + Sync>>,
    groups: Vec<ItemGroup>,
    view_groups: Vec<TableViewGroup>,
    issues: Vec<String>,
}

impl Plan {
    fn params(&self) -> Vec<&(dyn ToSql + Sync)> {
        self.parameters.iter().map(|value| value.as_ref()).collect()
    }
    fn parameter<T: ToSql + Sync + 'static>(&mut self, value: T, cast: &str) -> String {
        self.parameters.push(Box::new(value));
        let id = self.parameters.len();
        self.cte
            .push_str(&format!(", bound_{id} AS(SELECT ${id}::{cast})"));
        format!("${id}::{cast}")
    }
    fn selection(&self, items: Vec<TableRow>) -> TableSelection {
        TableSelection {
            board_revision: self.board_revision,
            view_revision: self.saved.revision,
            search_revision: self.fingerprint,
            items,
        }
    }
}

fn row(row: postgres::Row) -> TableRow {
    TableRow {
        id: row.get("id"),
        title: row.get("title"),
        revision: row.get("revision"),
        group_id: row.get("group_id"),
        parent_item_id: row.get("parent_item_id"),
    }
}

fn status_id(column: Uuid, key: &str) -> String {
    format!(
        "$status:{:x}",
        Sha256::digest(format!("{column}\n{key}").as_bytes())
    )
}

fn plan(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    input: &TableViewQuery,
) -> Result<Plan, ViewError> {
    let catalog = super::super::catalog::read_catalog(db, board, actor)?;
    let id = input.view_id.unwrap_or(catalog.selected_view_id);
    let saved = catalog
        .views
        .into_iter()
        .find(|view| view.id == id)
        .ok_or(ViewError::Missing)?;
    if saved.settings.is_none() && input.settings.is_some() {
        return Err(rejected("view_legacy_settings"));
    }
    let settings = input
        .settings
        .clone()
        .or_else(|| saved.settings.clone())
        .unwrap_or_default();
    if input.settings.is_some() {
        validate(db, board, actor, &settings, false)?;
    }
    let schema = Schema::read(db, board, actor, &[])?;
    let mut query = Query::new(&schema, actor);
    query
        .issues
        .extend(super::super::catalog::kind_issues(&saved.kind, &settings));
    let mut predicate = query.where_clause(board, &settings);
    // Accepted legacy predicates retain their exact null-only blank semantics.
    if saved.settings.is_none() {
        let search = query.parameter(saved.filter.to_lowercase());
        let ids = query.parameter(saved.filters.group_ids.clone());
        let labels = query.parameter(saved.filters.status_values.clone());
        let empty = query.parameter(saved.filters.include_empty_status);
        predicate.push_str(&format!(" AND ({search}::text='' OR strpos(lower(i.title),{search})>0 OR EXISTS(SELECT 1 FROM item_cells v JOIN board_columns c ON c.id=v.column_id AND c.kind='tags' AND c.state=0 CROSS JOIN LATERAL unnest(v.label_ids) tag WHERE v.board_id=i.board_id AND v.item_id=i.id AND strpos(lower('#'||tag),{search})>0)) AND(cardinality({ids}::text[])=0 OR i.group_id=ANY({ids})) AND(NOT({empty}::boolean OR cardinality({labels}::text[])>0) OR EXISTS(SELECT 1 FROM board_columns c LEFT JOIN item_cells v ON v.board_id=c.board_id AND v.column_id=c.id AND v.item_id=i.id WHERE c.id=(SELECT id FROM board_columns WHERE board_id=i.board_id AND kind='status' AND state=0 ORDER BY position,id LIMIT 1) AND CASE WHEN {empty} THEN v.value IS NULL ELSE v.value=ANY({labels}) END))"));
    }
    let order = query.order(&settings);
    if !query.issues.is_empty() {
        predicate = format!("({predicate}) AND FALSE");
    }
    let bucket = if settings.presentation != ViewPresentation::Flat {
        settings
            .group_by_column_id
            .map(|id| query.status_bucket(id))
    } else {
        None
    };
    let roots = format!(
        "SELECT i.*,row_number() OVER(ORDER BY {order}) AS root_order,{} AS bucket FROM board_items i WHERE {predicate}",
        bucket.clone().unwrap_or_else(|| "i.group_id".into())
    );
    let counts=db.query(&format!("WITH roots AS({roots}) SELECT r.group_id,count(DISTINCT r.id)::bigint,count(child.id)::bigint FROM roots r LEFT JOIN board_items child ON child.board_id=r.board_id AND child.parent_item_id=r.id AND child.state=0 GROUP BY r.group_id"),&query.parameters()).map_err(ViewError::Database)?;
    let counts = counts
        .into_iter()
        .map(|row| {
            (
                row.get::<_, String>(0),
                (row.get::<_, i64>(1) as usize, row.get::<_, i64>(2) as usize),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut groups = Vec::new();
    for record in db.query("SELECT id,name,colour,revision FROM board_groups WHERE board_id=$1 AND active AND NOT deleted ORDER BY position,id",&[&board.as_uuid()]).map_err(ViewError::Database)? {
        let id:String=record.get(0);let count=counts.get(&id).copied().unwrap_or_default();
        groups.push(ItemGroup{id:id.clone(),name:record.get(1),colour:record.get(2),revision:record.get(3),collapsed:settings.collapsed_group_ids.contains(&id),item_count:count.0+count.1,subitem_count:count.1,items:Vec::new()});
    }
    if groups.len() > 500 || groups.iter().map(|group| group.item_count).sum::<usize>() > 100_000 {
        return Err(rejected("view_table_limit"));
    }
    let mut view_groups = Vec::new();
    let mut keys = Vec::new();
    if let Some(column) = settings.group_by_column_id.filter(|_| bucket.is_some()) {
        let rows=db.query(&format!("WITH roots AS({roots}) SELECT r.bucket,count(DISTINCT r.id)::bigint,count(child.id)::bigint FROM roots r LEFT JOIN board_items child ON child.board_id=r.board_id AND child.parent_item_id=r.id AND child.state=0 GROUP BY r.bucket"),&query.parameters()).map_err(ViewError::Database)?;
        let counts = rows
            .into_iter()
            .map(|row| {
                (
                    row.get::<_, String>(0),
                    (row.get::<_, i64>(1) as usize, row.get::<_, i64>(2) as usize),
                )
            })
            .collect::<BTreeMap<_, _>>();
        if query.issues.is_empty() {
            let labels = &schema
                .columns
                .get(&column.to_string())
                .ok_or(ViewError::Invalid)?
                .labels;
            keys.extend(
                labels
                    .iter()
                    .filter(|label| label.active && !label.name.is_empty() && label.id != "empty")
                    .map(|label| label.id.clone()),
            );
            keys.extend(
                counts
                    .keys()
                    .filter(|key| {
                        !key.is_empty()
                            && !labels.iter().any(|label| {
                                label.active
                                    && label.id == **key
                                    && !label.name.is_empty()
                                    && label.id != "empty"
                            })
                    })
                    .cloned(),
            );
            keys.push(String::new());
            for key in &keys {
                let label = labels
                    .iter()
                    .find(|label| label.id == if key.is_empty() { "empty" } else { key });
                let count = counts.get(key).copied().unwrap_or_default();
                view_groups.push(TableViewGroup {
                    id: status_id(column, key),
                    name: label.filter(|label| !label.name.is_empty()).map_or_else(
                        || {
                            if key.is_empty() {
                                "Blank".into()
                            } else {
                                key.clone()
                            }
                        },
                        |label| label.name.clone(),
                    ),
                    color: label.map_or_else(|| "#c4c4c4".into(), |label| label.color.clone()),
                    total_count: count.0,
                    subitem_count: count.1,
                    source_group_id: None,
                    status_column_id: Some(column),
                    status_label_id: (!key.is_empty()).then(|| key.clone()),
                });
            }
            if settings.group_by_status_sort == ViewStatusSort::Alphabetical {
                view_groups.sort_by_key(|group| group.name.to_lowercase());
            }
            if settings.group_by_direction == ViewSortDirection::Desc {
                view_groups.reverse();
            }
            if !settings.show_empty_groups {
                view_groups.retain(|group| group.total_count > 0);
            }
            keys = view_groups
                .iter()
                .map(|group| group.status_label_id.clone().unwrap_or_default())
                .collect();
        }
    } else {
        view_groups = groups
            .iter()
            .map(|group| TableViewGroup {
                id: group.id.clone(),
                name: group.name.clone(),
                color: group.colour.clone(),
                total_count: group.item_count - group.subitem_count,
                subitem_count: group.subitem_count,
                source_group_id: Some(group.id.clone()),
                status_column_id: None,
                status_label_id: None,
            })
            .collect();
        keys = view_groups.iter().map(|group| group.id.clone()).collect();
    }
    let flat = settings.presentation == ViewPresentation::Flat;
    let bucket_order = if flat {
        "0".into()
    } else {
        let keys = query.parameter(keys.clone());
        format!("array_position({keys}::text[],r.bucket)")
    };
    let display = if flat {
        "'$all'::text".into()
    } else if settings.group_by_column_id.is_some() {
        let ids = query.parameter(
            view_groups
                .iter()
                .map(|group| group.id.clone())
                .collect::<Vec<_>>(),
        );
        let keys = query.parameter(keys);
        format!("({ids}::text[])[array_position({keys}::text[],r.bucket)]")
    } else {
        "r.group_id".into()
    };
    let cte = format!(
        "WITH roots AS({roots}), ordered AS(SELECT i.id,i.title,i.revision,i.group_id,i.parent_item_id,{display} AS display_id,row_number() OVER(ORDER BY {bucket_order},r.root_order,(i.parent_item_id IS NOT NULL),i.position,i.created_at NULLS FIRST,i.id)-1 AS ordinal FROM roots r JOIN board_items i ON i.board_id=r.board_id AND (i.id=r.id OR i.parent_item_id=r.id) AND i.state=0)"
    );
    let today: String = db
        .query_one(
            "SELECT (CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date::text",
            &[],
        )
        .map_err(ViewError::Database)?
        .get(0);
    let identity = query.parameter(
        serde_json::to_string(&(
            saved.id,
            saved.revision,
            &settings,
            &saved.filter,
            &saved.filters,
            &view_groups,
            today,
        ))
        .map_err(|_| ViewError::Invalid)?,
    );
    let fingerprint=db.query_one(&format!("{cte} SELECT md5({identity}::text||coalesce(string_agg(jsonb_build_array(id,revision,group_id,parent_item_id,display_id)::text,'' ORDER BY ordinal),''))::uuid FROM ordered"),&query.parameters()).map_err(ViewError::Database)?.get(0);
    // Every statement uses all bound parameters, including the accepted projection identity.
    let cte = format!("{cte}, identity AS(SELECT {identity}::text AS value)");
    let mut issues = query.issues.clone();
    if saved.settings.is_none() {
        issues.extend(saved.issues.clone());
    }
    Ok(Plan {
        saved,
        settings,
        board_revision: catalog.board_revision,
        fingerprint,
        cte,
        parameters: query.parameters,
        groups,
        view_groups,
        issues,
    })
}

pub fn table_structure(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    input: &TableViewQuery,
) -> Result<TableProjection, ViewError> {
    let mut plan = plan(db, board, actor, input)?;
    let mut summaries = Vec::new();
    if plan.saved.kind == "table" && plan.issues.is_empty() {
        let hidden = plan.parameter(plan.settings.hidden_column_ids.clone(), "text[]");
        let predicate = format!("i.id IN(SELECT id FROM roots) AND NOT(c.id::text=ANY({hidden}))");
        let group_key = if plan.settings.presentation == ViewPresentation::Flat {
            "'$all'::text"
        } else {
            "(SELECT display_id FROM ordered WHERE id=i.id)"
        };
        let sql = store::summary_rows_for(&predicate, group_key);
        // The complete root predicate and footer values share the caller's snapshot.
        for row in db
            .query(&format!("{} {}", plan.cte, sql), &plan.params())
            .map_err(ViewError::Database)?
        {
            summaries.push(store::GroupColumnSummary {
                group_id: row.get(0),
                column_id: row.get(1),
                label_id: row.get(2),
                count: row.get(3),
                start: row.get(4),
                end: row.get(5),
                value: row.get(6),
            });
        }
    }
    Ok(TableProjection {
        saved_view: plan.saved,
        board_revision: plan.board_revision,
        search_revision: plan.fingerprint,
        groups: plan.groups,
        view_groups: plan.view_groups,
        summaries,
        issues: plan.issues,
    })
}

pub fn table_window(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    input: &TableViewQuery,
    offset: i64,
    limit: i64,
    item: Option<Uuid>,
) -> Result<TablePage, ViewError> {
    if !(0..=100_000).contains(&offset)
        || !(1..=128).contains(&limit)
        || item.is_some_and(|id| id.is_nil() || offset != 0 || limit != 1)
    {
        return Err(ViewError::Invalid);
    }
    let mut plan = plan(db, board, actor, input)?;
    let offset_sql = plan.parameter(offset, "bigint");
    let limit_sql = plan.parameter(limit, "bigint");
    let restriction = item
        .map(|item| {
            let item = plan.parameter(item, "uuid");
            format!("WHERE id={item}")
        })
        .unwrap_or_default();
    let sql = if item.is_some() {
        format!(
            "{} SELECT * FROM ordered {restriction} ORDER BY ordinal LIMIT {limit_sql} OFFSET {offset_sql}",
            plan.cte
        )
    } else {
        format!(
            "{} SELECT * FROM ordered ORDER BY ordinal OFFSET {offset_sql} LIMIT {limit_sql}",
            plan.cte
        )
    };
    let rows = db
        .query(&sql, &plan.params())
        .map_err(ViewError::Database)?;
    let offset = if item.is_some() {
        rows.first().map_or(0, |row| row.get(6))
    } else {
        offset
    };
    Ok(TablePage {
        offset,
        board_revision: plan.board_revision,
        view_revision: plan.saved.revision,
        search_revision: plan.fingerprint,
        items: rows.into_iter().map(row).collect(),
    })
}

pub fn table_group_selection(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    input: &TableViewQuery,
    group: &str,
) -> Result<TableSelection, ViewError> {
    let mut plan = plan(db, board, actor, input)?;
    if !(plan.settings.presentation == ViewPresentation::Flat && group == "$all")
        && !plan.view_groups.iter().any(|entry| entry.id == group)
    {
        return Err(ViewError::Missing);
    }
    let group = plan.parameter(group.to_owned(), "text");
    let rows=db.query(&format!("{} SELECT * FROM ordered WHERE parent_item_id IS NULL AND display_id={group} ORDER BY ordinal LIMIT 10001",plan.cte),&plan.params()).map_err(ViewError::Database)?;
    if rows.len() > 10_000 {
        return Err(rejected("view_selection_limit"));
    }
    Ok(plan.selection(rows.into_iter().map(row).collect()))
}

pub fn table_range_selection(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    input: &TableViewQuery,
    anchor: Uuid,
    target: Uuid,
) -> Result<TableRangeSelection, ViewError> {
    if anchor.is_nil() || target.is_nil() {
        return Err(ViewError::Invalid);
    }
    let mut plan = plan(db, board, actor, input)?;
    let ids = plan.parameter(vec![anchor, target], "uuid[]");
    let endpoints = db
        .query(
            &format!(
                "{} SELECT parent_item_id FROM ordered WHERE id=ANY({ids})",
                plan.cte
            ),
            &plan.params(),
        )
        .map_err(ViewError::Database)?;
    if endpoints.len() != if anchor == target { 1 } else { 2 } {
        return Err(ViewError::Missing);
    }
    let parent: Option<Uuid> = endpoints[0].get(0);
    if endpoints
        .iter()
        .any(|row| row.get::<_, Option<Uuid>>(0) != parent)
    {
        return Err(rejected("selection_parent"));
    }
    let parent = plan.parameter(parent, "uuid");
    let rows=db.query(&format!("{}, bounds AS(SELECT min(ordinal) AS first,max(ordinal) AS last FROM ordered WHERE id=ANY({ids})) SELECT ordered.* FROM ordered,bounds WHERE parent_item_id IS NOT DISTINCT FROM {parent} AND ordinal BETWEEN first AND last ORDER BY ordinal LIMIT 10001",plan.cte),&plan.params()).map_err(ViewError::Database)?;
    if rows.len() > 10_000 {
        return Err(rejected("view_selection_limit"));
    }
    let touched = rows
        .iter()
        .map(|row| row.get::<_, String>(5))
        .collect::<HashSet<_>>();
    let mut groups = Vec::new();
    if endpoints[0].get::<_, Option<Uuid>>(0).is_none() {
        let mut touched = touched.into_iter().collect::<Vec<_>>();
        touched.sort_by_key(|group| {
            plan.view_groups
                .iter()
                .position(|entry| entry.id == *group)
                .unwrap_or(0)
        });
        for group in touched {
            let group_parameter = plan.parameter(group.clone(), "text");
            let members=db.query(&format!("{} SELECT id FROM ordered WHERE parent_item_id IS NULL AND display_id={group_parameter} ORDER BY ordinal LIMIT 10001",plan.cte),&plan.params()).map_err(ViewError::Database)?;
            if members.len() > 10_000 {
                return Err(rejected("view_selection_limit"));
            }
            groups.push((group, members.into_iter().map(|row| row.get(0)).collect()));
        }
    }
    Ok(TableRangeSelection {
        selection: plan.selection(rows.into_iter().map(row).collect()),
        groups,
    })
}
