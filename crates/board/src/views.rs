//! Saved views are a named, shared-or-personal presentation of one board.
//! Quick-filter choices retain their meaning when a view is reopened.
use crate::BoardId;
use postgres::{GenericClient, error::SqlState};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod forms;
mod query;
mod settings;
pub use forms::{
    BoardFormResult, BoardFormUpload, FormAnswerInput, FormError, SubmitBoardForm,
    submit_board_form,
};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ChartPoint {
    pub key: String,
    pub label: String,
    pub value: f64,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ChartSeries {
    pub id: String,
    pub name: String,
    pub color: String,
    pub points: Vec<ChartPoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ChartWidgetResult {
    pub id: String,
    pub name: String,
    pub kind: ChartWidgetKind,
    pub total: f64,
    pub matched_items: usize,
    pub plotted_items: usize,
    pub series: Vec<ChartSeries>,
    pub issues: Vec<String>,
    pub map_points: Option<Vec<MapPoint>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ChartReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i64,
    pub saved_view: SavedView,
    pub board_revision: i64,
    pub evaluated_at: String,
    pub time_zone: String,
    pub policy: String,
    pub widgets: Vec<ChartWidgetResult>,
}

pub fn chart_report(
    db: &mut impl GenericClient,
    board: BoardId,
    account: Uuid,
    view: Uuid,
    query: VisualQuery,
) -> Result<ChartReport, ViewError> {
    let saved = list(db, board, account)?
        .into_iter()
        .find(|saved| saved.id == view && saved.kind == "charts")
        .ok_or(ViewError::Missing)?;
    let preview = query.settings.is_some();
    let settings = query
        .settings
        .or_else(|| saved.settings.clone())
        .ok_or(ViewError::Invalid)?;
    query::chart_report(db, board, account, saved, &settings, preview)
}
pub use query::{view_facets, view_principals};
pub use settings::*;

pub const VIEW_LIMIT: i64 = 200;
pub const FILTER_LIMIT: usize = 240;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SavedView {
    pub issues: Vec<String>,
    pub id: Uuid,
    pub name: String,
    pub filter: String,
    pub shared: bool,
    pub owner: Uuid,
    pub filters: ViewFilters,
    pub kind: String,
    pub settings: Option<ViewSettings>,
    pub revision: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewFilters {
    pub status_values: Vec<String>,
    pub include_empty_status: bool,
    pub group_ids: Vec<String>,
}

#[derive(Debug)]
pub enum ViewError {
    Invalid,
    Validation(&'static str),
    FormInvalid(String),
    Conflict,
    Missing,
    Permission,
    Database(postgres::Error),
}

/// SavedBoardView.Name is trimmed, nonblank and at most 160 UTF-16 units.
pub fn view_name(raw: &str) -> Result<&str, ViewError> {
    let name = raw.trim();
    if name.is_empty() || name.encode_utf16().nth(160).is_some() {
        Err(ViewError::Invalid)
    } else {
        Ok(name)
    }
}

/// The filter is stored trimmed. An empty filter shows every item.
pub fn view_filter(raw: &str) -> Result<&str, ViewError> {
    let filter = raw.trim();
    if filter.encode_utf16().nth(FILTER_LIMIT).is_some() {
        Err(ViewError::Invalid)
    } else {
        Ok(filter)
    }
}

/// Shared views plus the caller's personal views, in stable name order.
pub fn list(
    db: &mut impl GenericClient,
    board: BoardId,
    account: Uuid,
) -> Result<Vec<SavedView>, ViewError> {
    db.query(
        "SELECT id, name, filter, shared, created_by, status_values, include_empty_status, group_ids, kind, settings::text, revision FROM saved_views
         WHERE board_id=$1 AND (shared OR created_by=$2)
         ORDER BY lower(name), id LIMIT $3",
        &[&board.as_uuid(), &account, &VIEW_LIMIT],
    )
    .map_err(ViewError::Database)?
    .into_iter()
    .map(|row| {
        Ok(SavedView {
            issues: Vec::new(),
            id: row.get(0),
            name: row.get(1),
            filter: row.get(2),
            shared: row.get(3),
            owner: row.get(4),
            filters: ViewFilters {
                status_values: row.get(5),
                include_empty_status: row.get(6),
                group_ids: row.get(7),
            },
            kind: row.get(8),
            settings: row.get::<_, Option<String>>(9).map(|raw| serde_json::from_str(&raw).map_err(|_| ViewError::Invalid)).transpose()?,
            revision: row.get(10),
        })
    })
    .collect::<Result<Vec<_>,_>>()
    .and_then(|mut views| {
        for view in &mut views {
            if view.kind=="form" { view.issues=forms::issues(db,board,view.settings.as_ref().and_then(|settings|settings.form.as_ref()))?; }
        }
        Ok(views)
    })
}

/// The caller has already been authorized to read this board. A personal view
/// belongs to the caller; sharing is an explicit later workflow.
pub fn create(
    db: &mut impl GenericClient,
    board: BoardId,
    id: Uuid,
    name: &str,
    filter: &str,
    owner: Uuid,
) -> Result<SavedView, ViewError> {
    create_with_filters(db, board, id, name, filter, owner, ViewFilters::default())
}

pub fn create_with_filters(
    db: &mut impl GenericClient,
    board: BoardId,
    id: Uuid,
    name: &str,
    filter: &str,
    owner: Uuid,
    mut filters: ViewFilters,
) -> Result<SavedView, ViewError> {
    let name = view_name(name)?;
    let filter = view_filter(filter)?;
    validate_filters(db, board, &mut filters)?;
    db.execute(
        "INSERT INTO saved_views(id, board_id, name, filter, created_by, shared, status_values, include_empty_status, group_ids)
         VALUES ($1,$2,$3,$4,$5,false,$6,$7,$8)",
        &[&id, &board.as_uuid(), &name, &filter, &owner, &filters.status_values, &filters.include_empty_status, &filters.group_ids],
    )
    .map_err(save_error)?;
    Ok(SavedView {
        id,
        issues: Vec::new(),
        name: name.to_owned(),
        filter: filter.to_owned(),
        shared: false,
        owner,
        filters,
        kind: "table".into(),
        settings: None,
        revision: 1,
    })
}

fn validate_filters(
    db: &mut impl GenericClient,
    board: BoardId,
    filters: &mut ViewFilters,
) -> Result<(), ViewError> {
    if filters.status_values.len() > 256
        || filters.group_ids.len() > 256
        || (filters.include_empty_status && !filters.status_values.is_empty())
    {
        return Err(ViewError::Invalid);
    }
    filters.status_values.sort();
    filters.status_values.dedup();
    filters.group_ids.sort();
    filters.group_ids.dedup();
    let valid: bool = db.query_one(
        "SELECT NOT EXISTS(SELECT 1 FROM unnest($1::text[]) AS wanted(value) WHERE NOT EXISTS(SELECT 1 FROM status_labels s JOIN board_columns c ON c.id=s.column_id WHERE c.board_id=$3 AND s.key=wanted.value AND s.key<>'empty'))
         AND NOT EXISTS(SELECT 1 FROM unnest($2::text[]) AS wanted(value) WHERE NOT EXISTS(SELECT 1 FROM board_groups g WHERE g.board_id=$3 AND g.id=wanted.value AND g.active))",
        &[&filters.status_values, &filters.group_ids, &board.as_uuid()],
    ).map_err(ViewError::Database)?.get(0);
    if !valid {
        return Err(ViewError::Invalid);
    }
    Ok(())
}

fn save_error(error: postgres::Error) -> ViewError {
    match error.code() {
        Some(code) if code == &SqlState::UNIQUE_VIOLATION => ViewError::Conflict,
        _ => ViewError::Database(error),
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapViewDraft {
    pub id: Uuid,
    pub name: String,
    pub expected_revision: i64,
    pub settings: ViewSettings,
}

/// The caller authorizes board writes and runs this inside its transaction.
pub fn save_map(
    db: &mut impl GenericClient,
    board: BoardId,
    owner: Uuid,
    administrator: bool,
    draft: MapViewDraft,
) -> Result<SavedView, ViewError> {
    save_visual(db, board, owner, administrator, draft, "map")
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualViewDraft {
    pub id: Uuid,
    pub name: String,
    pub expected_revision: i64,
    pub kind: String,
    pub settings: ViewSettings,
}

pub fn save_visual_view(
    db: &mut impl GenericClient,
    board: BoardId,
    owner: Uuid,
    administrator: bool,
    mut draft: VisualViewDraft,
) -> Result<SavedView, ViewError> {
    if !matches!(
        draft.kind.as_str(),
        "kanban" | "calendar" | "timeline" | "gantt" | "charts" | "form"
    ) {
        return Err(ViewError::Invalid);
    }
    if draft.kind == "kanban" && draft.settings.group_by_column_id.is_none() {
        draft.settings.group_by_column_id = draft.settings.status_column_id;
    }
    save_visual(
        db,
        board,
        owner,
        administrator,
        MapViewDraft {
            id: draft.id,
            name: draft.name,
            expected_revision: draft.expected_revision,
            settings: draft.settings,
        },
        &draft.kind,
    )
}

fn save_visual(
    db: &mut impl GenericClient,
    board: BoardId,
    owner: Uuid,
    administrator: bool,
    mut draft: MapViewDraft,
    kind: &str,
) -> Result<SavedView, ViewError> {
    if draft.id.is_nil() || draft.expected_revision < 0 {
        return Err(ViewError::Invalid);
    }
    let name = view_name(&draft.name)?.to_owned();
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR UPDATE",
        &[&board.as_uuid()],
    )
    .map_err(ViewError::Database)?
    .ok_or(ViewError::Missing)?;
    let previous = db
        .query_opt(
            "SELECT board_id,created_by,shared,kind,revision FROM saved_views WHERE id=$1",
            &[&draft.id],
        )
        .map_err(ViewError::Database)?;
    if let Some(previous) = &previous {
        if previous.get::<_, Uuid>(0) != board.as_uuid() {
            return Err(ViewError::Conflict);
        }
        if previous.get::<_, Uuid>(1) != owner && !administrator {
            return Err(ViewError::Permission);
        }
        // Never turn a personal definition into a board-wide view incidentally.
        if !previous.get::<_, bool>(2) {
            return Err(ViewError::Conflict);
        }
        if previous.get::<_, String>(3) != kind {
            return Err(ViewError::Conflict);
        }
        // Retry a lost create response using the same identity, as the reference app does.
        if draft.expected_revision == 0 {
            if previous.get::<_, Uuid>(1) != owner {
                return Err(ViewError::Conflict);
            }
            return list(db, board, owner)?
                .into_iter()
                .find(|view| view.id == draft.id)
                .ok_or(ViewError::Missing);
        }
        if previous.get::<_, i64>(4) != draft.expected_revision {
            return Err(ViewError::Conflict);
        }
    } else {
        if draft.expected_revision != 0 {
            return Err(ViewError::Conflict);
        }
        let count: i64 = db
            .query_one(
                "SELECT count(*) FROM saved_views WHERE board_id=$1",
                &[&board.as_uuid()],
            )
            .map_err(ViewError::Database)?
            .get(0);
        if count >= 100 {
            return Err(ViewError::Invalid);
        }
    }
    if kind == "form" && draft.settings.form.is_none() {
        draft.settings.form = Some(forms::default_definition(db, board)?);
    }
    query::validate(db, board, owner, &draft.settings, true)?;
    if draft
        .settings
        .configuration_note
        .as_ref()
        .is_none_or(|note| note.trim().is_empty())
    {
        if kind == "map" && draft.settings.location_column_id.is_none() {
            return Err(ViewError::Validation("view_location"));
        }
        if kind == "kanban"
            && (draft.settings.status_column_id.is_none()
                || draft.settings.group_by_column_id != draft.settings.status_column_id)
        {
            return Err(ViewError::Validation("view_kanban"));
        }
        if matches!(kind, "calendar" | "timeline" | "gantt")
            && draft.settings.date_column_id.is_none()
        {
            return Err(ViewError::Validation("view_date_column"));
        }
    }
    let revision = if previous.is_some() {
        draft
            .expected_revision
            .checked_add(1)
            .ok_or(ViewError::Invalid)?
    } else {
        1
    };
    let settings = serde_json::to_string(&draft.settings).map_err(|_| ViewError::Invalid)?;
    db.execute(
        "INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,kind,revision,settings)
         VALUES($1,$2,$3,'',$4,true,$7,$5,$6::text::jsonb)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,revision=excluded.revision,settings=excluded.settings",
        &[&draft.id,&board.as_uuid(),&name,&owner,&revision,&settings,&kind],
    ).map_err(save_error)?;
    db.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )
    .map_err(ViewError::Database)?;
    Ok(SavedView {
        id: draft.id,
        issues: if kind == "form" {
            forms::issues(db, board, draft.settings.form.as_ref())?
        } else {
            Vec::new()
        },
        name,
        filter: String::new(),
        shared: true,
        owner: previous.as_ref().map_or(owner, |previous| previous.get(1)),
        filters: ViewFilters::default(),
        kind: kind.into(),
        settings: Some(draft.settings),
        revision,
    })
}

pub type VisualQuery = MapQuery;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserWeekStart {
    #[default]
    Monday,
    Sunday,
}

pub struct VisualContext {
    pub today: String,
    pub time_zone: String,
    pub week_start: UserWeekStart,
}

#[derive(Debug, Serialize)]
pub struct KanbanLane {
    pub id: String,
    pub name: String,
    pub color: String,
    pub total: usize,
}

#[derive(Debug, Serialize)]
pub struct VisualItem {
    pub id: Uuid,
    pub name: String,
    pub revision: i64,
    pub group_id: String,
    pub status_label_id: Option<String>,
    pub people: Vec<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub color: String,
}

#[derive(Debug, Serialize)]
pub struct VisualReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i64,
    pub saved_view: SavedView,
    pub board_revision: i64,
    pub matched_items: usize,
    pub lanes: Vec<KanbanLane>,
    pub cards: Vec<VisualItem>,
    pub people_column_id: Option<Uuid>,
    pub people_column_name: Option<String>,
    pub issues: Vec<String>,
    pub today: String,
    pub time_zone: String,
    pub week_start: UserWeekStart,
}

pub fn visual_report(
    db: &mut impl GenericClient,
    board: BoardId,
    account: Uuid,
    view: Uuid,
    query: VisualQuery,
    context: VisualContext,
) -> Result<VisualReport, ViewError> {
    let saved = list(db, board, account)?
        .into_iter()
        .find(|saved| {
            saved.id == view
                && matches!(
                    saved.kind.as_str(),
                    "kanban" | "calendar" | "timeline" | "gantt"
                )
        })
        .ok_or(ViewError::Missing)?;
    let preview = query.settings.is_some();
    let settings = query
        .settings
        .or_else(|| saved.settings.clone())
        .ok_or(ViewError::Invalid)?;
    query::visual_report(db, board, account, saved, &settings, preview, context)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateKanbanItem {
    pub id: Uuid,
    pub expected_view_revision: i64,
    pub name: String,
    pub status_label_id: Option<String>,
}

/// Initialize the lane before the caller runs the normal item-created automation.
pub fn create_kanban_item(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    account: Uuid,
    view: Uuid,
    input: CreateKanbanItem,
) -> Result<crate::store::GroupItem, ViewError> {
    use crate::{ItemId, columns, store};
    let item = ItemId::new(input.id).ok_or(ViewError::Invalid)?;
    if view.is_nil() || input.expected_view_revision < 1 {
        return Err(ViewError::Invalid);
    }
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR SHARE",
        &[&board.as_uuid()],
    )
    .map_err(ViewError::Database)?
    .ok_or(ViewError::Missing)?;
    db.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&input.id.to_string()],
    )
    .map_err(ViewError::Database)?;
    if let Some(prior) = db.query_opt("SELECT board_id,created_by,parent_item_id,group_id,title,revision FROM board_items WHERE id=$1 FOR UPDATE", &[&input.id]).map_err(ViewError::Database)? {
        if prior.get::<_,Uuid>(0) != board.as_uuid() || prior.get::<_,Option<Uuid>>(1) != Some(account)
            || prior.get::<_,Option<Uuid>>(2).is_some() {
            return Err(ViewError::Conflict);
        }
        return Ok(store::GroupItem { created:false, group_id:prior.get(3), item:store::StoredItem {
            id:item,title:prior.get(4),revision:prior.get(5),parent_item_id:None,
        }});
    }
    let saved = list(db, board, account)?
        .into_iter()
        .find(|saved| saved.id == view && saved.kind == "kanban")
        .ok_or(ViewError::Missing)?;
    if saved.revision != input.expected_view_revision {
        return Err(ViewError::Conflict);
    }
    let settings = saved.settings.ok_or(ViewError::Invalid)?;
    let column = settings.status_column_id.ok_or(ViewError::Invalid)?;
    if settings.group_by_column_id != Some(column) {
        return Err(ViewError::Invalid);
    }
    if let Some(label) = &input.status_label_id
        && (label == "empty"
            || db
                .query_opt(
                    "SELECT 1 FROM status_labels WHERE column_id=$1 AND key=$2 AND state=0",
                    &[&column, label],
                )
                .map_err(ViewError::Database)?
                .is_none())
    {
        return Err(ViewError::Invalid);
    }
    let groups = db.query("SELECT id FROM board_groups WHERE board_id=$1 AND active AND NOT deleted ORDER BY position,id", &[&board.as_uuid()]).map_err(ViewError::Database)?
        .into_iter().map(|row|row.get::<_,String>(0)).collect::<Vec<_>>();
    if settings.group_ids.iter().any(|id| !groups.contains(id)) {
        return Err(ViewError::Validation("view_resource"));
    }
    let group = groups
        .into_iter()
        .find(|id| settings.group_ids.is_empty() || settings.group_ids.contains(id))
        .ok_or(ViewError::Invalid)?;
    let saved = store::create_group_item(db, board, &group, item, account, &input.name).map_err(
        |error| match error {
            store::CreateError::Database(error) => ViewError::Database(error),
            store::CreateError::Collision => ViewError::Conflict,
            _ => ViewError::Invalid,
        },
    )?;
    columns::set_status_automatic(
        db,
        board,
        column,
        item,
        saved.item.revision,
        input.status_label_id,
    )
    .map_err(|error| match error {
        columns::Error::Store(error) => ViewError::Database(error),
        columns::Error::Missing => ViewError::Missing,
        columns::Error::Conflict => ViewError::Conflict,
        columns::Error::Invalid => ViewError::Invalid,
    })?;
    Ok(saved)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapQuery {
    #[serde(default)]
    pub settings: Option<ViewSettings>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MapPoint {
    pub id: Uuid,
    pub name: String,
    pub address: String,
    pub latitude: String,
    pub longitude: String,
}

#[derive(Debug, Serialize)]
pub struct MapReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i64,
    pub matched_items: usize,
    pub points: Vec<MapPoint>,
    pub issues: Vec<String>,
    pub evaluated_at: String,
    pub time_zone: String,
}

/// Read in the caller's repeatable-read snapshot. No geocoding or partial maps.
pub fn map_report(
    db: &mut impl GenericClient,
    board: BoardId,
    account: Uuid,
    view: Uuid,
    query: MapQuery,
) -> Result<MapReport, ViewError> {
    let saved = list(db, board, account)?
        .into_iter()
        .find(|saved| saved.id == view && saved.kind == "map")
        .ok_or(ViewError::Missing)?;
    let preview = query.settings.is_some();
    let settings = query
        .settings
        .or(saved.settings)
        .ok_or(ViewError::Invalid)?;
    query::map_report(db, board, account, view, saved.revision, &settings, preview)
}
#[cfg(test)]
mod map_tests {
    #[test]
    fn stored_map_coordinates_are_decimal_and_bounded() {
        use crate::store::valid_location_coordinate;
        for value in ["90.0000", "-90", "+90", "+.5", "0", "1."] {
            assert!(valid_location_coordinate(value, "90"), "{value}");
        }
        for value in [
            "90.00000000000000000000000001",
            "90.1",
            "91",
            "NaN",
            "inf",
            "1e1",
            " 1",
            "1 ",
            ".",
            "",
            "1.2.3",
        ] {
            assert!(!valid_location_coordinate(value, "90"), "{value}");
        }
    }
}
