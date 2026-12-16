//! Saved views are a named, shared-or-personal presentation of one board.
//! Quick-filter choices retain their meaning when a view is reopened.
use crate::BoardId;
use postgres::{GenericClient, error::SqlState};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod catalog;
mod forms;
pub use catalog::{
    ViewCatalog, delete_view, duplicate_view, read_catalog, reorder_views, save_board_view,
    select_view,
};
pub use query::table::{
    PreparedTableRead, TablePage, TableProjection, TableRangeSelection, TableReadCache, TableRow,
    TableSelection, TableViewGroup, TableViewQuery, table_group_selection, table_range_selection,
    parent_item_page, table_structure, table_window,
};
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SavedView {
    pub board_id: Uuid,
    pub position: i64,
    pub is_main: bool,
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

/// Complete active definitions authorized for the caller, including legacy private rows.
pub fn list(
    db: &mut impl GenericClient,
    board: BoardId,
    account: Uuid,
) -> Result<Vec<SavedView>, ViewError> {
    catalog::list_accepted(db, board, account)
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
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    owner: Uuid,
    administrator: bool,
    draft: MapViewDraft,
) -> Result<SavedView, ViewError> {
    save_board_view(
        db,
        board,
        owner,
        administrator,
        VisualViewDraft {
            id: draft.id,
            name: draft.name,
            expected_revision: draft.expected_revision,
            kind: "map".into(),
            settings: draft.settings,
        },
    )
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
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    owner: Uuid,
    administrator: bool,
    draft: VisualViewDraft,
) -> Result<SavedView, ViewError> {
    save_board_view(db, board, owner, administrator, draft)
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
    if let Some(prior) = db.query_opt("SELECT board_id,created_by,parent_item_id,group_id,title,revision,coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=board_items.board_id AND u.item_id=board_items.id AND u.parent_id IS NULL AND NOT u.deleted),0) FROM board_items WHERE id=$1 FOR UPDATE", &[&input.id]).map_err(ViewError::Database)? {
        if prior.get::<_,Uuid>(0) != board.as_uuid() || prior.get::<_,Option<Uuid>>(1) != Some(account)
            || prior.get::<_,Option<Uuid>>(2).is_some() {
            return Err(ViewError::Conflict);
        }
        return Ok(store::GroupItem { created:false, group_id:prior.get(3), item:store::StoredItem {
            id:item,title:prior.get(4),revision:prior.get(5),parent_item_id:None,
            update_count: u32::try_from(prior.get::<_, i32>(6)).unwrap_or(0),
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
