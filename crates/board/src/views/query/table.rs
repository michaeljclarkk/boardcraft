use super::*;
use crate::store::{self, ItemGroup};
use postgres::Transaction;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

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
    pub update_count: u32,
}

#[derive(Clone)]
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

/// Accepted table reads for one host/database/schema. Authorization remains the caller's responsibility.
/// Entries are published only after the transaction that built them commits.
#[derive(Default)]
pub struct TableReadCache {
    entries: Mutex<VecDeque<PreparedTableRead>>,
}

#[derive(Clone, PartialEq, Eq)]
struct ReadKey {
    board: Uuid,
    actor: Uuid,
    input: String,
    metadata: String,
    today: String,
    // Item edits do not all increment boards.revision. Compare the narrow,
    // unfiltered revision inventory, without rebuilding ordered membership.
    items: HashMap<Uuid, (i64, i32, String, Option<Uuid>, i64)>,
}

#[derive(Clone)]
pub struct PreparedTableRead {
    key: Arc<ReadKey>,
    accepted: Arc<AcceptedTableRead>,
}

struct AcceptedTableRead {
    projection: TableProjection,
    hidden_column_ids: Vec<String>,
    rows: Vec<TableRow>,
    ordinals: HashMap<Uuid, usize>,
    reusable: bool,
}

impl TableReadCache {
    pub fn read(
        &self,
        db: &mut Transaction<'_>,
        board: BoardId,
        actor: Uuid,
        input: &TableViewQuery,
    ) -> Result<PreparedTableRead, ViewError> {
        // Metadata is small; checking it in one statement avoids reloading and
        // validating the catalogue/schema on every page. Include people because
        // their names/eligibility participate in filters and ordering.
        let metadata = db.query_one(
            "SELECT md5(jsonb_build_array(
                (SELECT revision FROM boards WHERE id=$1),
                (SELECT jsonb_agg(to_jsonb(g) ORDER BY g.id) FROM board_groups g WHERE g.board_id=$1),
                (SELECT jsonb_agg(to_jsonb(c) ORDER BY c.id) FROM board_columns c WHERE c.board_id=$1),
                (SELECT jsonb_agg(to_jsonb(l) ORDER BY l.column_id,l.key) FROM status_labels l JOIN board_columns c ON c.id=l.column_id WHERE c.board_id=$1),
                (SELECT jsonb_agg(to_jsonb(o) ORDER BY o.column_id,o.id) FROM dropdown_options o JOIN board_columns c ON c.id=o.column_id WHERE c.board_id=$1),
                (SELECT jsonb_agg(to_jsonb(v) ORDER BY v.id) FROM saved_views v WHERE v.board_id=$1 AND (v.shared OR v.created_by=$2)),
                (SELECT to_jsonb(s) FROM view_selections s WHERE s.board_id=$1 AND s.account_id=$2),
                (SELECT jsonb_agg(jsonb_build_array(a.id,a.username,a.active) ORDER BY a.id) FROM accounts a),
                (SELECT jsonb_agg(jsonb_build_array(t.id,t.name,t.revision,t.deleted) ORDER BY t.id) FROM teams t)
             )::text), (CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date::text",
            &[&board.as_uuid(), &actor],
        ).map_err(ViewError::Database)?;
        let items = db
            .query(
                "SELECT id,revision,state::int,group_id,parent_item_id,position FROM board_items WHERE board_id=$1",
                &[&board.as_uuid()],
            )
            .map_err(ViewError::Database)?
            .into_iter()
            .map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3), r.get(4), r.get(5))))
            .collect();
        let key = ReadKey {
            board: board.as_uuid(),
            actor,
            input: serde_json::to_string(input).map_err(|_| ViewError::Invalid)?,
            metadata: metadata.get(0),
            today: metadata.get(1),
            items,
        };
        // Snapshot only the bounded list of Arc handles. Database reads and
        // comparisons of large inventories must not hold the host-wide lock.
        let entries = self.entries.lock().expect("table cache").clone();
        if let Some(entry) = entries.into_iter().find(|entry| entry.key.as_ref() == &key) {
            return Ok(entry);
        }
        let mut records = Vec::new();
        let plan = plan_for_page(
            db,
            board,
            actor,
            input,
            (false, false, ""),
            Some(&mut records),
        )?;
        let reusable = plan.reusable;
        let mut roots = Vec::<Uuid>::new();
        let mut display_ids = Vec::<String>::new();
        for record in &records {
            if record.get::<_, Option<Uuid>>("parent_item_id").is_none() {
                roots.push(record.get("id"));
                display_ids.push(record.get("display_id"));
            }
        }
        let rows: Vec<_> = records.into_iter().map(row).collect();
        let ordinals = rows
            .iter()
            .enumerate()
            .map(|(ordinal, row)| (row.id, ordinal))
            .collect();
        // Reuse the materialized membership for footers as well. Rejoining
        // the ordered CTE here repeats the full projection inside the aggregate.
        let summaries = if plan.saved.kind == "table" && plan.issues.is_empty() {
            let sql = store::summary_rows_for(
                "NOT(c.id::text=ANY($4::text[]))",
                "projected.display_id",
                "JOIN unnest($2::uuid[],$3::text[]) projected(id,display_id) ON projected.id=i.id",
            );
            db.query(
                &sql,
                &[
                    &board.as_uuid(),
                    &roots,
                    &display_ids,
                    &plan.settings.hidden_column_ids,
                ],
            )
            .map_err(ViewError::Database)?
            .into_iter()
            .map(summary)
            .collect()
        } else {
            Vec::new()
        };
        let projection = projection(&plan, summaries);
        Ok(PreparedTableRead {
            key: Arc::new(key),
            accepted: Arc::new(AcceptedTableRead {
                projection,
                hidden_column_ids: plan.settings.hidden_column_ids.clone(),
                rows,
                ordinals,
                reusable,
            }),
        })
    }

    /// Call only after a successful commit. A rollback must never publish its rows.
    pub fn accept(&self, read: PreparedTableRead) {
        if !read.accepted.reusable {
            return;
        }
        let mut entries = self.entries.lock().expect("table cache");
        // Keep only one snapshot per visit. Comparing the entire inventory here
        // would make a cache hit block unrelated readers again.
        entries.retain(|entry| {
            entry.key.board != read.key.board
                || entry.key.actor != read.key.actor
                || entry.key.input != read.key.input
        });
        // Bound both the number of retained views and total row memory.
        let rows = read.accepted.rows.len();
        while !entries.is_empty()
            && (entries.len() >= 8
                || entries
                    .iter()
                    .map(|entry| entry.accepted.rows.len())
                    .sum::<usize>()
                    + rows
                    > 100_000)
        {
            entries.pop_front();
        }
        entries.push_back(read);
    }
}

impl PreparedTableRead {
    /// Same ordinals as window(), including children, without another query.
    pub fn preview_rows(&self) -> impl Iterator<Item = (&str, Option<Uuid>)> {
        self.accepted
            .rows
            .iter()
            .map(|row| (row.title.as_str(), row.parent_item_id))
    }

    pub fn hidden_column_ids(&self) -> &[String] {
        &self.accepted.hidden_column_ids
    }

    pub fn structure(&self) -> TableProjection {
        self.accepted.projection.clone()
    }

    pub fn window(
        &self,
        offset: i64,
        limit: i64,
        item: Option<Uuid>,
    ) -> Result<TablePage, ViewError> {
        validate_window(offset, limit, item)?;
        let rows = &self.accepted.rows;
        let offset = item.map_or(offset as usize, |id| {
            self.accepted.ordinals.get(&id).copied().unwrap_or(0)
        });
        let items = if let Some(id) = item {
            rows.get(offset)
                .filter(|row| row.id == id)
                .cloned()
                .into_iter()
                .collect()
        } else {
            let end = offset.saturating_add(limit as usize).min(rows.len());
            rows.get(offset..end).unwrap_or_default().to_vec()
        };
        let projection = &self.accepted.projection;
        Ok(TablePage {
            offset: offset as i64,
            board_revision: projection.board_revision,
            view_revision: projection.saved_view.revision,
            search_revision: projection.search_revision,
            items,
        })
    }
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
    reusable: bool,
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
        update_count: u32::try_from(row.get::<_, i32>("update_count")).unwrap_or(0),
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
    plan_for_page(db, board, actor, input, (false, false, ""), None)
}

fn plan_for_page(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    input: &TableViewQuery,
    (mine, include_inactive, search): (bool, bool, &str),
    records: Option<&mut Vec<postgres::Row>>,
) -> Result<Plan, ViewError> {
    let catalog = super::super::catalog::read_catalog(db, board, actor)?;
    let todo = super::super::catalog::preset_identity(board.as_uuid(), "TODO for me");
    let fallback = mine && input.view_id.is_none() && !catalog.views.iter().any(|v| v.id == todo);
    let id = match input.view_id {
        Some(id) => id,
        None if fallback => {
            catalog
                .views
                .iter()
                .find(|v| v.is_main)
                .ok_or(ViewError::Missing)?
                .id
        }
        None if mine => todo,
        None => catalog.selected_view_id,
    };
    let saved = catalog
        .views
        .into_iter()
        .find(|view| view.id == id)
        .ok_or(ViewError::Missing)?;
    if saved.settings.is_none() && input.settings.is_some() {
        return Err(rejected("view_legacy_settings"));
    }
    let mut settings = input
        .settings
        .clone()
        .or_else(|| saved.settings.clone())
        .unwrap_or_default();
    if input.settings.is_some() {
        // Imported tables store the built-in Name column as "name". Searching
        // previews the saved layout, which uses "$name" for that same column.
        for id in settings
            .column_order
            .iter_mut()
            .chain(settings.hidden_column_ids.iter_mut())
            .chain(
                settings
                    .column_widths
                    .iter_mut()
                    .map(|width| &mut width.column_id),
            )
        {
            if id == "name" {
                *id = "$name".into();
            }
        }
        validate(db, board, &settings)?;
    }
    let schema = Schema::read(db, board, &[])?;
    let mut query = Query::new(&schema, actor);
    query
        .issues
        .extend(super::super::catalog::kind_issues(&saved.kind, &settings));
    if fallback && input.settings.is_none() {
        let assigned = schema
            .columns
            .values()
            .filter(|c| {
                c.kind == "people"
                    && (c.legacy_field.as_deref() == Some("assigned")
                        || c.name.eq_ignore_ascii_case("Assigned"))
            })
            .collect::<Vec<_>>();
        settings.filters = vec![ViewFilter {
            column_id: match assigned.as_slice() {
                [c] => c.id.clone(),
                _ => "$missing:Assigned".into(),
            },
            operator: ViewFilterOperator::Contains,
            current_user: true,
            ..Default::default()
        }];
        settings.filter_mode = ViewFilterMode::All;
    }
    if !search.is_empty() {
        settings.search = search.to_owned();
    }
    let mut predicate = query.item_predicate(board, &settings, false, include_inactive);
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
        format!("array_position({keys}::text[],i.bucket)")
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
        format!("({ids}::text[])[array_position({keys}::text[],i.bucket)]")
    } else {
        "i.root_group_id".into()
    };
    // Each accepted root contributes itself and its active direct children.
    // Separate branches let both engines use equality joins for these lookups.
    let cte = format!(
        "WITH roots AS({roots}), members AS(
            SELECT r.id,r.title,r.revision,r.group_id,r.parent_item_id,r.position,r.created_at,
                   r.group_id AS root_group_id,r.root_order,r.bucket,
                   coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=r.board_id AND u.item_id=r.id AND u.parent_id IS NULL AND NOT u.deleted),0) AS update_count FROM roots r
            UNION ALL
            SELECT child.id,child.title,child.revision,child.group_id,child.parent_item_id,child.position,child.created_at,
                   r.group_id AS root_group_id,r.root_order,r.bucket,
                   coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=child.board_id AND u.item_id=child.id AND u.parent_id IS NULL AND NOT u.deleted),0) AS update_count FROM roots r
            JOIN board_items child ON child.board_id=r.board_id AND child.parent_item_id=r.id AND child.state=0
         ), ordered AS(SELECT i.id,i.title,i.revision,i.group_id,i.parent_item_id,{display} AS display_id,row_number() OVER(ORDER BY {bucket_order},i.root_order,(i.parent_item_id IS NOT NULL),i.position,i.created_at NULLS FIRST,i.id)-1 AS ordinal,i.update_count FROM members i)"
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
    let digest = format!(
        "SELECT md5({identity}::text||coalesce(string_agg(jsonb_build_array(id,revision,group_id,parent_item_id,display_id)::text,'' ORDER BY ordinal),''))::uuid AS token FROM ordered"
    );
    let fingerprint = if let Some(records) = records {
        // Both consumers share one materialized ordering. Keep a token even
        // when the filter matches nothing, without creating a phantom row.
        *records = db.query(
            &format!("{cte}, snapshot AS ({digest}) SELECT snapshot.token, ordered.* FROM snapshot LEFT JOIN ordered ON true ORDER BY ordinal"),
            &query.parameters(),
        ).map_err(ViewError::Database)?;
        let token = records[0].get("token");
        if records[0].get::<_, Option<Uuid>>("id").is_none() {
            records.clear();
        }
        token
    } else {
        db.query_one(&format!("{cte} {digest}"), &query.parameters())
            .map_err(ViewError::Database)?
            .get(0)
    };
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
        reusable: !query.time_dependent,
    })
}

pub fn table_structure(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    input: &TableViewQuery,
) -> Result<TableProjection, ViewError> {
    let mut plan = plan(db, board, actor, input)?;
    structure(db, &mut plan)
}

fn structure(db: &mut Transaction<'_>, plan: &mut Plan) -> Result<TableProjection, ViewError> {
    let mut summaries = Vec::new();
    if plan.saved.kind == "table" && plan.issues.is_empty() {
        let hidden = plan.parameter(plan.settings.hidden_column_ids.clone(), "text[]");
        let predicate = format!("NOT(c.id::text=ANY({hidden}))");
        // Join the accepted projection once. A correlated lookup of `ordered`
        // for each aggregate input repeatedly scans the complete board on pgrust.
        // `ordered` already carries the flat, source-group or status-group id;
        // the summary's root-only predicate continues to exclude children.
        let sql = store::summary_rows_for(
            &predicate,
            "projected.display_id",
            "JOIN ordered projected ON projected.id=i.id",
        );
        // The complete root predicate and footer values share the caller's snapshot.
        for row in db
            .query(&format!("{} {}", plan.cte, sql), &plan.params())
            .map_err(ViewError::Database)?
        {
            summaries.push(summary(row));
        }
    }
    Ok(projection(plan, summaries))
}

fn summary(row: postgres::Row) -> store::GroupColumnSummary {
    store::GroupColumnSummary {
        group_id: row.get(0),
        column_id: row.get(1),
        label_id: row.get(2),
        count: row.get(3),
        start: row.get(4),
        end: row.get(5),
        value: row.get(6),
    }
}

fn projection(plan: &Plan, summaries: Vec<store::GroupColumnSummary>) -> TableProjection {
    TableProjection {
        saved_view: plan.saved.clone(),
        board_revision: plan.board_revision,
        search_revision: plan.fingerprint,
        groups: plan.groups.clone(),
        view_groups: plan.view_groups.clone(),
        summaries,
        issues: plan.issues.clone(),
    }
}

fn validate_window(offset: i64, limit: i64, item: Option<Uuid>) -> Result<(), ViewError> {
    if !(0..=100_000).contains(&offset)
        || !(1..=128).contains(&limit)
        || item.is_some_and(|id| id.is_nil() || offset != 0 || limit != 1)
    {
        return Err(ViewError::Invalid);
    }
    Ok(())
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
    validate_window(offset, limit, item)?;
    TableReadCache::default()
        .read(db, board, actor, input)?
        .window(offset, limit, item)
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

/// The table pages and offsets parent items independently of expanded children.
#[expect(
    clippy::too_many_arguments,
    reason = "The table window and query scope are explicit inputs to the shared SQL plan"
)]
pub fn parent_item_page(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    input: &TableViewQuery,
    mine: bool,
    include_inactive: bool,
    search: &str,
    group: Option<&str>,
    offset: i64,
    limit: i64,
) -> Result<(TablePage, i32, Vec<String>), ViewError> {
    validate_window(offset, limit, None)?;
    let mut plan = plan_for_page(
        db,
        board,
        actor,
        input,
        (mine, include_inactive, search),
        None,
    )?;
    let group = plan.parameter(group.map(str::to_owned), "text");
    let predicate = format!("parent_item_id IS NULL AND ({group} IS NULL OR display_id={group})");
    let count = db
        .query_one(
            &format!(
                "{} SELECT count(*)::int FROM ordered WHERE {predicate}",
                plan.cte
            ),
            &plan.params(),
        )
        .map_err(ViewError::Database)?
        .get(0);
    let rows=db.query(&format!("{} SELECT * FROM ordered WHERE {predicate} ORDER BY ordinal LIMIT {limit} OFFSET {offset}",plan.cte),&plan.params()).map_err(ViewError::Database)?;
    Ok((
        TablePage {
            offset,
            board_revision: plan.board_revision,
            view_revision: plan.saved.revision,
            search_revision: plan.fingerprint,
            items: rows.into_iter().map(row).collect(),
        },
        count,
        plan.issues,
    ))
}
