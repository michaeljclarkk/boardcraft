//! Adapt the board projection to the WorkItem fragment used by Search Everything.
//! Cells have already passed through the same actor-scoped projection as the board.
use super::{
    graphql_types::*,
    notices::DateTime,
    pal_settings::Long,
    search_api::{LocalDate, ProductStatus},
};
use juniper::{GraphQLObject, graphql_object};
use serde::Deserialize;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
struct RankedItem {
    id: Uuid,
    group_number: i32,
    group_size: i32,
    board_number: i32,
    board_size: i32,
}

#[derive(Clone, Debug, GraphQLObject)]
struct MirrorCell {
    column_id: String,
    kind: Option<GqlColumnKind>,
    values: Vec<GqlMirroredValue>,
    number_result: Option<String>,
    done_only: bool,
    issue: Option<String>,
}

#[derive(Clone, Debug)]
struct TrackedCell {
    item: Uuid,
    column: Uuid,
    time: GqlTimeTrackingCellValue,
}

#[graphql_object]
impl TrackedCell {
    fn item_id(&self) -> Uuid {
        self.item
    }
    fn column_id(&self) -> String {
        self.column.to_string()
    }
    fn completed_seconds(&self) -> juniper::FieldResult<Long> {
        Ok(Long(self.time.completed_seconds.parse::<i32>()?))
    }
    fn running_since(&self) -> Option<DateTime> {
        self.time.running_since.clone().map(DateTime)
    }
    fn running_id(&self) -> Option<Uuid> {
        self.time.running_id
    }
}

#[derive(Clone, Debug, GraphQLObject)]
struct CalculatedBoardCell {
    column_id: String,
    applicable: bool,
    number_text: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Debug, GraphQLObject)]
struct BoardFileCell {
    column_id: String,
    count: i32,
}

#[derive(Clone, Debug, GraphQLObject)]
struct BoardConnectionCell {
    column_id: String,
    total_count: i32,
    has_more: bool,
    uses_imported_connections: bool,
    item_revision: i32,
    column_revision: i32,
    links: Vec<BoardConnectionLink>,
}

#[derive(Clone, Debug, GraphQLObject)]
struct BoardConnectionLink {
    item_id: Option<Uuid>,
    board_id: Option<Uuid>,
    item_name: String,
    board_name: Option<String>,
    url: Option<String>,
    available: bool,
    imported: bool,
    source_item_id: Option<String>,
}

#[derive(Clone, Debug, GraphQLObject)]
struct ItemProductStatus {
    column_id: String,
    label_id: String,
    value: Option<ProductStatus>,
}

#[derive(Clone, Debug, juniper::GraphQLScalar)]
#[graphql(transparent)]
struct LocalTime(String);

#[derive(Default, Clone, Debug, GraphQLObject)]
struct ItemCell {
    column_id: String,
    doc_title: Option<String>,
    text: Option<String>,
    label_id: Option<String>,
    label_ids: Vec<String>,
    people: Vec<String>,
    date: Option<LocalDate>,
    time: Option<LocalTime>,
    link_url: Option<String>,
    link_text: Option<String>,
    location_address: Option<String>,
    location_latitude: Option<String>,
    location_longitude: Option<String>,
    country_code: Option<String>,
    country_name: Option<String>,
    timeline_start: Option<LocalDate>,
    timeline_end: Option<LocalDate>,
    checked: Option<bool>,
    number_text: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct SearchItem {
    #[serde(flatten)]
    item: GqlSavedItem,
    #[serde(flatten)]
    fields: Fields,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Fields {
    source_id: Option<String>,
    subitem_count: i32,
    checklist_total: i32,
    checklist_completed: i32,
    state: i32,
    creation_actor: String,
    created_at: Option<String>,
    last_actor: String,
    last_at: Option<String>,
    auto_number: Option<RankedItem>,
    #[serde(skip)]
    status: Option<i32>,
    #[serde(skip)]
    category: Option<i32>,
    #[serde(skip)]
    priority: Option<i32>,
    #[serde(skip)]
    approved: bool,
    #[serde(skip)]
    assigned: Vec<String>,
    #[serde(skip)]
    entered_by: Option<String>,
    #[serde(skip)]
    recorded: Option<LocalDate>,
    #[serde(skip)]
    due: Option<LocalDate>,
    #[serde(skip)]
    completed: Option<LocalDate>,
    #[serde(skip)]
    mirror_cells: Vec<MirrorCell>,
    #[serde(skip)]
    time_cells: Vec<TrackedCell>,
    #[serde(skip)]
    calculated_cells: Vec<CalculatedBoardCell>,
    #[serde(skip)]
    file_cells: Vec<BoardFileCell>,
    #[serde(skip)]
    connection_cells: Vec<BoardConnectionCell>,
    #[serde(skip)]
    product_statuses: Vec<ItemProductStatus>,
    #[serde(skip)]
    cells: Vec<ItemCell>,
}

#[graphql_object(name = "WorkItem")]
impl GqlWorkItem {
    fn id(&self) -> Uuid {
        self.id
    }
    fn board_id(&self) -> Uuid {
        self.board_id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn group_id(&self) -> &str {
        &self.group_id
    }
    fn parent_item_id(&self) -> Option<Uuid> {
        self.parent_item_id
    }
    fn revision(&self) -> i32 {
        self.revision
    }
    fn update_count(&self) -> i32 {
        self.update_count
    }
    fn source_id(&self) -> Option<&str> {
        self.fields.source_id.as_deref()
    }
    fn subitem_count(&self) -> i32 {
        self.fields.subitem_count
    }
    fn checklist_total(&self) -> i32 {
        self.fields.checklist_total
    }
    fn checklist_completed(&self) -> i32 {
        self.fields.checklist_completed
    }
    fn state(&self) -> GqlResourceState {
        match self.fields.state {
            1 => GqlResourceState::Archived,
            2 => GqlResourceState::Deleted,
            _ => GqlResourceState::Active,
        }
    }
    fn creation_actor(&self) -> &str {
        &self.fields.creation_actor
    }
    fn created_at(&self) -> Option<DateTime> {
        self.fields.created_at.clone().map(DateTime)
    }
    fn last_updated(&self) -> Option<GqlItemAuditStamp> {
        let actor = &self.fields.last_actor;
        Some(GqlItemAuditStamp {
            actor: actor.clone(),
            actor_id: actor.parse().ok(),
            actor_name: actor.clone(),
            at: self.fields.last_at.clone()?,
            local_date: String::new(),
            local_time: String::new(),
        })
    }
    fn auto_number(&self) -> Option<&RankedItem> {
        self.fields.auto_number.as_ref()
    }
    fn status(&self) -> Option<i32> {
        self.fields.status
    }
    fn category(&self) -> Option<i32> {
        self.fields.category
    }
    fn priority(&self) -> Option<i32> {
        self.fields.priority
    }
    fn approved(&self) -> bool {
        self.fields.approved
    }
    fn assigned(&self) -> &[String] {
        &self.fields.assigned
    }
    fn entered_by(&self) -> Option<&str> {
        self.fields.entered_by.as_deref()
    }
    fn recorded(&self) -> Option<&LocalDate> {
        self.fields.recorded.as_ref()
    }
    fn due(&self) -> Option<&LocalDate> {
        self.fields.due.as_ref()
    }
    fn completed(&self) -> Option<&LocalDate> {
        self.fields.completed.as_ref()
    }
    fn mirror_cells(&self) -> &[MirrorCell] {
        &self.fields.mirror_cells
    }
    fn time_cells(&self) -> &[TrackedCell] {
        &self.fields.time_cells
    }
    fn calculated_cells(&self) -> &[CalculatedBoardCell] {
        &self.fields.calculated_cells
    }
    fn file_cells(&self) -> &[BoardFileCell] {
        &self.fields.file_cells
    }
    fn connection_cells(&self) -> &[BoardConnectionCell] {
        &self.fields.connection_cells
    }
    fn product_statuses(&self) -> &[ItemProductStatus] {
        &self.fields.product_statuses
    }
    fn cells(&self) -> &[ItemCell] {
        &self.fields.cells
    }
}

pub(super) fn search_items(
    board: Uuid,
    items: Vec<SearchItem>,
    cells: &[GqlTypedCell],
    columns: &[GqlBoardColumn],
) -> Vec<GqlWorkItem> {
    let mut rows: Vec<_> = items
        .into_iter()
        .map(|SearchItem { item, fields }| GqlWorkItem {
            id: item.id,
            board_id: board,
            name: item.title,
            group_id: item.group_id.unwrap_or_default(),
            parent_item_id: item.parent_item_id,
            revision: item.revision,
            update_count: item.update_count,
            fields,
        })
        .collect();
    let indexes: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id, i))
        .collect();
    let columns: HashMap<_, _> = columns.iter().map(|column| (column.id, column)).collect();
    for cell in cells {
        if let (Some(&index), Some(column)) =
            (indexes.get(&cell.item_id), columns.get(&cell.column_id))
        {
            rows[index].fields.add_cell(cell, column);
        }
    }
    rows
}

impl Fields {
    fn add_cell(&mut self, cell: &GqlTypedCell, column: &GqlBoardColumn) {
        use GqlCellPayload as P;
        use GqlColumnKind as K;
        let Some(value) = &cell.value.value else {
            return;
        };
        let column_id = cell.column_id.to_string();
        let mut out = ItemCell {
            column_id: column_id.clone(),
            ..Default::default()
        };
        match value {
            P::Formula(v) => {
                return self.calculated_cells.push(CalculatedBoardCell {
                    column_id,
                    applicable: v.applicable,
                    number_text: v.number_text.clone(),
                    error: v.error.clone(),
                });
            }
            P::TimeTracking(v) => {
                return self.time_cells.push(TrackedCell {
                    item: cell.item_id,
                    column: cell.column_id,
                    time: v.clone(),
                });
            }
            P::Mirror(v) => {
                return self.mirror_cells.push(MirrorCell {
                    column_id,
                    kind: v.kind.clone(),
                    values: v.values.clone(),
                    number_result: v.number_result.clone(),
                    done_only: v.done_only,
                    issue: v.issue.clone(),
                });
            }
            P::Files(v) => {
                return self.file_cells.push(BoardFileCell {
                    column_id,
                    count: v.count,
                });
            }
            P::ConnectBoards(v) => {
                let imported = column.is_imported_connection;
                let links = v
                    .links
                    .iter()
                    .map(|link| {
                        let available = link.available;
                        BoardConnectionLink {
                            item_id: available.then_some(link.item_id),
                            board_id: available.then_some(link.board_id),
                            item_name: if available {
                                link.item_name.clone()
                            } else {
                                "Unavailable".into()
                            },
                            board_name: column
                                .connected_boards
                                .iter()
                                .find(|b| available && b.id == link.board_id)
                                .map(|b| b.name.clone()),
                            url: available.then(|| {
                                format!("/web/boards/{}/items/{}", link.board_id, link.item_id)
                            }),
                            available,
                            imported,
                            source_item_id: None,
                        }
                    })
                    .collect();
                return self.connection_cells.push(BoardConnectionCell {
                    column_id,
                    total_count: v.total_count,
                    has_more: v.has_more,
                    uses_imported_connections: imported,
                    item_revision: v.item_revision,
                    column_revision: v.column_revision,
                    links,
                });
            }
            P::Text(v) => match cell.value.kind {
                K::Status => out.label_id = Some(v.text.clone()),
                K::Number | K::Rating => out.number_text = Some(v.text.clone()),
                K::Hour => out.time = Some(LocalTime(v.text.clone())),
                K::ItemId | K::AutoNumber | K::CreationLog | K::LastUpdated | K::Button => return,
                _ => out.text = Some(v.text.clone()),
            },
            P::Date(v) => {
                out.date = Some(LocalDate(v.date.clone()));
                out.time = v.time.clone().map(LocalTime);
            }
            P::Doc(v) => out.doc_title = Some(v.title.clone()),
            P::Link(v) => {
                out.link_url = Some(v.url.clone());
                out.link_text = v.label.clone();
            }
            P::Phone(v) => {
                out.text = Some(v.number.clone());
                out.country_code = v.country.clone();
            }
            P::Email(v) => {
                out.text = Some(v.address.clone());
                out.link_text = v.label.clone();
            }
            P::Location(v) => {
                out.location_address = Some(v.address.clone());
                out.location_latitude = Some(v.latitude.clone());
                out.location_longitude = Some(v.longitude.clone());
            }
            P::Country(v) => {
                out.country_code = Some(v.code.clone());
                out.country_name = Some(v.name.clone());
            }
            P::Timeline(v) => {
                out.timeline_start = Some(LocalDate(v.start.clone()));
                out.timeline_end = Some(LocalDate(v.end.clone()));
            }
            P::People(v) => out.people = v.people.clone(),
            P::Dropdown(v) => out.label_ids = v.label_ids.clone(),
            P::Tags(v) => out.label_ids = v.tags.clone(),
            P::Vote(v) => {
                out.checked = Some(v.checked);
                out.people = v.voters.clone();
            }
            P::Checkbox(v) => out.checked = Some(v.checked),
            P::ProgressTracking(_) => return,
        }
        let numeric_label = out.label_id.as_deref().and_then(|key| {
            key.parse().ok().or_else(|| {
                column
                    .labels
                    .iter()
                    .find(|l| l.id == key)
                    .map(|l| l.position)
            })
        });
        match column.legacy_field.as_deref() {
            Some("status") => self.status = numeric_label,
            Some("category") => self.category = numeric_label,
            Some("priority") => self.priority = numeric_label,
            Some("approved") => self.approved = out.checked.unwrap_or_default(),
            Some("assigned") => self.assigned.clone_from(&out.people),
            Some("enteredBy" | "entered_by") => {
                self.entered_by = out.people.first().cloned().or_else(|| out.text.clone())
            }
            Some("recorded") => self.recorded.clone_from(&out.date),
            Some("due") => self.due.clone_from(&out.date),
            Some("completed") => self.completed.clone_from(&out.date),
            Some(field) if field.starts_with("product:") => {
                if let Some(label_id) = out.label_id.clone() {
                    let value = match label_id.as_str() {
                        "0" | "working_on_it" => Some(ProductStatus::WorkingOnIt),
                        "1" | "done" => Some(ProductStatus::Done),
                        "2" | "stuck" => Some(ProductStatus::Stuck),
                        "3" | "required" => Some(ProductStatus::Required),
                        "4" | "waiting_for_others" => Some(ProductStatus::WaitingForOthers),
                        "5" | "not_required" => Some(ProductStatus::NotRequired),
                        _ => None,
                    };
                    self.product_statuses.push(ItemProductStatus {
                        column_id: field["product:".len()..].to_owned(),
                        label_id,
                        value,
                    });
                }
            }
            _ => {}
        }
        self.cells.push(out);
    }
}

#[test]
fn search_item_fragment_keeps_scoped_mirror_time_and_audit_fields() {
    use serde_json::{from_value, json};
    let board = Uuid::from_u128(1);
    let item = Uuid::from_u128(2);
    let mirror = Uuid::from_u128(3);
    let time = Uuid::from_u128(4);
    let rows = from_value(json!([{
        "id":item,"title":"Review","revision":2,"group_id":"active",
        "creation_actor":"owner","subitem_count":4,"state":1,"checklist_total":7,
        "last_at":"2026-01-01T00:00:00Z","last_actor":"reviewer"
    }]))
    .unwrap();
    let columns: Vec<GqlBoardColumn> = from_value(json!([
        {"id":mirror,"title":"Other board","kind":"mirror","position":1,"width":160,"revision":1},
        {"id":time,"title":"Time","kind":"time_tracking","position":2,"width":160,"revision":1}
    ]))
    .unwrap();
    let cells:Vec<GqlTypedCell>=from_value(json!([
        {"item_id":item,"column_id":mirror,"revision":1,"value":{"kind":"mirror","value":{
            "kind":"number","values":[],"number_result":"12.25","done_only":false,"issue":null
        }}},
        {"item_id":item,"column_id":time,"revision":1,"value":{"kind":"time_tracking","value":{
            "completed_seconds":90,"running_since":null,"running_id":null
        }}},
        {"item_id":Uuid::from_u128(5),"column_id":time,"revision":1,"value":{"kind":"time_tracking","value":{
            "completed_seconds":999,"running_since":null,"running_id":null
        }}}
    ])).unwrap();
    let projected = search_items(board, rows, &cells, &columns);
    let fields = &projected[0].fields;
    assert_eq!(fields.subitem_count, 4);
    assert_eq!(fields.checklist_total, 7);
    assert_eq!(fields.last_actor, "reviewer");
    assert_eq!(fields.state, 1);
    assert_eq!(
        fields.mirror_cells[0].number_result.as_deref(),
        Some("12.25")
    );
    assert_eq!(fields.time_cells.len(), 1);
    assert_eq!(fields.time_cells[0].time.completed_seconds, "90");
}
