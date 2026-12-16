//! Board-owned definitions and each actor's accepted selection and tab order.
//! The caller authorizes board access and owns the transaction and publication.
use super::*;
use postgres::{Row, Transaction};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ViewCatalog {
    pub views: Vec<SavedView>,
    pub selected_view_id: Uuid,
    pub board_revision: i64,
    pub selection_revision: i64,
}

pub(super) const FIELDS: &str = "id,board_id,name,filter,shared,created_by,status_values,include_empty_status,group_ids,kind,settings::text AS settings_text,revision,position,is_main";

pub(super) fn row_view(row: Row) -> Result<SavedView, ViewError> {
    Ok(SavedView {
        id: row.get("id"),
        board_id: row.get("board_id"),
        name: row.get("name"),
        filter: row.get("filter"),
        shared: row.get("shared"),
        owner: row.get("created_by"),
        filters: ViewFilters {
            status_values: row.get("status_values"),
            include_empty_status: row.get("include_empty_status"),
            group_ids: row.get("group_ids"),
        },
        kind: row.get("kind"),
        settings: row
            .get::<_, Option<String>>("settings_text")
            .map(|text| serde_json::from_str(&text).map_err(|_| ViewError::Invalid))
            .transpose()?,
        revision: row.get("revision"),
        position: row.get("position"),
        is_main: row.get("is_main"),
        issues: Vec::new(),
    })
}

fn lock_board(db: &mut Transaction<'_>, board: BoardId) -> Result<i64, ViewError> {
    db.query_opt(
        "SELECT revision FROM boards WHERE id=$1 FOR UPDATE",
        &[&board.as_uuid()],
    )
    .map_err(ViewError::Database)?
    .map(|row| row.get(0))
    .ok_or(ViewError::Missing)
}

fn visible(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
) -> Result<SavedView, ViewError> {
    let row = db.query_opt(
        &format!("SELECT {FIELDS} FROM saved_views WHERE board_id=$1 AND id=$2 AND NOT deleted AND(shared OR created_by=$3)"),
        &[&board.as_uuid(), &id, &actor],
    ).map_err(ViewError::Database)?.ok_or(ViewError::Missing)?;
    row_view(row)
}

fn increment_board(db: &mut Transaction<'_>, board: BoardId) -> Result<(), ViewError> {
    db.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )
    .map_err(ViewError::Database)?;
    Ok(())
}

fn append_position(db: &mut Transaction<'_>, board: BoardId) -> Result<i64, ViewError> {
    Ok(db
        .query_one(
            "SELECT COALESCE(max(position)+1,0) FROM saved_views WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .map_err(ViewError::Database)?
        .get(0))
}

fn allow_new(db: &mut Transaction<'_>, board: BoardId) -> Result<(), ViewError> {
    let count: i64 = db
        .query_one(
            "SELECT count(*) FROM saved_views WHERE board_id=$1 AND NOT deleted",
            &[&board.as_uuid()],
        )
        .map_err(ViewError::Database)?
        .get(0);
    if count >= 100 {
        return Err(ViewError::Validation("view_catalog_limit"));
    }
    Ok(())
}

pub(super) fn kind_issues(kind: &str, settings: &ViewSettings) -> Vec<String> {
    if kind == "map" && settings.location_column_id.is_none() {
        return vec!["Choose a Location column to configure this map.".into()];
    }
    if matches!(kind, "calendar" | "timeline" | "gantt") && settings.date_column_id.is_none() {
        return vec!["Choose a Date or Timeline column to configure this view.".into()];
    }
    if kind == "kanban"
        && (settings.status_column_id.is_none()
            || settings.group_by_column_id != settings.status_column_id)
    {
        return vec!["Choose a Status column and use the same column for Kanban grouping.".into()];
    }
    Vec::new()
}

fn definition_issues(
    db: &mut impl GenericClient,
    board: BoardId,
    actor: Uuid,
    schema: &query::Schema,
    view: &SavedView,
) -> Result<Vec<String>, ViewError> {
    let Some(settings) = &view.settings else {
        // Legacy private preferences retain their original predicates until reviewed.
        return Ok(vec!["This legacy view retains its original filters and privacy. Its settings are read-only until an explicit conversion is reviewed.".into()]);
    };
    let mut query = query::Query::new(schema, actor);
    query.where_clause(board, settings);
    query.order(settings);
    let mut issues = query.issues;
    if let Some(note) = settings
        .configuration_note
        .as_ref()
        .filter(|note| !note.trim().is_empty())
    {
        issues.push(note.clone());
    }
    issues.extend(kind_issues(&view.kind, settings));
    if view.kind == "form" {
        issues.extend(forms::issues(db, board, settings.form.as_ref())?);
    }
    for widget in &settings.chart_widgets {
        let mut query = query::Query::new(schema, actor);
        query.where_clause(board, &widget.query_settings());
        for id in [
            &widget.breakdown_column_id,
            &widget.date_column_id,
            &widget.stack_column_id,
            &widget.value_column_id,
        ]
        .into_iter()
        .flatten()
        {
            if !matches!(id.as_str(), "$name" | "$group") {
                query.column(id);
            }
        }
        issues.extend(query.issues);
        if let Some(note) = widget
            .configuration_note
            .as_ref()
            .filter(|note| !note.trim().is_empty())
        {
            issues.push(format!("{}: {note}", widget.name));
        }
    }
    let mut seen = HashSet::new();
    issues.retain(|issue| seen.insert(issue.clone()));
    Ok(issues)
}

pub(super) fn list_accepted(
    db: &mut impl GenericClient,
    board: BoardId,
    actor: Uuid,
) -> Result<Vec<SavedView>, ViewError> {
    let mut views=db.query(&format!("SELECT {FIELDS} FROM saved_views WHERE board_id=$1 AND NOT deleted AND(shared OR created_by=$2) ORDER BY position,id"), &[&board.as_uuid(),&actor]).map_err(ViewError::Database)?.into_iter().map(row_view).collect::<Result<Vec<_>,_>>()?;
    let schema = query::Schema::read(db, board, actor, &[])?;
    for view in &mut views {
        view.issues = definition_issues(db, board, actor, &schema, view)?;
    }
    Ok(views)
}

pub fn read_catalog(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
) -> Result<ViewCatalog, ViewError> {
    ensure_defaults(db, board, actor)?;
    let mut views = list_accepted(db, board, actor)?;
    let main = views
        .iter()
        .find(|view| view.is_main)
        .ok_or(ViewError::Missing)?
        .id;
    let selection = db.query_opt(
        "SELECT view_id,revision,view_order FROM view_selections WHERE board_id=$1 AND account_id=$2",
        &[&board.as_uuid(), &actor],
    ).map_err(ViewError::Database)?;
    let mut selected = main;
    let mut selection_revision = 0;
    if let Some(selection) = selection {
        let chosen: Uuid = selection.get(0);
        if views.iter().any(|view| view.id == chosen) {
            selected = chosen;
        }
        selection_revision = selection.get(1);
        let order: Vec<Uuid> = selection.get(2);
        let order = order
            .into_iter()
            .enumerate()
            .map(|(position, id)| (id, position))
            .collect::<HashMap<_, _>>();
        views.sort_by_key(|view| {
            (
                order.get(&view.id).copied().unwrap_or(usize::MAX),
                view.position,
                view.id,
            )
        });
    }
    let board_revision = db
        .query_one(
            "SELECT revision FROM boards WHERE id=$1",
            &[&board.as_uuid()],
        )
        .map_err(ViewError::Database)?
        .get(0);
    Ok(ViewCatalog {
        views,
        selected_view_id: selected,
        board_revision,
        selection_revision,
    })
}

pub fn save_board_view(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    administrator: bool,
    mut draft: VisualViewDraft,
) -> Result<SavedView, ViewError> {
    if draft.expected_revision < 0
        || draft.id.is_nil()
        || !matches!(
            draft.kind.as_str(),
            "table" | "map" | "kanban" | "calendar" | "timeline" | "gantt" | "charts" | "form"
        )
    {
        return Err(ViewError::Invalid);
    }
    let name = view_name(&draft.name)?.to_owned();
    ensure_defaults(db, board, actor)?;
    lock_board(db, board)?;
    if draft.kind == "kanban" && draft.settings.group_by_column_id.is_none() {
        draft.settings.group_by_column_id = draft.settings.status_column_id;
    }
    if draft.kind == "form" && draft.settings.form.is_none() {
        draft.settings.form = Some(forms::default_definition(db, board)?);
    }
    query::validate(db, board, actor, &draft.settings, true)?;
    let issues = kind_issues(&draft.kind, &draft.settings);
    if !issues.is_empty()
        && draft
            .settings
            .configuration_note
            .as_ref()
            .is_none_or(|note| note.trim().is_empty())
    {
        return Err(ViewError::Validation(match draft.kind.as_str() {
            "map" => "view_location",
            "kanban" => "view_kanban",
            _ => "view_date_column",
        }));
    }
    let previous = db.query_opt("SELECT board_id,created_by,shared,revision,is_main,is_preset,deleted,settings IS NULL FROM saved_views WHERE id=$1",
        &[&draft.id]).map_err(ViewError::Database)?;
    let settings = serde_json::to_string(&draft.settings).map_err(|_| ViewError::Invalid)?;
    if let Some(previous) = previous {
        if previous.get::<_, Uuid>(0) != board.as_uuid() || previous.get::<_, bool>(6) {
            return Err(ViewError::Conflict);
        }
        let owner: Uuid = previous.get(1);
        let shared: bool = previous.get(2);
        let preset: bool = previous.get(5);
        if draft.expected_revision == 0 {
            if owner != actor || preset {
                return Err(ViewError::Conflict);
            }
            return visible(db, board, actor, draft.id);
        }
        if previous.get::<_, bool>(7) {
            return Err(ViewError::Validation("view_legacy_settings"));
        }
        if (!shared && owner != actor) || (!preset && owner != actor && !administrator) {
            return Err(ViewError::Permission);
        }
        if previous.get::<_, i64>(3) != draft.expected_revision {
            return Err(ViewError::Conflict);
        }
        if previous.get::<_, bool>(4) && draft.kind != "table" {
            return Err(ViewError::Validation("view_main_kind"));
        }
        let revision = draft
            .expected_revision
            .checked_add(1)
            .ok_or(ViewError::Invalid)?;
        db.execute("UPDATE saved_views SET name=$2,kind=$3,settings=$4::text::jsonb,revision=$5 WHERE id=$1",
            &[&draft.id,&name,&draft.kind,&settings,&revision]).map_err(save_error)?;
    } else {
        if draft.expected_revision != 0 {
            return Err(ViewError::Conflict);
        }
        allow_new(db, board)?;
        let position = append_position(db, board)?;
        db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,kind,settings,revision,position) VALUES($1,$2,$3,'',$4,true,$5,$6::text::jsonb,1,$7)",
            &[&draft.id,&board.as_uuid(),&name,&actor,&draft.kind,&settings,&position]).map_err(save_error)?;
    }
    increment_board(db, board)?;
    visible(db, board, actor, draft.id)
}

pub fn duplicate_view(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    expected_revision: i64,
    new_id: Uuid,
    name: &str,
) -> Result<SavedView, ViewError> {
    let name = view_name(name)?.to_owned();
    if new_id.is_nil() || new_id == id {
        return Err(ViewError::Invalid);
    }
    ensure_defaults(db, board, actor)?;
    lock_board(db, board)?;
    if let Some(prior) = db
        .query_opt(
            "SELECT board_id,created_by,deleted,is_preset FROM saved_views WHERE id=$1",
            &[&new_id],
        )
        .map_err(ViewError::Database)?
    {
        if prior.get::<_, Uuid>(0) != board.as_uuid()
            || prior.get::<_, Uuid>(1) != actor
            || prior.get::<_, bool>(2)
            || prior.get::<_, bool>(3)
        {
            return Err(ViewError::Conflict);
        }
        return visible(db, board, actor, new_id);
    }
    let original = visible(db, board, actor, id)?;
    if original.revision != expected_revision {
        return Err(ViewError::Conflict);
    }
    allow_new(db, board)?;
    let position = append_position(db, board)?;
    // Legacy private preferences retain privacy when copied; source definitions are shared.
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,status_values,include_empty_status,group_ids,kind,settings,revision,position) SELECT $1,board_id,$2,filter,$3,shared,status_values,include_empty_status,group_ids,kind,settings,1,$4 FROM saved_views WHERE id=$5",
        &[&new_id,&name,&actor,&position,&id]).map_err(save_error)?;
    increment_board(db, board)?;
    visible(db, board, actor, new_id)
}

pub fn delete_view(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    administrator: bool,
    id: Uuid,
    expected_revision: i64,
) -> Result<bool, ViewError> {
    ensure_defaults(db, board, actor)?;
    lock_board(db, board)?;
    let original = visible(db, board, actor, id)?;
    if original.is_main {
        return Err(ViewError::Validation("view_main_delete"));
    }
    let preset: bool = db
        .query_one("SELECT is_preset FROM saved_views WHERE id=$1", &[&id])
        .map_err(ViewError::Database)?
        .get(0);
    if !preset && original.owner != actor && !administrator {
        return Err(ViewError::Permission);
    }
    if original.revision != expected_revision {
        return Err(ViewError::Conflict);
    }
    db.execute(
        "UPDATE saved_views SET deleted=true,revision=revision+1 WHERE id=$1",
        &[&id],
    )
    .map_err(ViewError::Database)?;
    db.execute("UPDATE view_selections SET view_id=(SELECT id FROM saved_views WHERE board_id=$1 AND is_main),revision=revision+1 WHERE board_id=$1 AND view_id=$2",
        &[&board.as_uuid(),&id]).map_err(ViewError::Database)?;
    increment_board(db, board)?;
    Ok(true)
}

pub fn select_view(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
) -> Result<ViewCatalog, ViewError> {
    ensure_defaults(db, board, actor)?;
    lock_board(db, board)?;
    visible(db, board, actor, id)?;
    // Source creates a revision-1 preference and increments it for the first action.
    db.execute("INSERT INTO view_selections(board_id,account_id,view_id,revision) VALUES($1,$2,$3,2) ON CONFLICT(board_id,account_id) DO UPDATE SET view_id=excluded.view_id,revision=view_selections.revision+1",
        &[&board.as_uuid(),&actor,&id]).map_err(ViewError::Database)?;
    read_catalog(db, board, actor)
}

pub fn reorder_views(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    expected_board_revision: i64,
    expected_selection_revision: Option<i64>,
    ids: &[Uuid],
) -> Result<ViewCatalog, ViewError> {
    ensure_defaults(db, board, actor)?;
    if lock_board(db, board)? != expected_board_revision {
        return Err(ViewError::Conflict);
    }
    let existing = db.query("SELECT id FROM saved_views WHERE board_id=$1 AND NOT deleted AND(shared OR created_by=$2)",
        &[&board.as_uuid(),&actor]).map_err(ViewError::Database)?.into_iter().map(|row| row.get::<_,Uuid>(0)).collect::<HashSet<_>>();
    if ids.len() != existing.len() || ids.iter().copied().collect::<HashSet<_>>() != existing {
        return Err(ViewError::Conflict);
    }
    let previous = db
        .query_opt(
            "SELECT revision FROM view_selections WHERE board_id=$1 AND account_id=$2",
            &[&board.as_uuid(), &actor],
        )
        .map_err(ViewError::Database)?
        .map_or(0, |row| row.get::<_, i64>(0));
    if expected_selection_revision.is_some_and(|expected| expected != previous) {
        return Err(ViewError::Conflict);
    }
    let revision = if previous == 0 {
        2
    } else {
        previous.checked_add(1).ok_or(ViewError::Invalid)?
    };
    db.execute("INSERT INTO view_selections(board_id,account_id,view_id,revision,view_order) VALUES($1,$2,(SELECT id FROM saved_views WHERE board_id=$1 AND is_main),$3,$4) ON CONFLICT(board_id,account_id) DO UPDATE SET revision=excluded.revision,view_order=excluded.view_order",
        &[&board.as_uuid(),&actor,&revision,&ids]).map_err(ViewError::Database)?;
    read_catalog(db, board, actor)
}

fn ensure_defaults(db: &mut Transaction<'_>, board: BoardId, actor: Uuid) -> Result<(), ViewError> {
    if actor.is_nil() {
        return Err(ViewError::Permission);
    }
    if db
        .query_opt(
            "SELECT id FROM saved_views WHERE board_id=$1 AND is_main",
            &[&board.as_uuid()],
        )
        .map_err(ViewError::Database)?
        .is_some()
    {
        return Ok(());
    }
    lock_board(db, board)?;
    if db
        .query_opt(
            "SELECT id FROM saved_views WHERE board_id=$1 AND is_main",
            &[&board.as_uuid()],
        )
        .map_err(ViewError::Database)?
        .is_some()
    {
        return Ok(());
    }
    let existing: bool = db
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM saved_views WHERE board_id=$1)",
            &[&board.as_uuid()],
        )
        .map_err(ViewError::Database)?
        .get(0);
    let schema = query::Schema::read(db, board, actor, &[])?;
    let mut definitions = if existing {
        // Repair the missing Main without interpreting or replacing accepted user definitions.
        vec![("Main table", "table", ViewSettings::default())]
    } else {
        default_views(board, &schema)
    };
    for (position, (name, kind, mut settings)) in definitions.drain(..).enumerate() {
        if name == "Charts" {
            let source_people = [
                "dev-aneesh",
                "member",
                "dev-elliot",
                "dev-mosh",
                "member2",
                "owner",
                "dev-jerry",
                "dev-bot",
                "support",
            ];
            let principals = view_principals(
                db,
                board,
                actor,
                &source_people
                    .iter()
                    .map(|id| (*id).to_owned())
                    .collect::<Vec<_>>(),
            )?;
            let unresolved = source_people
                .into_iter()
                .filter(|id| !principals.iter().any(|person| person.id == *id))
                .collect::<Vec<_>>();
            if !unresolved.is_empty() {
                if let Some(widget) = settings
                    .chart_widgets
                    .iter_mut()
                    .find(|widget| widget.id == "done-by-developer")
                {
                    widget.configuration_note = Some(format!(
                        "Review the source developer identity mappings. No local identity is mapped for: {}.",
                        unresolved.join(", ")
                    ));
                }
            }
        }
        let mut id = preset_identity(board.as_uuid(), name);
        if db
            .query_opt("SELECT id FROM saved_views WHERE id=$1", &[&id])
            .map_err(ViewError::Database)?
            .is_some()
        {
            // A user-owned collision must never be promoted, overwritten or made undeletable.
            loop {
                id = Uuid::new_v4();
                if db
                    .query_opt("SELECT id FROM saved_views WHERE id=$1", &[&id])
                    .map_err(ViewError::Database)?
                    .is_none()
                {
                    break;
                }
            }
        }
        let settings = serde_json::to_string(&settings).map_err(|_| ViewError::Invalid)?;
        // is_preset carries the source system-owner exception without creating a fictional account.
        db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,kind,settings,revision,position,is_main,is_preset) VALUES($1,$2,$3,'',$4,true,$5,$6::text::jsonb,1,$7,$8,true)",
            &[&id,&board.as_uuid(),&name,&actor,&kind,&settings,&(position as i64),&(position==0)]).map_err(save_error)?;
    }
    Ok(())
}

pub(super) fn preset_identity(board: Uuid, name: &str) -> Uuid {
    let digest = Sha256::digest(format!("{}:{name}", board.simple()).as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    // System.Guid(byte[]) reads the first three components little-endian.
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    Uuid::from_bytes(bytes)
}

fn default_views(
    board: BoardId,
    schema: &query::Schema,
) -> Vec<(&'static str, &'static str, ViewSettings)> {
    let column = |name: &str, kind: &str| {
        let matches = schema
            .columns
            .values()
            .filter(|column| {
                column.kind == kind && (column.id == name || column.name.eq_ignore_ascii_case(name))
            })
            .collect::<Vec<_>>();
        if matches.len() == 1 {
            matches[0].id.clone()
        } else {
            format!("$missing:{name}")
        }
    };
    let group = |name: &str| {
        let matches = schema
            .groups
            .iter()
            .filter(|(_, (title, _))| title.eq_ignore_ascii_case(name))
            .collect::<Vec<_>>();
        if matches.len() == 1 {
            matches[0].0.clone()
        } else {
            format!("$missing:{name}")
        }
    };
    let labels = |id: &str, names: &[&str]| {
        names
            .iter()
            .map(|name| {
                let matches = schema
                    .columns
                    .get(id)
                    .map(|column| {
                        column
                            .labels
                            .iter()
                            .filter(|label| label.name.eq_ignore_ascii_case(name))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if matches.len() == 1 {
                    matches[0].id.clone()
                } else {
                    format!("$missing:{name}")
                }
            })
            .collect::<Vec<_>>()
    };
    let assigned = column("Assigned", "people");
    let entered = column("Entered", "people");
    let notify = column("Notify", "people");
    let due = column("Due", "date");
    let priority = column("Priority", "status");
    let complexity = column("Complexity", "status");
    let status = column("Status", "status");
    let category = column("Category", "status");
    let completed = column("Completed", "date");
    let active_labels = labels(
        &status,
        &["In Backlog", "Done", "Done - Please Update", "Not Doing"],
    );
    let active_status = if active_labels.iter().any(|id| id.starts_with("$missing:")) {
        "$missing:active-work Status labels".to_owned()
    } else {
        status.clone()
    };
    let completion_labels = labels(&status, &["Done", "Done - Please Update"]);
    let completion_status = if completion_labels
        .iter()
        .any(|id| id.starts_with("$missing:"))
    {
        "$missing:completed Status labels".to_owned()
    } else {
        status.clone()
    };
    let bug_group = group("Approved Bug Fix Development");
    let feature_group = group("Approved New Feature Development");
    let layout = [
        &assigned,
        &entered,
        &notify,
        &due,
        &priority,
        &complexity,
        &status,
        &category,
        &completed,
        &active_status,
        &completion_status,
        &bug_group,
        &feature_group,
    ]
    .into_iter()
    .all(|id| !id.starts_with("$missing:"));
    let legacy = Uuid::from_u128(0x22222222_2222_4222_8222_222222222222);
    if board.as_uuid() != legacy && !layout {
        return vec![("Main table", "table", ViewSettings::default())];
    }
    let mine = |id: &str| ViewFilter {
        column_id: id.into(),
        operator: ViewFilterOperator::Contains,
        current_user: true,
        ..Default::default()
    };
    let active = || ViewFilter {
        column_id: active_status.clone(),
        operator: ViewFilterOperator::NotEquals,
        values: active_labels.clone(),
        ..Default::default()
    };
    let widgets = vec![
        ChartWidgetDefinition { id:"categories".into(),name:"Categories".into(),kind:ChartWidgetKind::Bar,breakdown_column_id:Some(category),filters:vec![active()],..Default::default() },
        ChartWidgetDefinition { id:"priority".into(),name:"Priority".into(),kind:ChartWidgetKind::Pie,breakdown_column_id:Some(priority.clone()),filters:vec![active()],..Default::default() },
        ChartWidgetDefinition { id:"approved-bug-fixes".into(),name:"Approved Bug Fixes".into(),kind:ChartWidgetKind::Number,group_ids:vec![bug_group.clone()],..Default::default() },
        ChartWidgetDefinition { id:"approved-new-features".into(),name:"Approved New Features".into(),kind:ChartWidgetKind::Number,group_ids:vec![feature_group.clone()],..Default::default() },
        ChartWidgetDefinition { id:"assigned-bug-fixes".into(),name:"Assigned Bug Fixes".into(),kind:ChartWidgetKind::Bar,group_ids:vec![bug_group],breakdown_column_id:Some(assigned.clone()),filters:vec![active()],..Default::default() },
        ChartWidgetDefinition { id:"assigned-new-features".into(),name:"Assigned New Features".into(),kind:ChartWidgetKind::Bar,group_ids:vec![feature_group],breakdown_column_id:Some(assigned.clone()),filters:vec![active()],..Default::default() },
        ChartWidgetDefinition {
            id:"done-by-developer".into(),name:"Total Done by Developer".into(),kind:ChartWidgetKind::StackedBar,date_column_id:Some(completed),stack_column_id:Some(assigned.clone()),
            filters:vec![
                ViewFilter {column_id:completion_status,operator:ViewFilterOperator::Equals,values:completion_labels,..Default::default()},
                ViewFilter {column_id:assigned.clone(),operator:ViewFilterOperator::Contains,values:["dev-aneesh","member","dev-elliot","dev-mosh","member2","owner","dev-jerry"].into_iter().map(str::to_owned).collect(),..Default::default()},
                ViewFilter {column_id:assigned.clone(),operator:ViewFilterOperator::NotContains,values:vec!["dev-bot".into(),"support".into()],..Default::default()},
            ],
            configuration_note:Some("Uses the established local mappings for seven included developers and two excluded identities. Erik Merkley and excluded Pete, Lyam Allen, Lukas Soner, Robert D. Chakma and Lincoln McConnie have no local identity; configure them explicitly if introduced.".into()),
            ..Default::default()
        },
    ];
    vec![
        ("Main table", "table", ViewSettings::default()),
        (
            "TODO for me",
            "table",
            ViewSettings {
                filters: vec![mine(&assigned)],
                ..Default::default()
            },
        ),
        (
            "Charts",
            "charts",
            ViewSettings {
                chart_widgets: widgets,
                ..Default::default()
            },
        ),
        (
            "Entered by me",
            "table",
            ViewSettings {
                filters: vec![mine(&entered)],
                ..Default::default()
            },
        ),
        (
            "Notify for me",
            "table",
            ViewSettings {
                filters: vec![mine(&notify)],
                ..Default::default()
            },
        ),
        (
            "Due Tasks",
            "table",
            ViewSettings {
                filters: vec![ViewFilter {
                    column_id: due,
                    operator: ViewFilterOperator::OnOrBefore,
                    relative_date: Some(ViewRelativeDate::Today),
                    ..Default::default()
                }],
                sorts: vec![ViewSort {
                    column_id: priority.clone(),
                    direction: ViewSortDirection::Asc,
                    ..Default::default()
                }],
                ..Default::default()
            },
        ),
        (
            "Priority View",
            "table",
            ViewSettings {
                filters: vec![mine(&assigned)],
                sorts: vec![
                    ViewSort {
                        column_id: priority,
                        direction: ViewSortDirection::Asc,
                        ..Default::default()
                    },
                    ViewSort {
                        column_id: complexity,
                        direction: ViewSortDirection::Desc,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        ),
        ("Next in line", "table", ViewSettings::default()),
    ]
}
