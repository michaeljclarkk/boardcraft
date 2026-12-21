//! Ordered board columns and the shared Add a column workflow.
pub(crate) mod extraction;
mod formula;
mod mirror;
mod status_labels;
pub(super) mod time_tracking;

use super::connections::{ConnectionPicker, ConnectionSettings};
use super::files::FilesCell;
use super::labels::Host as _;
use super::progress_tracking::{self, ProgressDraft};
use super::text_cell::{TextCell, TextEvent};
use super::*;
use boardcraft_client::{
    AutoNumberSettings, BoardColumn, ButtonColumnSettings, CellValue, ColumnKind, ColumnLabelInput,
    ColumnSaveError, ColumnState, ColumnTable, CreateColumn, DropdownOption, ReorderColumns,
    SaveDropdownOptions, SetColumnState, StatusCompletionLabel, StatusDefaultLabel, TableWindow,
    TypedCell, UserDateFormat,
};
use gpui_kit::{
    AnyElement, Hsla, MouseButton, MouseDownEvent, ScrollHandle, StyleRefinement,
    component::{
        Colorize, IndexPath, Selectable,
        button::{ButtonCustomVariant, ButtonVariants},
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        popover::{Popover, PopoverState},
        scroll::ScrollableElement,
        select::{Select, SelectState},
    },
    rems,
};
pub(super) fn kind_name(kind: ColumnKind) -> &'static str {
    match kind {
        ColumnKind::Text => "Text",
        ColumnKind::LongText => "Long text",
        ColumnKind::Number => "Numbers",
        ColumnKind::Checkbox => "Checkbox",
        ColumnKind::Rating => "Rating",
        ColumnKind::ColorPicker => "Color picker",
        ColumnKind::Date => "Date",
        ColumnKind::Link => "Link",
        ColumnKind::Email => "Email",
        ColumnKind::Phone => "Phone",
        ColumnKind::Hour => "Hour",
        ColumnKind::Country => "Country",
        ColumnKind::Week => "Week",
        ColumnKind::Location => "Location",
        ColumnKind::Timeline => "Timeline",
        ColumnKind::WorldClock => "World clock",
        ColumnKind::Doc => "monday Doc",
        ColumnKind::Vote => "Vote",
        ColumnKind::ItemId => "Item ID",
        ColumnKind::CreationLog => "Creation log",
        ColumnKind::LastUpdated => "Last updated",
        ColumnKind::ProgressTracking => "Progress tracking",
        ColumnKind::Formula => "Formula",
        ColumnKind::ExtractInfo => "Extract info",
        ColumnKind::Mirror => "Mirror",
        ColumnKind::TimeTracking => "Time tracking",
        ColumnKind::AutoNumber => "Auto number",
        ColumnKind::Button => "Button",
        ColumnKind::People => "People",
        ColumnKind::Dropdown => "Dropdown",
        ColumnKind::Tags => "Tags",
        ColumnKind::Files => "Files",
        ColumnKind::ConnectBoards => "Connect boards",
        ColumnKind::Dependency => "Dependency",
        ColumnKind::Status => "Status",
    }
}

fn valid_button_color(color: &str) -> bool {
    color.len() == 7
        && color.as_bytes()[0] == b'#'
        && color.as_bytes()[1..]
            .iter()
            .all(|byte| byte.is_ascii_hexdigit())
}

fn derived_kind(kind: ColumnKind, with_progress: bool) -> bool {
    matches!(kind, ColumnKind::LastUpdated | ColumnKind::Formula)
        || (with_progress && kind == ColumnKind::ProgressTracking)
}

// Column settings include unsupported kinds as disabled choices.
const SETTINGS_COLUMN_TYPES: [(&str, Option<ColumnKind>); 35] = [
    ("Status", Some(ColumnKind::Status)),
    ("Text", Some(ColumnKind::Text)),
    ("People", Some(ColumnKind::People)),
    ("Dropdown", Some(ColumnKind::Dropdown)),
    ("Date", Some(ColumnKind::Date)),
    ("Numbers", Some(ColumnKind::Number)),
    ("Files", Some(ColumnKind::Files)),
    ("monday Doc", Some(ColumnKind::Doc)),
    ("Connect boards", Some(ColumnKind::ConnectBoards)),
    ("Timeline", Some(ColumnKind::Timeline)),
    ("Checkbox", Some(ColumnKind::Checkbox)),
    ("Formula", Some(ColumnKind::Formula)),
    ("Extract info", Some(ColumnKind::ExtractInfo)),
    ("Dependency", Some(ColumnKind::Dependency)),
    ("Long text", Some(ColumnKind::LongText)),
    ("Link", Some(ColumnKind::Link)),
    ("Location", Some(ColumnKind::Location)),
    ("Country", Some(ColumnKind::Country)),
    ("Email", Some(ColumnKind::Email)),
    ("Phone", Some(ColumnKind::Phone)),
    ("Hour", Some(ColumnKind::Hour)),
    ("Color picker", Some(ColumnKind::ColorPicker)),
    ("Rating", Some(ColumnKind::Rating)),
    ("Week", Some(ColumnKind::Week)),
    ("World clock", Some(ColumnKind::WorldClock)),
    ("Item ID", Some(ColumnKind::ItemId)),
    ("Creation log", Some(ColumnKind::CreationLog)),
    ("Last updated", Some(ColumnKind::LastUpdated)),
    ("Time tracking", Some(ColumnKind::TimeTracking)),
    ("Button", Some(ColumnKind::Button)),
    ("Auto number", Some(ColumnKind::AutoNumber)),
    ("Vote", Some(ColumnKind::Vote)),
    ("Progress tracking", Some(ColumnKind::ProgressTracking)),
    ("Mirror", Some(ColumnKind::Mirror)),
    ("Tags", Some(ColumnKind::Tags)),
];

fn type_icon(kind: ColumnKind) -> IconName {
    match kind {
        ColumnKind::People => IconName::User,
        ColumnKind::Date | ColumnKind::Timeline | ColumnKind::Week | ColumnKind::Hour => {
            IconName::Calendar
        }
        ColumnKind::Number
        | ColumnKind::Formula
        | ColumnKind::AutoNumber
        | ColumnKind::ItemId
        | ColumnKind::ProgressTracking
        | ColumnKind::ExtractInfo => IconName::Asterisk,
        ColumnKind::TimeTracking => IconName::Clock,
        ColumnKind::Files | ColumnKind::Doc => IconName::File,
        ColumnKind::ConnectBoards | ColumnKind::Dependency | ColumnKind::Link => {
            IconName::ExternalLink
        }
        ColumnKind::Checkbox | ColumnKind::Status => IconName::Check,
        ColumnKind::Rating | ColumnKind::Vote => IconName::Star,
        ColumnKind::Dropdown | ColumnKind::Tags => IconName::ChevronDown,
        ColumnKind::Country | ColumnKind::WorldClock => IconName::Globe,
        ColumnKind::Location => IconName::Map,
        ColumnKind::ColorPicker => IconName::Palette,
        _ => IconName::FileText,
    }
}

#[derive(Clone, Copy)]
enum TypeChoice {
    Kind(ColumnKind),
    /// The product's Priority preset creates a Status column with
    /// Urgent/High/Medium/Low/Very Low labels.
    Priority,
}

fn type_picker_id(choice: TypeChoice) -> String {
    match choice {
        TypeChoice::Kind(ColumnKind::Doc) => "choose-doc-column".to_owned(),
        TypeChoice::Kind(ColumnKind::Number) => "choose-number-column".to_owned(),
        TypeChoice::Kind(kind) => format!(
            "choose-{}-column",
            kind_name(kind).to_lowercase().replace(' ', "-")
        ),
        TypeChoice::Priority => "choose-priority-column".to_owned(),
    }
}

type TypeSection<'a> = (&'a str, Vec<(String, TypeChoice, IconName)>);

/// The application phone type picker's three icon-grid sections.
fn touch_type_sections(query: &str) -> Vec<TypeSection<'static>> {
    let essentials = [
        ColumnKind::Status,
        ColumnKind::Text,
        ColumnKind::People,
        ColumnKind::Dropdown,
        ColumnKind::Date,
        ColumnKind::Number,
    ];
    let super_useful = [
        ColumnKind::Files,
        ColumnKind::Doc,
        ColumnKind::ConnectBoards,
        ColumnKind::Timeline,
        ColumnKind::Checkbox,
        ColumnKind::Formula,
        ColumnKind::ExtractInfo,
    ];
    let more = SETTINGS_COLUMN_TYPES
        .iter()
        .filter_map(|(_, kind)| *kind)
        .filter(|kind| !essentials.contains(kind) && !super_useful.contains(kind))
        .collect::<Vec<_>>();
    let matches = |label: &str| query.is_empty() || label.to_lowercase().contains(query);
    let mut sections: Vec<TypeSection<'_>> = Vec::new();
    sections.push((
        "Essentials",
        essentials
            .iter()
            .map(|kind| {
                (
                    kind_name(*kind).to_owned(),
                    TypeChoice::Kind(*kind),
                    type_icon(*kind),
                )
            })
            .filter(|(label, ..)| matches(label))
            .collect(),
    ));
    let mut useful = super_useful
        .iter()
        .map(|kind| {
            (
                kind_name(*kind).to_owned(),
                TypeChoice::Kind(*kind),
                type_icon(*kind),
            )
        })
        .collect::<Vec<_>>();
    useful.push(("Priority".to_owned(), TypeChoice::Priority, IconName::Star));
    useful.retain(|(label, ..)| matches(label));
    sections.push(("Super useful", useful));
    sections.push((
        "More columns",
        more.into_iter()
            .map(|kind| {
                (
                    kind_name(kind).to_owned(),
                    TypeChoice::Kind(kind),
                    type_icon(kind),
                )
            })
            .filter(|(label, ..)| matches(label))
            .collect(),
    ));
    sections
}

pub(super) struct Columns {
    people: Rc<Vec<boardcraft_client::ViewPrincipal>>,
    people_request: Option<Task<()>>,
    pub(super) accepted: Option<ColumnTable>,
    pub(super) presented: Option<Vec<BoardColumn>>,
    cell_index: HashMap<(Uuid, Uuid), usize>,
    draft_actor: Option<Uuid>,
    pub(super) text: HashMap<(Uuid, Uuid), Entity<TextCell>>,
    pub(super) files: HashMap<(Uuid, Uuid), Entity<FilesCell>>,
    pub(super) files_open: bool,
    pub(super) connections: HashMap<(Uuid, Uuid), Entity<ConnectionPicker>>,
    pub(super) connections_open: bool,
    mirror: Option<Entity<mirror::Cell>>,
    mirror_read_sequence: u64,
    mirror_reads: HashMap<Uuid, u64>,
    extraction: extraction::Editors,
    timers: time_tracking::Timers,
    pub(super) editor: Option<Entity<ColumnEditor>>,
    pub(super) picker: Option<String>,
    pub(super) menu: Option<(String, Uuid)>,
    pub(super) order_error: bool,
    pub(super) state_error: bool,
    pub(super) undo: Option<(Uuid, String)>,
    pub(super) undo_error: bool,
    pub(super) resize: Option<ColumnResize>,
    pub(super) picker_scroll: ScrollHandle,
    pub(super) refresh_needed: bool,
    // One read per item. A burst of saves and live events needs only one trailing read.
    projected_reads: HashMap<Uuid, Option<i64>>,
    loading: bool,
    error: bool,
    generation: u64,
    search: Entity<InputState>,
    request: Option<Task<()>>,
    summary_request: Option<Task<()>>,
    summary_dirty: bool,
    drafts: Option<Task<()>>,
    draft_error: bool,
    retry_read_error: Option<EditError>,
    pub(super) subscriptions: Vec<Subscription>,
    _search: Subscription,
}
impl Columns {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Table>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search columns"));
        let events = cx.subscribe(&search, |_: &mut Table, _, _: &InputEvent, cx| cx.notify());
        Self {
            accepted: None,
            presented: None,
            people: Rc::default(),
            people_request: None,
            cell_index: HashMap::new(),
            draft_actor: None,
            text: HashMap::new(),
            files: HashMap::new(),
            files_open: false,
            connections: HashMap::new(),
            connections_open: false,
            mirror: None,
            mirror_read_sequence: 0,
            mirror_reads: HashMap::new(),
            extraction: extraction::Editors::default(),
            timers: time_tracking::Timers::default(),
            editor: None,
            picker: None,
            menu: None,
            order_error: false,
            state_error: false,
            undo: None,
            undo_error: false,
            resize: None,
            picker_scroll: ScrollHandle::new(),
            refresh_needed: false,
            projected_reads: HashMap::new(),
            loading: false,
            error: false,
            generation: 0,
            search,
            request: None,
            summary_request: None,
            summary_dirty: false,
            drafts: None,
            draft_error: false,
            retry_read_error: None,
            subscriptions: Vec::new(),
            _search: events,
        }
    }
}

fn text_cell_kind(kind: ColumnKind) -> bool {
    matches!(
        kind,
        ColumnKind::Text
            | ColumnKind::LongText
            | ColumnKind::Number
            | ColumnKind::Checkbox
            | ColumnKind::Rating
            | ColumnKind::ColorPicker
            | ColumnKind::Link
            | ColumnKind::Email
            | ColumnKind::Phone
            | ColumnKind::Hour
            | ColumnKind::Country
            | ColumnKind::Week
            | ColumnKind::Location
            | ColumnKind::Timeline
            | ColumnKind::WorldClock
            | ColumnKind::Doc
            | ColumnKind::Vote
            | ColumnKind::ItemId
            | ColumnKind::CreationLog
            | ColumnKind::LastUpdated
            | ColumnKind::ProgressTracking
            | ColumnKind::AutoNumber
            | ColumnKind::Button
            | ColumnKind::People
            | ColumnKind::Dropdown
            | ColumnKind::Tags
            | ColumnKind::Date
    )
}

fn summarizes(kind: ColumnKind) -> bool {
    matches!(
        kind,
        ColumnKind::Status
            | ColumnKind::Number
            | ColumnKind::Date
            | ColumnKind::Week
            | ColumnKind::Vote
            | ColumnKind::ProgressTracking
    )
}

pub(super) struct ColumnViewport {
    user: boardcraft_client::UserPresentation,
    starts: Vec<f32>,
    visible: std::ops::Range<usize>,
    styles: Vec<StyleRefinement>,
    fixed: f32,
    last: f32,
    trailing: bool,
}

/// One divider drag. The width is previewed through the accepted snapshot and
/// saved once on release, like the product's header resize handle.
pub(super) struct ColumnResize {
    pub column: Uuid,
    pub start_x: f32,
    pub start_width: i64,
    pub width: i64,
    pub moved: bool,
}

impl ColumnViewport {
    pub(super) fn total_width(&self) -> f32 {
        self.fixed + self.extent() + 0.375
    }

    fn extent(&self) -> f32 {
        self.last + 4.25
    }

    fn cell(&self, row: crate::BoardRow, index: usize, cell: impl IntoElement) -> crate::BoardRow {
        let left = self.starts[index];
        row.positioned_cell(cell, left, self.starts[index + 1] - left)
    }

    fn style(&self, index: usize) -> Option<&StyleRefinement> {
        self.styles.get(index.checked_sub(self.visible.start)?)
    }
}

impl Table {
    pub(crate) fn viewer_badge(&self, id: &str, name: &str) -> AnyElement {
        if let Some(person) = self.columns.people.iter().find(|person| person.id == id) {
            return super::text_cell::person_badge(id, Some(person));
        }
        div()
            .size(rems(1.5625))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::view_person_tint(id))
            .text_color(crate::theme::view_lane_foreground())
            .text_xs()
            .child(crate::home::initials(name))
            .into_any_element()
    }

    pub(super) fn load_columns(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.columns.generation += 1;
        let generation = self.columns.generation;
        self.columns.loading = true;
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.columns.request = Some(cx.spawn_in(w, async move |table, cx| {
            let read = session::read_columns(&binding, board, &executor).await;
            let _ = table.update_in(cx, |table, w, cx| {
                if table.columns.generation != generation {
                    return;
                }
                table.columns.loading = false;
                match read {
                    Ok(read) => table.accept_columns(read, w, cx),
                    Err(error) => {
                        table.columns.error = true;
                        if matches!(
                            error,
                            EditError::PermissionDenied | EditError::SessionRejected
                        ) {
                            cx.emit(AccessLost(error));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn accept_columns(
        &mut self,
        mut read: ColumnTable,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_entry_drafts(read.actor_id, w, cx);
        if let Some(previous) = &self.columns.accepted
            && previous.actor_id == read.actor_id
        {
            for value in &mut read.cells {
                if let Some(&index) = self
                    .columns
                    .cell_index
                    .get(&(value.column_id, value.item_id))
                    && let Some(newer) = previous.cells.get(index)
                    && newer.revision > value.revision
                {
                    *value = newer.clone();
                }
            }
        }
        self.binding
            .accept_user_presentation(read.actor_id, read.user_presentation.clone());
        if self
            .columns
            .accepted
            .as_ref()
            .is_some_and(|old| old.actor_id != read.actor_id)
        {
            self.columns.people = Rc::default();
            self.columns.text.clear();
            self.columns.files.clear();
            self.columns.connections.clear();
            self.columns.connections_open = false;
            if self.extraction_open() {
                w.close_dialog(cx);
            }
            self.columns.extraction = extraction::Editors::default();
            self.columns.mirror = None;
            self.columns.mirror_reads.clear();
            self.columns.files_open = false;
            self.status.clear_secondary();
            self.columns.subscriptions.clear();
            self.columns.retry_read_error = None;
        }
        read.cells.retain(|cell| {
            matches!(
                cell.value,
                CellValue::Status(_)
                    | CellValue::Text(_)
                    | CellValue::LongText(_)
                    | CellValue::Number(_)
                    | CellValue::Checkbox(_)
                    | CellValue::Rating(_)
                    | CellValue::ColorPicker(_)
                    | CellValue::Link(_)
                    | CellValue::Email(_)
                    | CellValue::Phone(_)
                    | CellValue::Hour(_)
                    | CellValue::Country(_)
                    | CellValue::Week(_)
                    | CellValue::Location(_)
                    | CellValue::Timeline(_)
                    | CellValue::WorldClock(_)
                    | CellValue::Doc(_)
                    | CellValue::Vote(_)
                    | CellValue::ItemId(_)
                    | CellValue::CreationLog(_)
                    | CellValue::LastUpdated(_)
                    | CellValue::ProgressTracking(_)
                    | CellValue::Formula(_)
                    | CellValue::ExtractInfo(_)
                    | CellValue::Mirror(_)
                    | CellValue::TimeTracking(_)
                    | CellValue::AutoNumber(_)
                    | CellValue::Button(_)
                    | CellValue::People(_)
                    | CellValue::Dropdown(_)
                    | CellValue::Tags(_)
                    | CellValue::Date(_)
                    | CellValue::Files(_)
                    | CellValue::ConnectBoards(_)
                    | CellValue::Dependency(_)
            )
        });
        // Virtual rows have no editor. Resolve display names once for the board.
        self.columns.people_request = None;
        if read.columns.iter().any(|c| c.kind == ColumnKind::People) {
            let board = self.board;
            let binding = self.binding.clone();
            self.columns.people_request = Some(cx.spawn_in(w, async move |table, cx| {
                if let Ok(users) =
                    session::read_view_principals(&binding, board, &[], cx.background_executor())
                        .await
                {
                    _ = table.update(cx, |table, cx| {
                        table.columns.people = Rc::new(users);
                        for cell in table.columns.text.values() {
                            cell.update(cx, |cell, cx| cell.set_people(&table.columns.people, cx));
                        }
                        table.notify_chrome(cx);
                    });
                }
            }));
        }
        self.accept_files_cells(&read, w, cx);
        self.accept_connection_cells(&read, w, cx);
        self.columns.text.retain(|(column, _), _| {
            !read.columns.iter().any(|accepted| {
                accepted.id == *column
                    && matches!(
                        accepted.kind,
                        ColumnKind::ConnectBoards | ColumnKind::Dependency
                    )
            })
        });
        self.columns.cell_index = read
            .cells
            .iter()
            .enumerate()
            .map(|(index, value)| ((value.column_id, value.item_id), index))
            .collect();
        for (id, cell) in &self.columns.text {
            if !self.columns.cell_index.contains_key(id) {
                cell.update(cx, |cell, cx| cell.unavailable(w, cx));
            }
        }
        self.sync_text_cells(&read, w, cx);
        self.columns.error = false;
        self.columns.loading = false;
        self.columns.menu = None;
        self.columns.order_error = false;
        self.columns.state_error = false;
        self.columns.accepted = Some(read);
        if let Some(settings) = self.table_settings(cx) {
            self.sync_table_presentation(&settings);
        }
        self.sync_time_tick(cx);
        self.sync_open_mirror(None, true, cx);
        self.load_secondary_status_palettes(w, cx);
        self.configure_text_cells(cx);
        if self.columns.draft_actor != self.columns.accepted.as_ref().map(|read| read.actor_id) {
            self.columns.draft_actor = self.columns.accepted.as_ref().map(|read| read.actor_id);
            self.discover_cell_drafts(w, cx);
        }
        self.discover_bulk_status_journal(cx);
        cx.notify();
    }

    fn sync_text_cells(&mut self, read: &ColumnTable, w: &mut Window, cx: &mut Context<Self>) {
        let blocked = self.cell_controls_blocked();
        for accepted in &read.cells {
            let id = (accepted.column_id, accepted.item_id);
            let existing = self.columns.text.get(&id);
            if existing.is_none()
                && self.row_windows.used()
                && TextCell::can_render_idle(&accepted.value)
            {
                continue;
            }
            let Some(column) = read
                .columns
                .iter()
                .find(|column| column.id == accepted.column_id && text_cell_kind(column.kind))
            else {
                continue;
            };
            let name = self.rows.get(&accepted.item_id).map_or_else(
                || "Unavailable item".into(),
                |row| row.read(cx).accepted_title().to_owned(),
            );
            let cell = existing.cloned().unwrap_or_else(|| {
                cx.new(|cx| {
                    TextCell::new(
                        self.binding.clone(),
                        read.actor_id,
                        self.board,
                        accepted.clone(),
                        w,
                        cx,
                    )
                })
            });
            cell.update(cx, |cell, cx| {
                cell.approval =
                    (column.legacy_field.as_deref() == Some("approved")).then_some(read.can_manage);
                cell.sync(accepted, &column.title, &name, &column.labels, cx);
                cell.sync_button_settings(column.button.as_ref(), cx);
                cell.configure(self.presentation, self.read.is_editable(), blocked, cx);
            });
            if existing.is_none() {
                self.retain_text_cell(id, cell, w, cx);
            }
        }
    }

    pub(super) fn can_merge_column_page(&self, read: &ColumnTable) -> bool {
        self.columns.draft_actor == Some(read.actor_id)
            && self.columns.accepted.as_ref().is_some_and(|current| {
                current.actor_id == read.actor_id
                    && current.board_revision == read.board_revision
                    && current.user_presentation == read.user_presentation
                    && current.can_manage == read.can_manage
                    && current.columns == read.columns
                    && current.hidden_columns == read.hidden_columns
                    && current.cells.len() == self.columns.cell_index.len()
            })
    }

    /// A mount hands the table the column definitions without cells. Prepare
    /// the one cell index (and draft recovery) before the first page arrives so
    /// every page merges into the accepted cells instead of rebuilding them.
    pub(super) fn prepare_column_pages(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(actor) = self.columns.accepted.as_ref().map(|read| read.actor_id) else {
            return;
        };
        let indexed = self
            .columns
            .accepted
            .as_ref()
            .is_some_and(|read| read.cells.len() == self.columns.cell_index.len());
        if self.columns.draft_actor == Some(actor) && indexed {
            return;
        }
        if let Some(read) = self.columns.accepted.clone() {
            self.accept_columns(read, w, cx);
        }
    }

    pub(super) fn merge_column_page(
        &mut self,
        mut read: ColumnTable,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        read.cells.retain(|cell| {
            self.accepted_value(cell.column_id, cell.item_id)
                .is_none_or(|current| current.revision <= cell.revision)
        });
        self.sync_files_cells(&read, w, cx);
        self.sync_connection_cells(&read, w, cx);
        self.sync_text_cells(&read, w, cx);
        let mut timers_changed = false;
        let mirror_slot = self.mirror_slot(cx);
        let mut mirror_changed = false;
        let accepted = self
            .columns
            .accepted
            .as_mut()
            .expect("column structure checked");
        for cell in read.cells {
            let slot = (cell.column_id, cell.item_id);
            mirror_changed |= mirror_slot == Some(slot);
            timers_changed |= matches!(&cell.value, CellValue::TimeTracking(value) if value.running_since.is_some());
            match self.columns.cell_index.get(&slot).copied() {
                Some(index) if index < accepted.cells.len() => {
                    let current = &mut accepted.cells[index];
                    timers_changed |= matches!(&current.value, CellValue::TimeTracking(value) if value.running_since.is_some());
                    *current = cell;
                }
                _ => {
                    self.columns.cell_index.insert(slot, accepted.cells.len());
                    accepted.cells.push(cell);
                }
            }
        }
        if timers_changed {
            self.sync_time_tick(cx);
        }
        if mirror_changed {
            self.sync_open_mirror(None, true, cx);
        }
    }

    /// Apply one peer's accepted cells without rebuilding the board. Local
    /// newer cells win; only entities for this item are synchronised and
    /// only this item's row repaints.
    pub(super) fn merge_external_item(
        &mut self,
        item: Uuid,
        mut read: ColumnTable,
        w: &mut Window,
        cx: &mut Context<Table>,
    ) {
        if let Some(previous) = &self.columns.accepted {
            for value in &mut read.cells {
                if let Some(&index) = self
                    .columns
                    .cell_index
                    .get(&(value.column_id, value.item_id))
                    && let Some(newer) = previous.cells.get(index)
                    && newer.revision > value.revision
                {
                    *value = newer.clone();
                }
            }
        }
        let actor = read.actor_id;
        self.accept_files_cells(&read, w, cx);
        self.accept_connection_cells(&read, w, cx);
        let changed: Vec<TypedCell> = read
            .cells
            .into_iter()
            .filter(|cell| cell.item_id == item)
            .collect();
        let Some(accepted) = &mut self.columns.accepted else {
            return;
        };
        for value in changed {
            let key = (value.column_id, value.item_id);
            match self.columns.cell_index.get(&key).copied() {
                Some(index) if index < accepted.cells.len() => {
                    if accepted.cells[index].revision < value.revision {
                        accepted.cells[index] = value;
                    }
                }
                _ => {
                    self.columns.cell_index.insert(key, accepted.cells.len());
                    accepted.cells.push(value);
                }
            }
        }
        let cells: Vec<TypedCell> = self
            .columns
            .accepted
            .as_ref()
            .map(|read| {
                read.cells
                    .iter()
                    .filter(|cell| cell.item_id == item)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        for accepted in cells {
            let Some((title, labels, button, approval)) =
                self.columns.accepted.as_ref().and_then(|read| {
                    read.columns
                        .iter()
                        .find(|column| {
                            column.id == accepted.column_id && text_cell_kind(column.kind)
                        })
                        .map(|column| {
                            (
                                column.title.clone(),
                                column.labels.clone(),
                                column.button.clone(),
                                (column.legacy_field.as_deref() == Some("approved"))
                                    .then_some(read.can_manage),
                            )
                        })
                })
            else {
                continue;
            };
            let name = self.rows.get(&item).map_or_else(
                || "Unavailable item".into(),
                |row| row.read(cx).accepted_title().to_owned(),
            );
            let id = (accepted.column_id, item);
            if let Some(cell) = self.columns.text.get(&id) {
                cell.update(cx, |cell, cx| {
                    cell.approval = approval;
                    cell.sync(&accepted, &title, &name, &labels, cx);
                    cell.sync_button_settings(button.as_ref(), cx);
                });
            } else if !self.row_windows.used() || !TextCell::can_render_idle(&accepted.value) {
                let cell = cx.new(|cx| {
                    TextCell::new(
                        self.binding.clone(),
                        actor,
                        self.board,
                        accepted.clone(),
                        w,
                        cx,
                    )
                });
                cell.update(cx, |cell, cx| {
                    cell.approval = approval;
                    cell.sync(&accepted, &title, &name, &labels, cx);
                    cell.sync_button_settings(button.as_ref(), cx);
                });
                self.retain_text_cell(id, cell, w, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn accepted_value(&self, column: Uuid, item: Uuid) -> Option<&TypedCell> {
        let index = *self.columns.cell_index.get(&(column, item))?;
        self.columns.accepted.as_ref()?.cells.get(index)
    }

    pub(super) fn cache_bulk_status_cell(&mut self, cell: TypedCell) {
        let Some(columns) = &mut self.columns.accepted else {
            return;
        };
        let key = (cell.column_id, cell.item_id);
        if let Some(&index) = self.columns.cell_index.get(&key) {
            if columns.cells[index].revision < cell.revision {
                columns.cells[index] = cell;
            }
        } else {
            self.columns.cell_index.insert(key, columns.cells.len());
            columns.cells.push(cell);
        }
    }

    fn summary_value<'a>(&'a self, column: Uuid, item: Uuid, cx: &'a App) -> Option<&'a TypedCell> {
        self.columns
            .text
            .get(&(column, item))
            .and_then(|cell| cell.read(cx).accepted_cell())
            .or_else(|| self.accepted_value(column, item))
    }

    fn materialize_text_cell(
        &mut self,
        id: (Uuid, Uuid),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TextCell>> {
        if let Some(cell) = self.columns.text.get(&id) {
            return Some(cell.clone());
        }
        let read = self.columns.accepted.as_ref()?;
        let column = read
            .columns
            .iter()
            .find(|column| column.id == id.0)?
            .clone();
        let accepted = self.accepted_value(id.0, id.1)?.clone();
        let actor = read.actor_id;
        let name = self.item_title(id.1, cx)?;
        let cell = cx.new(|cx| {
            TextCell::new(
                self.binding.clone(),
                actor,
                self.board,
                accepted.clone(),
                w,
                cx,
            )
        });
        let blocked = self.busy();
        cell.update(cx, |cell, cx| {
            cell.approval =
                (column.legacy_field.as_deref() == Some("approved")).then_some(read.can_manage);
            cell.sync(&accepted, &column.title, &name, &column.labels, cx);
            cell.sync_button_settings(column.button.as_ref(), cx);
            cell.configure(self.presentation, self.read.is_editable(), blocked, cx);
        });
        self.retain_text_cell(id, cell.clone(), w, cx);
        Some(cell)
    }

    fn retain_text_cell(
        &mut self,
        id: (Uuid, Uuid),
        cell: Entity<TextCell>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cell.update(cx, |cell, cx| cell.set_people(&self.columns.people, cx));
        if self.read.is_structure() {
            cell.update(cx, |cell, _| cell.use_windowed_text_recovery());
        }
        self.columns.subscriptions.push(cx.subscribe_in(
            &cell,
            w,
            move |table, cell, event: &TextEvent, w, cx| {
                match event {
                    TextEvent::Saved => {
                        if let Some(saved) = cell.read(cx).accepted_cell().cloned() {
                            table.accept_cell_save(saved, w, cx);
                            table.refresh_text_board(w, cx);
                        }
                    }
                    TextEvent::Changed => {
                        if let Some(snapshot) = cell.read(cx).accepted_cell().cloned()
                            && let Some(&index) = table
                                .columns
                                .cell_index
                                .get(&(snapshot.column_id, snapshot.item_id))
                            && let Some(columns) = &mut table.columns.accepted
                            && columns.cells[index].revision <= snapshot.revision
                        {
                            columns.cells[index] = snapshot;
                        }
                        if !cell.read(cx).uses_windowed_text_recovery() {
                            table.columns.refresh_needed = true;
                            table.refresh_text_board(w, cx);
                        }
                    }
                    TextEvent::RetryWindowedText => {
                        table.retry_windowed_text(id, cell.clone(), w, cx)
                    }
                    TextEvent::AccessLost(error) => cx.emit(AccessLost(*error)),
                    TextEvent::RetryReadFailed(error) => {
                        table.columns.retry_read_error = Some(*error)
                    }
                }
                cx.notify();
            },
        ));
        let mut previous = cell.read(cx).table_state();
        self.columns
            .subscriptions
            .push(cx.observe_in(&cell, w, move |table, cell, w, cx| {
                let current = cell.read(cx).table_state();
                if current != previous || current.3 {
                    previous = current;
                    table.refresh_text_board(w, cx);
                    cx.notify();
                }
            }));
        self.columns.text.insert(id, cell);
    }

    fn retry_windowed_text(
        &mut self,
        (column, item): (Uuid, Uuid),
        cell: Entity<TextCell>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((ordinal, accepted)) = self
            .loaded_item_ordinal(item)
            .zip(cell.read(cx).accepted_cell())
        else {
            cell.update(cx, |cell, cx| {
                cell.finish_windowed_text_retry(Err(EditError::Missing), w, cx);
            });
            return;
        };
        let minimum_revision = accepted.revision;
        let (binding, board) = (self.binding.clone(), self.board);
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        let query = self.accepted_table_query.clone();
        let projection = self.read.search_revision();
        self.saves.retain(|task| !task.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            let result = row_windows::read_changed_row(
                &binding,
                board,
                ordinal,
                &search,
                &filters,
                query.as_ref(),
            )
            .await;
            let _ = table.update_in(cx, |table, w, cx| {
                let result = result.and_then(|(layout, window)| {
                    let current = table.read.search_revision();
                    if table.board != board
                        || table.window_search() != search
                        || table.view_filters != filters
                        || (current != projection && current != window.search_revision)
                    {
                        return Err(EditError::Conflict);
                    }
                    let saved = window
                        .columns
                        .cells
                        .iter()
                        .find(|saved| {
                            saved.column_id == column
                                && saved.item_id == item
                                && saved.value.kind() == ColumnKind::Text
                                && window
                                    .items
                                    .first()
                                    .is_some_and(|row| saved.revision == row.revision)
                        })
                        .cloned()
                        .ok_or(EditError::Missing)?;
                    if !table.accept_changed_row(item, minimum_revision, layout, window, w, cx) {
                        return Err(EditError::Conflict);
                    }
                    Ok(saved)
                });
                cell.update(cx, |cell, cx| {
                    cell.finish_windowed_text_retry(result, w, cx)
                });
                cx.notify();
            });
        }));
    }

    /// A contiguous write can reuse the local save path. Gaps need the
    /// authoritative row because other cells or the title may have changed.
    pub(super) fn apply_live_cell(
        &mut self,
        saved: TypedCell,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = (saved.column_id, saved.item_id);
        let Some(previous) = self.accepted_value(id.0, id.1) else {
            return false;
        };
        if previous.revision > saved.revision || previous == &saved {
            return true;
        }
        let kind = saved.value.kind();
        if previous.value.kind() != kind || previous.revision.checked_add(1) != Some(saved.revision)
        {
            return false;
        }
        let Some(columns) = &self.columns.accepted else {
            return false;
        };
        if columns.board_revision != self.read.revision() {
            return false;
        }
        let Some(row) = self
            .presented_groups()
            .iter()
            .flat_map(|group| group.items())
            .find(|row| row.id == id.1)
        else {
            return false;
        };
        if row.revision != previous.revision {
            return false;
        }
        let editor = self.columns.text.get(&id);
        if let Some(editor) = editor {
            let Some(column) = columns.columns.iter().find(|column| column.id == id.0) else {
                return false;
            };
            editor.update(cx, |cell, cx| {
                cell.sync(&saved, &column.title, &row.title, &column.labels, cx)
            });
        }
        // Idle and Status cells are drawn directly by the table. Materialized
        // editors invalidate themselves. Their footer is a separate dependency.
        if editor.is_none() || summarizes(kind) {
            cx.notify();
        }
        self.status.accept_external_cell(&saved);
        self.accept_cell_save(saved, w, cx);
        true
    }

    pub(super) fn accept_cell_save(
        &mut self,
        saved: TypedCell,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (column, item) = (saved.column_id, saved.item_id);
        let refresh = matches!(
            saved.value.kind(),
            ColumnKind::Text | ColumnKind::Number | ColumnKind::Date | ColumnKind::Status
        ) && self
            .accepted_value(column, item)
            .is_some_and(|existing| existing.revision < saved.revision);
        self.accept_cell_write(saved, w, cx);
        if refresh {
            self.refresh_mirror_dependents(self.board, item, column, None, w, cx);
        }
    }

    pub(crate) fn accept_item_cell(
        &mut self,
        board: Uuid,
        saved: TypedCell,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.board == board {
            self.accept_cell_save(saved, w, cx);
        }
    }

    fn accept_cell_write(&mut self, saved: TypedCell, w: &mut Window, cx: &mut Context<Self>) {
        let Some(&index) = self
            .columns
            .cell_index
            .get(&(saved.column_id, saved.item_id))
        else {
            return;
        };
        let Some(columns) = &mut self.columns.accepted else {
            return;
        };
        if columns.cells[index].revision > saved.revision {
            return;
        }
        let kind = saved.value.kind();
        let refresh_summary = summarizes(kind)
            && columns.cells[index].value != saved.value
            && self.read.search_revision().is_none();
        columns.cells[index] = saved.clone();
        if self.accepted_table_query.is_some() {
            self.refresh_item_derived(saved.item_id, saved.revision, Some(kind), w, cx);
            return;
        }
        let Some(mut row) = self
            .read
            .groups()
            .iter()
            .flat_map(|group| group.items())
            .find(|item| item.id == saved.item_id)
            .cloned()
        else {
            return;
        };
        let refresh_summary = refresh_summary && row.parent_item_id.is_none();
        if row.revision.checked_add(1) != Some(saved.revision) {
            if saved.revision > row.revision {
                if self.read.search_revision().is_none()
                    && !(kind == ColumnKind::Text && self.read.is_structure())
                {
                    self.columns.refresh_needed = true;
                }
                self.refresh_item_derived(saved.item_id, saved.revision, Some(kind), w, cx);
            }
            if refresh_summary {
                self.refresh_group_summaries(w, cx);
            }
            return;
        }
        // The write checked this exact row revision. Unchanged siblings can
        // use the new revision without reading the whole table again.
        row.revision = saved.revision;
        for column in &columns.columns {
            let slot = (column.id, saved.item_id);
            let Some(&index) = self.columns.cell_index.get(&slot) else {
                continue;
            };
            let other = &mut columns.cells[index];
            if other.revision >= saved.revision {
                continue;
            }
            if matches!(
                other.value.kind(),
                ColumnKind::ConnectBoards | ColumnKind::Dependency | ColumnKind::Mirror
            ) || derived_kind(other.value.kind(), true)
            {
                continue;
            }
            other.revision = saved.revision;
            if let Some(editor) = self.columns.text.get(&(other.column_id, other.item_id)) {
                editor.update(cx, |editor, _| editor.advance_revision(saved.revision));
            }
        }
        self.status
            .advance_row_revision(saved.item_id, saved.revision);
        self.read.accept_item_name(&row);
        if let Some(editor) = self.rows.get(&row.id) {
            editor.update(cx, |editor, cx| {
                editor.sync(&row, self.read.is_editable(), cx)
            });
        }
        self.refresh_item_derived(saved.item_id, saved.revision, Some(kind), w, cx);
        if refresh_summary {
            self.refresh_group_summaries(w, cx);
        }
    }

    pub(super) fn refresh_group_summaries(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.accepted_table_query.is_some() {
            self.project_table_view(w, cx);
            return;
        }
        if !self.read.is_structure()
            || !self
                .read
                .groups()
                .iter()
                .any(|group| group.summaries().is_some())
        {
            return;
        }
        if self.columns.summary_request.is_some() {
            self.columns.summary_dirty = true;
            return;
        }
        let (binding, board) = (self.binding.clone(), self.board);
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        let search_revision = self.read.search_revision();
        self.columns.summary_request = Some(cx.spawn_in(w, async move |table, cx| {
            let read =
                session::table_structure_with_filters(&binding, board, &search, &filters).await;
            let _ = table.update_in(cx, |table, w, cx| {
                table.columns.summary_request = None;
                if std::mem::take(&mut table.columns.summary_dirty) {
                    table.refresh_group_summaries(w, cx);
                    return;
                }
                if table.board != board
                    || table.window_search() != search
                    || table.view_filters != filters
                {
                    return;
                }
                let current_projection =
                    search_revision.is_some() && table.read.search_revision() == search_revision;
                match read {
                    Ok((read, _)) => {
                        if table.read.replace_summaries(&read) {
                            cx.notify();
                        } else if current_projection && read.search_revision() != search_revision {
                            table.external_board_change(w, cx);
                        }
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                        cx.emit(AccessLost(error))
                    }
                    Err(_) if current_projection => table.external_board_change(w, cx),
                    Err(_) => {}
                }
            });
        }));
    }

    pub(super) fn refresh_item_derived(
        &mut self,
        item: Uuid,
        revision: i64,
        kind: Option<ColumnKind>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.accepted_table_query.clone();
        let Some(columns) = &self.columns.accepted else {
            return;
        };
        let with_progress = kind == Some(ColumnKind::Status);
        let projection_revision = self.read.search_revision();
        let check_placement = projection_revision.is_some()
            || (kind == Some(ColumnKind::Text) && self.read.is_structure());
        if (revision < 2 && query.is_none())
            || columns.actor_id.is_nil()
            || columns.board_revision != self.read.revision()
            || (!check_placement
                && !columns.columns.iter().any(|column| {
                    derived_kind(column.kind, with_progress)
                        && self
                            .accepted_value(column.id, item)
                            .is_none_or(|cell| cell.revision < revision)
                }))
        {
            return;
        }
        if query.is_some() {
            if let Some(queued) = self.columns.projected_reads.get_mut(&item) {
                *queued = Some(queued.unwrap_or(1).max(revision));
                return;
            }
            // A bulk edit should not launch a structure and row read per item.
            if self.search_task.is_some() || self.columns.projected_reads.len() >= 2 {
                self.refresh_projection(w, cx);
                return;
            }
        }
        let Some(ordinal) = self.loaded_item_ordinal(item) else {
            if query.is_some() {
                self.refresh_projection(w, cx);
            }
            return;
        };
        if query.is_some() {
            self.columns.projected_reads.insert(item, None);
        }
        let (binding, board, actor, board_revision, view_revision) = (
            self.binding.clone(),
            self.board,
            columns.actor_id,
            columns.board_revision,
            self.read.view_revision(),
        );
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        self.saves.retain(|task| !task.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            #[expect(
                clippy::large_enum_variant,
                reason = "Short-lived UI read result is matched immediately; boxing adds an allocation per row"
            )]
            enum SavedRowRead {
                Projected(row_windows::StatusRowRead),
                Unfiltered(TableWindow),
            }

            let result = if check_placement {
                row_windows::read_projected_saved_row(
                    &binding,
                    board,
                    item,
                    ordinal,
                    &search,
                    &filters,
                    query.as_ref(),
                )
                .await
                .map(SavedRowRead::Projected)
            } else {
                session::table_window_with_filters(&binding, board, ordinal, 1, &search, &filters)
                    .await
                    .map(SavedRowRead::Unfiltered)
            };
            let _ = table.update_in(cx, |table, w, cx| {
                let queued = query
                    .as_ref()
                    .and_then(|_| table.columns.projected_reads.remove(&item).flatten());
                if let Some(next) = queued
                    && table.board == board
                    && !matches!(
                        result,
                        Err(EditError::PermissionDenied | EditError::SessionRejected)
                    )
                {
                    table.refresh_item_derived(item, revision.max(next), kind, w, cx);
                    return;
                }
                if table.board != board
                    || table.accepted_table_query != query
                    || table.window_search() != search
                    || table.view_filters != filters
                    || table.read.revision() != board_revision
                    || table.read.view_revision() != view_revision
                    || !table.columns.accepted.as_ref().is_some_and(|current| {
                        current.actor_id == actor && current.board_revision == board_revision
                    })
                {
                    return;
                }
                let accepted = match result {
                    Ok(SavedRowRead::Projected(row)) => {
                        let current_revision = table.read.search_revision();
                        if current_revision != projection_revision
                            && row.search_revision() != current_revision
                        {
                            table.refresh_item_derived(item, revision, kind, w, cx);
                            return;
                        }
                        match row {
                            row_windows::StatusRowRead::Present(layout, window) => {
                                table.accept_changed_row(item, revision, layout, *window, w, cx)
                            }
                            row_windows::StatusRowRead::Removed(layout, columns, saved) => table
                                .accept_status_removal(
                                    item, revision, layout, columns, saved, w, cx,
                                ),
                        }
                    }
                    Ok(SavedRowRead::Unfiltered(window)) => {
                        table.accept_item_derived(
                            item,
                            revision,
                            ordinal,
                            with_progress,
                            window,
                            cx,
                        );
                        return;
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                        cx.emit(AccessLost(error));
                        return;
                    }
                    Err(_) => false,
                };
                if check_placement {
                    if !accepted {
                        if query.is_some() {
                            table.refresh_projection(w, cx);
                            return;
                        }
                        table.reconcile = true;
                        table.message = "Saved. Reload the board to see the current results.";
                    }
                    cx.notify();
                }
            });
        }));
    }

    fn loaded_item_ordinal(&self, item: Uuid) -> Option<usize> {
        if self.read.is_structure() {
            self.row_windows.item_ordinal(item)
        } else {
            self.read
                .groups()
                .iter()
                .flat_map(|group| group.items())
                .position(|row| row.id == item)
        }
    }

    fn accept_item_derived(
        &mut self,
        item: Uuid,
        saved_revision: i64,
        ordinal: usize,
        with_progress: bool,
        window: TableWindow,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.item_title(item, cx) else {
            return;
        };
        let Some(current_revision) = self
            .read
            .groups()
            .iter()
            .flat_map(|group| group.items())
            .find_map(|row| (row.id == item).then_some(row.revision))
        else {
            return;
        };
        let [read_item] = window.items.as_slice() else {
            return;
        };
        if window.offset != ordinal
            || self.loaded_item_ordinal(item) != Some(ordinal)
            || window.board_revision != self.read.revision()
            || window.view_revision != self.read.view_revision()
            || window.search_revision != self.read.search_revision()
            || read_item.id != item
            || read_item.revision < current_revision.max(saved_revision)
        {
            return;
        }
        let Some(columns) = self.columns.accepted.as_mut() else {
            return;
        };
        if window.columns.actor_id != columns.actor_id
            || window.columns.board_revision != columns.board_revision
        {
            return;
        }
        for cell in window.columns.cells.into_iter().filter(|cell| {
            cell.item_id == item
                && cell.revision == read_item.revision
                && derived_kind(cell.value.kind(), with_progress)
        }) {
            let Some(column) = columns
                .columns
                .iter()
                .find(|column| column.id == cell.column_id && column.kind == cell.value.kind())
            else {
                continue;
            };
            let id = (cell.column_id, item);
            if let Some(&index) = self.columns.cell_index.get(&id) {
                if columns.cells[index].revision >= cell.revision {
                    continue;
                }
                columns.cells[index] = cell.clone();
            } else {
                self.columns.cell_index.insert(id, columns.cells.len());
                columns.cells.push(cell.clone());
            }
            if let Some(view) = self.columns.text.get(&id) {
                view.update(cx, |view, cx| {
                    view.sync(&cell, &column.title, &name, &column.labels, cx)
                });
            }
            cx.notify();
        }
    }
    fn discover_cell_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(actor) = self.columns.accepted.as_ref().map(|read| read.actor_id) else {
            return;
        };
        let generation = self.columns.generation;
        let (binding, board) = (self.binding.clone(), self.board);
        self.columns.drafts = Some(cx.spawn_in(w, async move |table, cx| {
            let stored = binding.stored_cell_drafts(actor, board).await;
            let _ = table.update_in(cx, |table, w, cx| {
                if table.columns.generation != generation
                    || !table
                        .columns
                        .accepted
                        .as_ref()
                        .is_some_and(|read| read.actor_id == actor)
                {
                    return;
                }
                table.columns.draft_error = false;
                match stored {
                    Ok(stored) => table.recover_stored_cells(stored, w, cx),
                    Err(()) => table.columns.draft_error = true,
                }
                cx.notify();
            });
        }));
    }
    pub(super) fn recover_stored_cells(
        &mut self,
        stored: Vec<session::StoredCellDraft>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(actor) = self.columns.accepted.as_ref().map(|read| read.actor_id) else {
            return;
        };
        for stored in stored {
            let id = (stored.column, stored.item);
            if self.columns.text.contains_key(&id) {
                continue;
            }
            match TextCell::stored_failure(&stored.value) {
                Ok(true) => {
                    let cell = cx.new(|cx| {
                        TextCell::orphan(self.binding.clone(), actor, self.board, &stored, w, cx)
                    });
                    self.retain_text_cell(id, cell, w, cx);
                }
                Ok(false) => {
                    self.materialize_text_cell(id, w, cx);
                }
                Err(()) => self.columns.draft_error = true,
            }
        }
        self.configure_text_cells(cx);
        cx.notify();
    }

    pub(super) fn cell_controls_blocked(&self) -> bool {
        self.host_busy
            || self.editor.is_some()
            || self.columns.editor.is_some()
            || self.views_open
            || self.status.labels_active()
    }

    pub(super) fn configure_text_cells(&self, cx: &mut Context<Self>) {
        let blocked = self.cell_controls_blocked();
        for cell in self.columns.text.values() {
            cell.update(cx, |cell, cx| {
                cell.configure(self.presentation, self.read.is_editable(), blocked, cx)
            });
        }
        for cell in self.columns.files.values() {
            cell.update(cx, |cell, cx| {
                cell.configure(self.presentation, self.read.is_editable(), blocked, cx)
            });
        }
        for cell in self.columns.connections.values() {
            cell.update(cx, |cell, cx| {
                cell.configure(
                    self.presentation,
                    self.read.is_editable(),
                    self.read.is_manageable(),
                    blocked,
                    cx,
                )
            });
        }
    }
    pub(super) fn text_pending(&self, cx: &App) -> bool {
        self.columns
            .text
            .values()
            .any(|cell| cell.read(cx).pending())
            || self
                .columns
                .files
                .values()
                .any(|cell| cell.read(cx).pending())
            || self
                .columns
                .connections
                .values()
                .any(|cell| cell.read(cx).pending())
    }
    pub(super) fn text_work(&self, cx: &App) -> bool {
        self.columns
            .text
            .values()
            .any(|cell| cell.read(cx).has_work())
            || self
                .columns
                .files
                .values()
                .any(|cell| cell.read(cx).has_work())
            || self
                .columns
                .connections
                .values()
                .any(|cell| cell.read(cx).has_work())
    }
    pub(super) fn exact_commands_blocked(&self, cx: &App) -> bool {
        if self.table_settings_open(cx) {
            return true;
        }
        self.busy() || self.text_pending(cx) || self.time_write_active()
    }
    pub(super) fn refresh_text_board(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.columns.refresh_needed
            || self.text_pending(cx)
            || self.pending
            || self.rows.values().any(|row| row.read(cx).has_request())
        {
            return;
        }
        self.columns.refresh_needed = false;
        self.reconcile = true;
        self.message = "Reload the board to refresh current items.";
        self.reload(w, cx);
    }

    fn column_definitions(&self) -> &[BoardColumn] {
        if let Some(columns) = &self.columns.presented {
            return columns;
        }
        self.columns
            .accepted
            .as_ref()
            .map_or(&[], |read| &read.columns)
    }

    pub(super) fn column_viewport(
        &self,
        width: gpui_kit::Pixels,
        offset: f32,
        window: &Window,
        cx: &App,
    ) -> ColumnViewport {
        let (fixed, viewport, fallback) = crate::board_chrome::board_column_viewport(
            width,
            self.presentation,
            offset,
            self.table_name_width(),
            window,
        );
        let columns = self.column_definitions();
        let mut starts = Vec::with_capacity(columns.len() + 2);
        starts.push(0.);
        let mut last = 0.;
        if columns.is_empty() && self.columns.accepted.is_none() && !self.read.is_name_only() {
            last = fallback;
            starts.push(last);
        }
        for column in columns {
            last += self.column_width(column) as f32 / 16.;
            starts.push(last);
        }
        let first = starts[1..].partition_point(|edge| *edge <= viewport.start);
        let end = starts[..starts.len() - 1].partition_point(|edge| *edge < viewport.end);
        let visible = first..end.max(first);
        let styles = visible
            .clone()
            .map(|index| {
                crate::BoardRow::cell_style(
                    fixed + starts[index],
                    starts[index + 1] - starts[index],
                    cx.theme().border,
                )
            })
            .collect();
        let trailing = last < viewport.end && last + 4.25 > viewport.start;
        ColumnViewport {
            user: self.binding.user_presentation(),
            starts,
            visible,
            styles,
            fixed,
            last,
            trailing,
        }
    }

    /// The accepted width, or the live divider drag before it is saved.
    fn column_width(&self, column: &BoardColumn) -> i64 {
        self.columns
            .resize
            .as_ref()
            .filter(|resize| resize.column == column.id)
            .map_or(column.width, |resize| resize.width)
            .clamp(48, 800)
    }

    pub(super) fn begin_column_resize(
        &mut self,
        column: Uuid,
        x: gpui_kit::Pixels,
        cx: &mut Context<Self>,
    ) {
        if !self.read.is_manageable() || self.busy() {
            return;
        }
        let width = if column.is_nil() && self.table_settings(cx).is_some() {
            (self.table_name_width().unwrap_or(22.5) * 16.).round() as i64
        } else if let Some(entry) = self
            .column_definitions()
            .iter()
            .find(|entry| entry.id == column)
        {
            entry.width
        } else {
            return;
        };
        self.columns.resize = Some(ColumnResize {
            column,
            start_x: f32::from(x),
            start_width: width,
            width,
            moved: false,
        });
        cx.notify();
    }

    pub(super) fn move_column_resize(
        &mut self,
        x: gpui_kit::Pixels,
        rem_size: gpui_kit::Pixels,
        cx: &mut Context<Self>,
    ) {
        let Some(resize) = &mut self.columns.resize else {
            return;
        };
        let delta = (f32::from(x) - resize.start_x) * 16. / f32::from(rem_size).max(1.);
        let width = (resize.start_width as f32 + delta).round() as i64;
        let width = width.clamp(48, 800);
        if width != resize.width {
            resize.width = width;
            resize.moved |= width != resize.start_width;
            cx.notify();
        }
    }

    pub(super) fn cancel_column_resize(&mut self, cx: &mut Context<Self>) -> bool {
        let cancelled = self.columns.resize.take().is_some();
        if cancelled {
            cx.notify();
        }
        cancelled
    }

    /// Save the released width once. A failure keeps the accepted width and
    /// offers the ordinary Reload columns notice.
    pub(super) fn finish_column_resize(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(resize) = self.columns.resize.take() else {
            return false;
        };
        if !resize.moved || resize.width == resize.start_width {
            cx.notify();
            return false;
        }
        if let Some(mut settings) = self.table_settings(cx) {
            let id = if resize.column.is_nil() {
                "$name".into()
            } else {
                resize.column.to_string()
            };
            settings.column_widths.retain(|width| width.column_id != id);
            settings
                .column_widths
                .push(boardcraft_client::ViewColumnWidth::new(
                    id,
                    resize.width as i32,
                ));
            self.change_table_settings(settings, super::map::Section::Columns, true, w, cx);
            return true;
        }
        let Some(snapshot) = self.columns.accepted.clone() else {
            cx.notify();
            return false;
        };
        let Some(column) = snapshot
            .columns
            .iter()
            .find(|column| column.id == resize.column)
            .cloned()
        else {
            cx.notify();
            return false;
        };
        self.columns.state_error = false;
        let input = CreateColumn {
            id: column.id,
            board_revision: snapshot.board_revision,
            column_revision: column.revision,
            title: column.title.clone(),
            kind: column.kind,
            position: column.position,
            width: resize.width,
            connection_config: None,
            preserve_text_on_connect: false,
            button: None,
            auto_number: None,
            progress_tracking: None,
            done_status_labels: None,
            labels: None,
            formula: None,
            mirror: None,
            extraction: None,
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.saves.retain(|task| !task.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            let result = session::create_column(&binding, board, &input, &executor).await;
            let _ = table.update_in(cx, |table, w, cx| {
                match result {
                    Ok(read) => table.accept_columns(read, w, cx),
                    Err(ColumnSaveError::Edit(error)) => {
                        table.columns.state_error = true;
                        if matches!(
                            error,
                            EditError::PermissionDenied | EditError::SessionRejected
                        ) {
                            cx.emit(AccessLost(error));
                        }
                    }
                    Err(_) => table.columns.state_error = true,
                }
                cx.notify();
            });
        }));
        cx.notify();
        true
    }

    pub(super) fn has_column_summary(&self) -> bool {
        self.column_definitions()
            .iter()
            .any(|column| summarizes(column.kind))
    }

    pub(super) fn ordered_columns(&self) -> Vec<BoardColumn> {
        self.column_definitions().to_vec()
    }
    pub(super) fn column_cells(
        &self,
        mut row: crate::BoardRow,
        tracks: &ColumnViewport,
        item: Uuid,
        name: &str,
        retain_editor: bool,
        cx: &mut Context<Self>,
    ) -> crate::BoardRow {
        row = row
            .column_extent(tracks.extent())
            .when_some(self.table_name_width(), |row, width| row.name_width(width));
        let columns = self.column_definitions();
        if columns.is_empty() {
            return if let Some(style) = tracks.style(0) {
                row.direct_cell(self.status_cell(item, name, style, cx))
            } else {
                row
            };
        }
        let active = (retain_editor && tracks.visible.len() < columns.len()).then(|| {
            let mirror = self.mirror_slot(cx);
            columns
                .iter()
                .enumerate()
                .filter(|(index, column)| {
                    !tracks.visible.contains(index)
                        && (self.status.editing_slot(column.id, item)
                            || mirror == Some((column.id, item))
                            || self
                                .columns
                                .text
                                .get(&(column.id, item))
                                .is_some_and(|cell| cell.read(cx).is_editing()))
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>()
        });
        for index in tracks.visible.clone().chain(active.into_iter().flatten()) {
            let column = &columns[index];
            let style = tracks.style(index);
            let cell = match column.kind {
                ColumnKind::ConnectBoards | ColumnKind::Dependency => self
                    .columns
                    .connections
                    .get(&(column.id, item))
                    .map_or_else(
                        || div().child("Loading…").into_any_element(),
                        |cell| cell.clone().into_any_element(),
                    ),
                ColumnKind::Files => self.columns.files.get(&(column.id, item)).map_or_else(
                    || div().child("Loading…").into_any_element(),
                    |cell| cell.clone().into_any_element(),
                ),
                ColumnKind::Status => {
                    if let Some(style) = style {
                        row = row
                            .direct_cell(self.status_cell_in_column(column, item, name, style, cx));
                        continue;
                    }
                    self.status_cell_in_column(column, item, name, &StyleRefinement::default(), cx)
                }
                ColumnKind::Formula => {
                    formula::cell(column, item, self.accepted_value(column.id, item), cx)
                }
                ColumnKind::ExtractInfo => extraction::cell(self, column, item, name, cx),
                ColumnKind::Mirror => mirror::cell(self, column, item, name, cx),
                ColumnKind::TimeTracking => time_tracking::cell(self, column, item, name, cx),
                ColumnKind::Text
                | ColumnKind::LongText
                | ColumnKind::Number
                | ColumnKind::Checkbox
                | ColumnKind::Rating
                | ColumnKind::ColorPicker
                | ColumnKind::Link
                | ColumnKind::Email
                | ColumnKind::Phone
                | ColumnKind::Hour
                | ColumnKind::Country
                | ColumnKind::Week
                | ColumnKind::Location
                | ColumnKind::Timeline
                | ColumnKind::WorldClock
                | ColumnKind::Doc
                | ColumnKind::Vote
                | ColumnKind::ItemId
                | ColumnKind::CreationLog
                | ColumnKind::LastUpdated
                | ColumnKind::ProgressTracking
                | ColumnKind::AutoNumber
                | ColumnKind::Button
                | ColumnKind::People
                | ColumnKind::Dropdown
                | ColumnKind::Tags
                | ColumnKind::Date => {
                    let id = (column.id, item);
                    if let Some(cell) = self.columns.text.get(&id) {
                        cell.clone().into_any_element()
                    } else if let Some((value, style)) =
                        self.accepted_value(column.id, item).zip(style)
                    {
                        row = row.direct_cell(TextCell::idle(
                            &value.value,
                            &self.columns.people,
                            &tracks.user,
                            column,
                            item,
                            name,
                            self.presentation,
                            !self.read.is_editable() || self.busy(),
                            style,
                            cx.listener(move |table, _, w, cx| {
                                if let Some(cell) = table.materialize_text_cell(id, w, cx) {
                                    cell.update(cx, |cell, cx| cell.open_from_idle(w, cx));
                                }
                                cx.notify();
                            }),
                            cx,
                        ));
                        continue;
                    } else {
                        div().child("Loading…").into_any_element()
                    }
                }
            };
            row = tracks.cell(row, index, cell);
        }
        row
    }
    pub(super) fn column_headers(
        &self,
        mut row: crate::BoardRow,
        group: &str,
        tracks: &ColumnViewport,
        cx: &mut Context<Self>,
    ) -> crate::BoardRow {
        row = row
            .column_extent(tracks.extent())
            .when_some(self.table_name_width(), |row, width| row.name_width(width));
        let columns = self.column_definitions();
        if columns.is_empty() && tracks.visible.contains(&0) {
            row = tracks.cell(row, 0, self.status_header());
        }
        for index in tracks.visible.clone().filter(|_| !columns.is_empty()) {
            let column = &columns[index];
            let can_manage = self.read.is_manageable()
                && self
                    .columns
                    .accepted
                    .as_ref()
                    .is_some_and(|read| read.can_manage);
            let id = column.id;
            let title = column.title.clone();
            let mut header = div()
                .id(key(format!("column-header-{group}-{id}")))
                .role(Role::ColumnHeader)
                .test_support()
                .w_full()
                .h_full()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .pr(rems(0.5))
                .child(
                    Button::new(key(format!("column-title-{group}-{id}")))
                        .ghost()
                        .rounded_none()
                        .flex_1()
                        .min_w_0()
                        .disabled(!can_manage)
                        .accessibility_label(title.clone())
                        .child(div().min_w_0().truncate().child(title))
                        .on_click(cx.listener(
                            move |table, event: &gpui_kit::ClickEvent, w, cx| {
                                if event.click_count() == 2 || event.is_keyboard() {
                                    table.open_column_settings(id, w, cx);
                                }
                            },
                        )),
                );
            if Self::table_sortable_column(column.kind) {
                header = header.children(self.table_sort_controls(
                    group,
                    &id.to_string(),
                    &column.title,
                    cx,
                ));
            }
            if can_manage && column.width >= 80 {
                header = header.child(self.column_menu_button(column, group, cx));
            }
            if !self.presentation.is_touch() && can_manage {
                header = header.child(self.column_resize_handle(column, group, cx));
            }
            row = tracks.cell(row, index, header);
        }
        row.when(tracks.trailing, |row| {
            row.trailing(self.add_column_trigger(group, cx))
        })
    }
    fn column_resize_handle(
        &self,
        column: &BoardColumn,
        group: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.resize_handle(column.id, column.title.clone(), group, cx)
    }

    pub(super) fn name_resize_handle(
        &self,
        group: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        (!self.presentation.is_touch()
            && self.read.is_manageable()
            && self.table_settings(cx).is_some())
        .then(|| self.resize_handle(Uuid::nil(), "Item".into(), group, cx))
    }

    fn resize_handle(
        &self,
        id: Uuid,
        title: String,
        group: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(key(format!("column-resize-{group}-{id}")))
            .aria_label(format!("Resize {title}"))
            .test_support()
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(rems(0.5))
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |table, event: &MouseDownEvent, _, cx| {
                    table.begin_column_resize(id, event.position.x, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|table, _: &gpui_kit::MouseUpEvent, w, cx| {
                    table.finish_column_resize(w, cx);
                }),
            )
            .into_any_element()
    }
    fn column_menu_button(
        &self,
        column: &BoardColumn,
        group: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = column.id;
        let title = column.title.clone();
        Button::new(key(format!("column-menu-{group}-{id}")))
            .label("...")
            .accessibility_label(format!("Column menu for {title}"))
            .ghost()
            .rounded_none()
            .flex_shrink_0()
            .when(self.presentation.is_touch(), |button| {
                button.min_w(rems(2.75)).min_h(rems(2.75))
            })
            .on_click(cx.listener(move |table, _, w, cx| table.open_column_menu(id, w, cx)))
            .into_any_element()
    }

    pub(super) fn open_column_menu(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.columns.accepted.clone() else {
            return;
        };
        if !self.read.is_manageable() || !snapshot.can_manage || self.busy() {
            return;
        }
        if !snapshot.columns.iter().any(|column| column.id == id) {
            return;
        }
        let owner = cx.weak_entity();
        let menu = cx.new(|_cx| ColumnMenu {
            owner: owner.clone(),
            id,
        });
        w.open_dialog(cx, move |dialog, _w, _cx| {
            dialog
                .title("Column menu")
                .close_button(true)
                .overlay_closable(false)
                .keyboard(false)
                .child(menu.clone())
                .on_close(move |_, _, _| {})
        });
        cx.notify();
    }
    pub(super) fn open_dropdown_options(
        &mut self,
        id: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(snapshot) = self.columns.accepted.clone() else {
            return;
        };
        if !self.read.is_manageable() || !snapshot.can_manage || self.busy() {
            return;
        }
        let Some(column) = snapshot
            .columns
            .iter()
            .find(|column| column.id == id && column.kind == ColumnKind::Dropdown)
        else {
            return;
        };
        let owner = cx.weak_entity();
        let editor = cx.new(|cx| {
            DropdownOptionsEditor::new(
                owner.clone(),
                self.binding.clone(),
                self.board,
                id,
                snapshot.board_revision,
                column.revision,
                column.labels.clone(),
                w,
                cx,
            )
        });
        w.open_dialog(cx, move |dialog, _w, _cx| {
            dialog
                .title("Dropdown options")
                .close_button(true)
                .overlay_closable(false)
                .keyboard(false)
                .child(editor.clone())
                .on_close(move |_, _, _| {})
        });
        cx.notify();
    }
    pub(super) fn open_column_removal(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.columns.accepted.clone() else {
            return;
        };
        if !self.read.is_manageable() || !snapshot.can_manage || self.busy() {
            return;
        }
        let Some(column) = snapshot.columns.iter().find(|column| column.id == id) else {
            return;
        };
        let title = column.title.clone();
        self.columns.menu = None;
        let owner = cx.weak_entity();
        let removal = cx.new(|_cx| ColumnRemoval {
            owner: owner.clone(),
            binding: self.binding.clone(),
            board: self.board,
            snapshot: snapshot.clone(),
            column: id,
            title: title.clone(),
            busy: false,
            error: None,
            request: None,
        });
        let cancel = removal.downgrade();
        w.open_dialog(cx, move |dialog, _w, cx| {
            let removal = removal.clone();
            let cancel = cancel.clone();
            let busy = removal.read(cx).busy;
            dialog
                .title("Delete this column?")
                .close_button(!busy)
                .overlay_closable(false)
                .keyboard(false)
                .child(removal)
                .on_close(move |_, _, _| {})
                .on_cancel(move |_, w, cx| {
                    let _ = cancel.update(cx, |removal, cx| removal.cancel(w, cx));
                    false
                })
        });
        cx.notify();
    }
    pub(super) fn hide_column(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut settings) = self.table_settings(cx) {
            let id = id.to_string();
            if !settings.hidden_column_ids.contains(&id) {
                settings.hidden_column_ids.push(id);
            }
            self.change_table_settings(settings, super::map::Section::Columns, true, w, cx);
            return;
        }
        let Some(snapshot) = self.columns.accepted.clone() else {
            return;
        };
        if !self.read.is_manageable() || !snapshot.can_manage || self.busy() {
            return;
        }
        if !snapshot.columns.iter().any(|column| column.id == id) {
            return;
        }
        self.columns.menu = None;
        self.columns.state_error = false;
        let input = SetColumnState {
            board_revision: snapshot.board_revision,
            state: ColumnState::Hidden,
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        let table = cx.weak_entity();
        cx.spawn_in(w, async move |_, cx| {
            let result = session::set_column_state(&binding, board, id, &input, &executor).await;
            let _ = table.update_in(cx, |table, w, cx| {
                match result {
                    Ok(read) => {
                        table.accept_columns(read, w, cx);
                        table.reconcile = true;
                    }
                    Err(error) => {
                        table.columns.state_error = true;
                        if matches!(
                            error,
                            EditError::PermissionDenied | EditError::SessionRejected
                        ) {
                            cx.emit(AccessLost(error));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn restore_column(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut settings) = self.table_settings(cx)
            && settings.hidden_column_ids.contains(&id.to_string())
        {
            settings
                .hidden_column_ids
                .retain(|column| column != &id.to_string());
            self.change_table_settings(settings, super::map::Section::Columns, true, w, cx);
            return;
        }
        let Some(snapshot) = self.columns.accepted.clone() else {
            return;
        };
        if !self.read.is_manageable() || !snapshot.can_manage || self.busy() {
            return;
        }
        self.columns.undo_error = false;
        let input = SetColumnState {
            board_revision: snapshot.board_revision,
            state: ColumnState::Active,
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        let table = cx.weak_entity();
        cx.spawn_in(w, async move |_, cx| {
            let result = session::set_column_state(&binding, board, id, &input, &executor).await;
            let _ = table.update_in(cx, |table, w, cx| {
                match result {
                    Ok(read) => {
                        table.accept_columns(read, w, cx);
                        table.columns.undo = None;
                        table.reconcile = true;
                    }
                    Err(error) => {
                        table.columns.undo_error = true;
                        if matches!(
                            error,
                            EditError::PermissionDenied | EditError::SessionRejected
                        ) {
                            cx.emit(AccessLost(error));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn move_column(
        &mut self,
        id: Uuid,
        direction: i64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut settings) = self.table_settings(cx) {
            let mut order = self
                .ordered_columns()
                .iter()
                .map(|column| column.id.to_string())
                .collect::<Vec<_>>();
            let Some(index) = order.iter().position(|column| column == &id.to_string()) else {
                return;
            };
            let next = index as i64 + direction;
            if next < 0 || next as usize >= order.len() {
                return;
            }
            order.swap(index, next as usize);
            if let Some(schema) = &self.columns.accepted {
                for column in &schema.columns {
                    let id = column.id.to_string();
                    if !order.contains(&id) {
                        order.push(id);
                    }
                }
            }
            order.insert(0, "$name".into());
            settings.column_order = order;
            self.change_table_settings(settings, super::map::Section::Columns, true, w, cx);
            return;
        }
        let Some(snapshot) = self.columns.accepted.clone() else {
            return;
        };
        if !self.read.is_manageable() || !snapshot.can_manage || self.busy() {
            return;
        }
        let mut order = snapshot
            .columns
            .iter()
            .map(|column| column.id)
            .collect::<Vec<_>>();
        let Some(index) = order.iter().position(|column| *column == id) else {
            return;
        };
        let next = index as i64 + direction;
        if next < 0 || next as usize >= order.len() {
            return;
        }
        order.swap(index, next as usize);
        self.columns.menu = None;
        self.columns.order_error = false;
        let input = ReorderColumns {
            board_revision: snapshot.board_revision,
            column_ids: order,
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        let table = cx.weak_entity();
        cx.spawn_in(w, async move |_, cx| {
            let result = session::reorder_columns(&binding, board, &input, &executor).await;
            let _ = table.update_in(cx, |table, w, cx| {
                match result {
                    Ok(read) => {
                        table.accept_columns(read, w, cx);
                        table.reconcile = true;
                    }
                    Err(error) => {
                        table.columns.order_error = true;
                        if matches!(
                            error,
                            EditError::PermissionDenied | EditError::SessionRejected
                        ) {
                            cx.emit(AccessLost(error));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn blank_column_cells(
        &self,
        mut row: crate::BoardRow,
        tracks: &ColumnViewport,
    ) -> crate::BoardRow {
        row = row
            .column_extent(tracks.extent())
            .when_some(self.table_name_width(), |row, width| row.name_width(width));
        for index in tracks.visible.clone() {
            row = tracks.cell(row, index, div().w_full().h_full());
        }
        row
    }

    pub(super) fn column_summary(
        &self,
        group: &str,
        horizontal_offset: f32,
        width: gpui_kit::Pixels,
        tracks: &ColumnViewport,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let columns = self.column_definitions();
        let group_read = self
            .presented_groups()
            .iter()
            .find(|read| read.id() == group)?;
        let projected = self
            .read
            .column_summaries()
            .iter()
            .filter(|summary| summary.group_id.as_deref() == Some(group))
            .cloned()
            .collect::<Vec<_>>();
        let summaries = if self.read.saved_view().is_some() {
            Some(projected.as_slice())
        } else {
            group_read.summaries()
        };
        let values_loaded =
            summaries.is_some() || group_read.items().len() == group_read.item_count();
        let items = group_read
            .items()
            .iter()
            .filter(|item| item.parent_item_id.is_none())
            .filter(|item| self.matches_search(item.id, cx));
        let mut row = crate::BoardRow::new(div())
            .when_some(self.table_name_width(), |row, width| row.name_width(width))
            .presentation(self.presentation)
            .viewport_width(width)
            .horizontal_offset(horizontal_offset)
            .column_extent(tracks.extent())
            .summary();
        for index in tracks.visible.clone() {
            let column = &columns[index];
            let aggregate = summaries.map(|summaries| {
                summaries
                    .iter()
                    .filter(|summary| summary.column_id == column.id)
            });
            let value = aggregate.clone().and_then(|mut entries| entries.next());
            let mut label = None;
            let mut cell = div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(cx.theme().group_box)
                .border_b_1()
                .border_color(cx.theme().border)
                .when(index == 0, |cell| cell.rounded_bl(rems(0.375)))
                .text_sm();
            if values_loaded && column.kind == ColumnKind::Status {
                cell = cell.children(self.status_distribution(
                    group,
                    column,
                    items.clone().map(|item| item.id),
                    aggregate.map(|entries| {
                        entries.map(|entry| (entry.label_id.as_deref(), entry.count))
                    }),
                    cx,
                ));
            } else if values_loaded && column.kind == ColumnKind::Number {
                let total = if summaries.is_some() {
                    value
                        .and_then(|entry| entry.value.as_deref())
                        .unwrap_or("0")
                        .to_owned()
                } else {
                    boardcraft_client::sum_number_texts(
                        items
                            .clone()
                            .filter_map(|item| self.summary_value(column.id, item.id, cx))
                            .filter_map(|cell| cell.value.content()),
                    )
                };
                label = Some(total.clone());
                cell = cell.child(total);
            } else if values_loaded && column.kind == ColumnKind::Vote {
                let (votes, unique) = if summaries.is_some() {
                    value.map_or((0, 0), |entry| {
                        (
                            entry.count,
                            entry
                                .value
                                .as_deref()
                                .and_then(|value| value.parse().ok())
                                .unwrap_or(0),
                        )
                    })
                } else {
                    let mut votes = 0;
                    let mut voters = std::collections::HashSet::new();
                    for item in items.clone() {
                        if let Some(TypedCell {
                            value: CellValue::Vote(Some(value)),
                            ..
                        }) = self.summary_value(column.id, item.id, cx)
                        {
                            votes += value.voters().len();
                            voters.extend(value.voters());
                        }
                    }
                    (votes, voters.len())
                };
                let vote = if votes == 1 { "vote" } else { "votes" };
                let voter = if unique == 1 { "voter" } else { "voters" };
                cell = cell.child(format!("{votes} {vote} · {unique} {voter}"));
            } else if values_loaded && column.kind == ColumnKind::ProgressTracking {
                let average = if summaries.is_some() {
                    value
                        .and_then(|entry| entry.value.as_deref())
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0)
                } else {
                    let (sum, count) = items.clone().fold((0_u64, 0_u64), |(sum, count), item| {
                        let points = match self
                            .summary_value(column.id, item.id, cx)
                            .map(|cell| &cell.value)
                        {
                            Some(CellValue::ProgressTracking(points)) => u64::from(*points),
                            _ => 0,
                        };
                        (sum + points, count + 1)
                    });
                    (sum + count / 2).checked_div(count).unwrap_or(0) as u16
                };
                cell = cell.child(progress_tracking::bar(
                    key(format!("group-progress-{group}-{}", column.id)),
                    format!("{} group progress", column.title),
                    average,
                    cx,
                ));
            } else if values_loaded && matches!(column.kind, ColumnKind::Date | ColumnKind::Week) {
                let format = self.binding.user_presentation().date_format;
                let summary = if column.kind == ColumnKind::Week {
                    let first = if summaries.is_some() {
                        value.and_then(|entry| entry.start.as_deref())
                    } else {
                        items
                            .clone()
                            .filter_map(|item| self.summary_value(column.id, item.id, cx))
                            .filter_map(|cell| cell.value.content())
                            .min()
                    };
                    first.map_or_else(
                        || "–".into(),
                        |start| {
                            let summary = super::text_cell::week_summary(start, format);
                            if summary.is_empty() {
                                "–".into()
                            } else {
                                summary
                            }
                        },
                    )
                } else {
                    let (first, last) = if summaries.is_some() {
                        value.map_or((None, None), |entry| {
                            (entry.start.as_deref(), entry.end.as_deref())
                        })
                    } else {
                        items
                            .clone()
                            .filter_map(|item| self.summary_value(column.id, item.id, cx))
                            .filter_map(|cell| match &cell.value {
                                CellValue::Date(Some(date)) => Some(date.date.as_str()),
                                _ => None,
                            })
                            .fold((None::<&str>, None::<&str>), |(first, last), day| {
                                (
                                    Some(first.map_or(day, |first| first.min(day))),
                                    Some(last.map_or(day, |last| last.max(day))),
                                )
                            })
                    };
                    match (first, last) {
                        (Some(start), Some(end)) if start == end => {
                            super::text_cell::date_caption(start, true, format)
                        }
                        (Some(start), Some(end))
                            if start
                                .get(..7)
                                .zip(end.get(..7))
                                .is_some_and(|(a, b)| a == b)
                                && format == UserDateFormat::MonthFirst =>
                        {
                            format!(
                                "{} - {}, {}",
                                super::text_cell::date_caption(start, false, format),
                                end.get(8..)
                                    .and_then(|part| part.parse::<u32>().ok())
                                    .unwrap_or(0),
                                end.get(..4).unwrap_or_default()
                            )
                        }
                        (Some(start), Some(end))
                            if start
                                .get(..7)
                                .zip(end.get(..7))
                                .is_some_and(|(a, b)| a == b) =>
                        {
                            format!(
                                "{} - {}",
                                start
                                    .get(8..)
                                    .and_then(|part| part.parse::<u32>().ok())
                                    .unwrap_or(0),
                                super::text_cell::date_caption(end, true, format)
                            )
                        }
                        (Some(start), Some(end)) => format!(
                            "{} - {}",
                            super::text_cell::date_caption(
                                start,
                                start.get(..4) != end.get(..4),
                                format
                            ),
                            super::text_cell::date_caption(end, true, format)
                        ),
                        _ => "–".into(),
                    }
                };
                let hue = group_read
                    .colour()
                    .strip_prefix('#')
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .map(|rgb| gpui_kit::rgb(rgb).into())
                    .unwrap_or(cx.theme().foreground);
                label = Some(summary.clone());
                cell = cell.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .mx_2()
                        .rounded_full()
                        .line_height(rems(1.375))
                        .truncate()
                        .text_center()
                        .when(summary != "–", |range| {
                            range.bg(hue).text_color(gpui_kit::rgb(0xffffff))
                        })
                        .when(summary == "–", |range| {
                            range.text_color(cx.theme().muted_foreground)
                        })
                        .child(summary),
                );
            }
            let cell = if let Some(label) = label {
                cell.id(key(format!("number-total-{group}-{}", column.id)))
                    .role(Role::Cell)
                    .test_support()
                    .aria_label(label)
                    .into_any_element()
            } else {
                cell.into_any_element()
            };
            row = tracks.cell(row, index, cell);
        }
        if tracks.trailing {
            row = row.trailing(
                div()
                    .size_full()
                    .bg(cx.theme().group_box)
                    .border_b_1()
                    .border_l_1()
                    .border_color(cx.theme().border),
            );
        }
        Some(
            div()
                .id(key(format!("column-summary-{group}")))
                .role(Role::Row)
                .aria_label("Group summary")
                .test_support()
                .size_full()
                .child(row)
                .into_any_element(),
        )
    }

    fn status_distribution<'a>(
        &'a self,
        group: &str,
        column: &BoardColumn,
        items: impl Iterator<Item = Uuid>,
        aggregate: Option<impl Iterator<Item = (Option<&'a str>, usize)>>,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let choices = self.status.choices(column.id)?;
        let mut counts = HashMap::new();
        if let Some(aggregate) = aggregate {
            counts.extend(aggregate);
        } else {
            for item in items {
                *counts
                    .entry(self.summary_status(column.id, item)?)
                    .or_insert(0usize) += 1;
            }
        }
        let total: usize = counts.values().sum();
        if total == 0 {
            return None;
        }
        // A missing label uses the trailing empty segment, after the configured palette.
        let mut segments = Vec::new();
        for choice in choices.iter().filter(|choice| choice.key != "empty") {
            if let Some(count) = counts.remove(&Some(choice.key.as_str())) {
                segments.push((Some(choice), count));
            }
        }
        let empty: usize = counts.values().sum();
        if empty > 0 {
            segments.push((choices.iter().find(|choice| choice.key == "empty"), empty));
        }
        let distribution = div()
            .id(key(format!("status-summary-{group}-{}", column.id)))
            .role(Role::Cell)
            .aria_label(format!("{} distribution", column.title))
            .test_support()
            .flex()
            .items_center()
            .w_full()
            .h_full()
            .px_2()
            .children(segments.into_iter().map(|(choice, count)| {
                let key_name = choice.map_or("empty", |choice| choice.key.as_str());
                let label = choice
                    .filter(|choice| !choice.label.is_empty())
                    .map_or("Empty", |choice| choice.label.as_str());
                let fraction = count as f32 / total as f32;
                let caption = SharedString::from(format!(
                    "{label} · {count} ({}%)",
                    (fraction * 100.).round()
                ));
                div()
                    .id(key(format!(
                        "status-summary-{group}-{}-{key_name}",
                        column.id
                    )))
                    .role(Role::Image)
                    .aria_label(caption.clone())
                    .test_support()
                    .tab_index(0)
                    .w(gpui_kit::relative(fraction))
                    .h(rems(1.5))
                    .bg(super::status_column::color(choice, cx))
                    .hover(|segment| segment.h(rems(1.875)))
                    .focus_visible(|segment| segment.h(rems(1.875)))
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(caption.clone()).build(w, cx)
                    })
            }));
        Some(distribution)
    }
    pub(super) fn column_notices(&self, w: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (left, right) = crate::board_chrome::board_content_insets(self.presentation);
        let width = (self.board_viewport.unwrap_or(w.viewport_size().width)
            - w.rem_size() * (left + right))
            .max(gpui_kit::px(0.));
        let horizontal_offset =
            (-self.scroll.offset().x).clamp(gpui_kit::px(0.), self.scroll.max_offset().x);
        let mut notices = Vec::new();
        if let Some(error) = self.columns.retry_read_error {
            let message = match error {
                EditError::Transport => {
                    "The server could not be reached. Retry when the connection is restored."
                }
                EditError::Missing => "This column or item is unavailable. Your draft is retained.",
                _ => "Could not read the current value. Your draft is retained.",
            };
            notices.push(
                div()
                    .id("cell-retry-read-error")
                    .role(Role::Alert)
                    .aria_label(message)
                    .test_support()
                    .relative()
                    .left(horizontal_offset)
                    .w_full()
                    .min_w_0()
                    .max_w(width)
                    .p_3()
                    .border_1()
                    .border_color(cx.theme().danger)
                    .bg(cx.theme().danger.opacity(0.08))
                    .text_size(rems(0.8125))
                    .line_height(rems(0.9375))
                    .child(message)
                    .into_any_element(),
            );
        }
        if self.columns.error {
            notices.push(
                div()
                    .id("columns-read-error")
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Could not load columns.")
                    .child(
                        Button::new("reload-columns")
                            .label("Reload columns")
                            .disabled(self.columns.loading)
                            .on_click(cx.listener(|table, _, w, cx| table.load_columns(w, cx))),
                    )
                    .into_any_element(),
            );
        }
        if self.columns.order_error {
            notices.push(
                div()
                    .id("column-order-error")
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Could not move the column.")
                    .child(
                        Button::new("reload-column-order")
                            .label("Reload columns")
                            .disabled(self.columns.loading)
                            .on_click(cx.listener(|table, _, w, cx| table.load_columns(w, cx))),
                    )
                    .into_any_element(),
            );
        }
        if let Some((id, title)) = &self.columns.undo {
            let id = *id;
            let message = format!("{title} was removed.");
            notices.push(
                div()
                    .id("column-undo")
                    .role(Role::Status)
                    .aria_label(message.clone())
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(message)
                    .child(Button::new("column-undo-action").label("Undo").on_click(
                        cx.listener(move |table, _, w, cx| table.restore_column(id, w, cx)),
                    ))
                    .child(
                        Button::new("column-undo-dismiss")
                            .label("Dismiss")
                            .on_click(cx.listener(|table, _, _, cx| {
                                table.columns.undo = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        if self.columns.undo_error {
            notices.push(
                div()
                    .id("column-undo-error")
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Could not restore the column.")
                    .child(
                        Button::new("reload-column-undo")
                            .label("Reload columns")
                            .disabled(self.columns.loading)
                            .on_click(cx.listener(|table, _, w, cx| table.load_columns(w, cx))),
                    )
                    .into_any_element(),
            );
        }
        if self.columns.state_error {
            notices.push(
                div()
                    .id("column-state-error")
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Could not update the column.")
                    .child(
                        Button::new("reload-column-state")
                            .label("Reload columns")
                            .disabled(self.columns.loading)
                            .on_click(cx.listener(|table, _, w, cx| table.load_columns(w, cx))),
                    )
                    .into_any_element(),
            );
        }
        if let Some(read) = &self.columns.accepted
            && !read.hidden_columns.is_empty()
        {
            let mut notice = div()
                .id("column-hidden-notice")
                .role(Role::Status)
                .aria_label("Hidden columns")
                .test_support()
                .flex()
                .items_center()
                .gap_2()
                .child("Hidden columns:");
            for column in &read.hidden_columns {
                let id = column.id;
                notice = notice.child(
                    Button::new(key(format!("column-show-{id}")))
                        .label(format!("Show {}", column.title))
                        .on_click(
                            cx.listener(move |table, _, w, cx| table.restore_column(id, w, cx)),
                        ),
                );
            }
            notices.push(notice.into_any_element());
        }
        if self.columns.draft_error {
            notices.push(div().id("cell-draft-recovery-error").role(Role::Status).flex().items_center().gap_2().child("Some saved cell changes could not be read. Their saved contents have been kept.")
                .child(Button::new("retry-cell-draft-recovery").label("Retry saved changes").on_click(cx.listener(|table,_,w,cx|table.discover_cell_drafts(w,cx)))).into_any_element());
        }
        for cell in self.columns.text.values() {
            if let Some(notice) = cell.read(cx).notice(cell, width, horizontal_offset, cx) {
                notices.push(notice);
            }
        }
        notices
    }

    fn add_column_trigger(&self, group: &str, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let open = owner.clone();
        let group = group.to_owned();
        let group_change = group.clone();
        let enabled = self.read.is_manageable()
            && self
                .columns
                .accepted
                .as_ref()
                .is_some_and(|read| read.can_manage)
            && !self.busy()
            && !self.text_pending(cx);
        Popover::new(key(format!("add-column-picker-{group}")))
            .open(self.columns.picker.as_deref() == Some(&group))
            // The Popup wrapper, not its percentage-sized Button child, owns
            // the trailing board-row slot's anchor and pointer hit area.
            .trigger_style(gpui_kit::StyleRefinement::default().w_full().h_full())
            .on_open_change(move |shown, w, cx| {
                let _ = open.update(cx, |table, cx| {
                    if *shown {
                        table.columns.picker = Some(group_change.clone());
                        table
                            .columns
                            .picker_scroll
                            .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)));
                        table.columns.search.update(cx, |input, cx| {
                            input.set_value("", w, cx);
                            input.focus(w, cx);
                        });
                    } else if table.columns.picker.as_deref() == Some(&group_change) {
                        table.columns.picker = None;
                    }
                    cx.notify();
                });
            })
            .trigger(
                Button::new(key(format!("add-column-{group}")))
                    .label("+")
                    .accessibility_label("Add column")
                    .ghost()
                    .rounded_none()
                    .w_full()
                    .h_full()
                    .when(self.presentation.is_touch(), |button| {
                        button.min_h(rems(2.75))
                    })
                    .disabled(!enabled),
            )
            .content(move |_, w, cx| {
                let max_height = w.viewport_size().height - gpui_kit::px(96.);
                let popup = cx.weak_entity();
                owner
                    .update(cx, |table, cx| {
                        table.column_picker_content(popup, max_height, cx)
                    })
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .into_any_element()
    }
    fn column_picker_content(
        &self,
        popup: WeakEntity<PopoverState>,
        max_height: gpui_kit::Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let number_owner = owner.clone();
        let number_popup = popup.clone();
        let useful_owner = owner.clone();
        let useful_popup = popup.clone();
        let extraction_owner = owner.clone();
        let extraction_popup = popup.clone();
        let rating_owner = owner.clone();
        let rating_popup = popup.clone();
        let color_owner = owner.clone();
        let color_popup = popup.clone();
        let link_owner = owner.clone();
        let link_popup = popup.clone();
        let country_owner = owner.clone();
        let country_popup = popup.clone();
        let email_owner = owner.clone();
        let email_popup = popup.clone();
        let phone_owner = owner.clone();
        let phone_popup = popup.clone();
        let hour_owner = owner.clone();
        let hour_popup = popup.clone();
        let week_owner = owner.clone();
        let week_popup = popup.clone();
        let location_owner = owner.clone();
        let location_popup = popup.clone();
        let timeline_owner = owner.clone();
        let timeline_popup = popup.clone();
        let world_clock_owner = owner.clone();
        let world_clock_popup = popup.clone();
        let doc_owner = owner.clone();
        let doc_popup = popup.clone();
        let vote_owner = owner.clone();
        let vote_popup = popup.clone();
        let item_id_owner = owner.clone();
        let item_id_popup = popup.clone();
        let creation_log_owner = owner.clone();
        let creation_log_popup = popup.clone();
        let last_updated_owner = owner.clone();
        let last_updated_popup = popup.clone();
        let progress_owner = owner.clone();
        let progress_popup = popup.clone();
        let mirror_owner = owner.clone();
        let mirror_popup = popup.clone();
        let time_tracking_owner = owner.clone();
        let time_tracking_popup = popup.clone();
        let dependency_owner = owner.clone();
        let dependency_popup = popup.clone();
        let auto_number_owner = owner.clone();
        let auto_number_popup = popup.clone();
        let button_owner = owner.clone();
        let button_popup = popup.clone();
        let people_owner = owner.clone();
        let people_popup = popup.clone();
        let dropdown_owner = owner.clone();
        let dropdown_popup = popup.clone();
        let tags_owner = owner.clone();
        let tags_popup = popup.clone();
        let files_owner = owner.clone();
        let files_popup = popup.clone();
        let date_owner = owner.clone();
        let date_popup = popup.clone();
        let long_text_owner = owner.clone();
        let long_text_popup = popup.clone();
        let connect_owner = owner.clone();
        let connect_popup = popup.clone();
        let status_owner = owner.clone();
        let status_popup = popup.clone();
        let query = self.columns.search.read(cx).value().trim().to_lowercase();
        if self.presentation.is_touch() {
            return self.touch_column_picker_content(owner, popup, max_height, &query, cx);
        }
        div()
            .id("column-type-picker")
            .role(Role::Dialog)
            .aria_label("Add a column")
            .flex()
            .flex_col()
            .gap_3()
            .w(rems(22.5))
            .p_3()
            .max_h(max_height)
            .overflow_y_scroll()
            .track_scroll(&self.columns.picker_scroll)
            .child(
                Input::new(&self.columns.search)
                    .id("column-search")
                    .aria_label("Search columns"),
            )
            .when("connect boards".contains(&query), |picker| {
                picker.child(div().text_sm().child("More columns")).child(
                    Button::new("choose-connect-boards-column")
                        .label("Connect boards")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = connect_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = connect_owner.update(cx, |table, cx| {
                                table.open_column_form(w, cx);
                                if let Some(editor) = &table.columns.editor {
                                    editor.update(cx, |editor, cx| {
                                        editor.choose_kind(ColumnKind::ConnectBoards, w, cx)
                                    });
                                }
                            });
                        }),
                )
            })
            .when("status".contains(&query), |picker| {
                picker.child(div().text_sm().child("Essentials")).child(
                    Button::new("choose-status-column")
                        .label("Status")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = status_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = status_owner.update(cx, |table, cx| {
                                table.open_column_form(w, cx);
                                if let Some(editor) = &table.columns.editor {
                                    editor.update(cx, |editor, cx| {
                                        editor.choose_kind(ColumnKind::Status, w, cx)
                                    });
                                }
                            });
                        }),
                )
            })
            .when("text".contains(&query), |picker| {
                picker.child(div().text_sm().child("Essentials")).child(
                    Button::new("choose-text-column")
                        .label("Text")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = owner.update(cx, |table, cx| table.open_column_form(w, cx));
                        }),
                )
            })
            .when("long text".contains(&query), |picker| {
                picker.child(
                    Button::new("choose-long-text-column")
                        .label("Long text")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = long_text_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = long_text_owner.update(cx, |table, cx| {
                                table.open_column_form(w, cx);
                                if let Some(editor) = &table.columns.editor {
                                    editor.update(cx, |editor, cx| {
                                        editor.choose_kind(ColumnKind::LongText, w, cx)
                                    });
                                }
                            });
                        }),
                )
            })
            .when("numbers".contains(&query), |picker| {
                picker.child(
                    Button::new("choose-number-column")
                        .label("Numbers")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = number_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = number_owner.update(cx, |table, cx| {
                                table.open_column_form(w, cx);
                                if let Some(editor) = &table.columns.editor {
                                    editor.update(cx, |editor, cx| {
                                        editor.choose_kind(ColumnKind::Number, w, cx)
                                    });
                                }
                            });
                        }),
                )
            })
            .when("date".contains(&query), |picker| {
                picker.child(
                    Button::new("choose-date-column")
                        .label("Date")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = date_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = date_owner.update(cx, |table, cx| {
                                table.open_column_form(w, cx);
                                if let Some(editor) = &table.columns.editor {
                                    editor.update(cx, |editor, cx| {
                                        editor.choose_kind(ColumnKind::Date, w, cx)
                                    });
                                }
                            });
                        }),
                )
            })
            .when(
                "checkbox".contains(&query) || "formula".contains(&query),
                |picker| {
                    picker
                        .child(div().text_sm().child("Super useful"))
                        .children(
                            [
                                ("checkbox", ColumnKind::Checkbox),
                                ("formula", ColumnKind::Formula),
                            ]
                            .into_iter()
                            .filter(|(key, _)| key.contains(&query))
                            .map(|(key, kind)| {
                                let popup = useful_popup.clone();
                                let owner = useful_owner.clone();
                                Button::new(SharedString::from(format!("choose-{key}-column")))
                                    .label(kind_name(kind))
                                    .w_full()
                                    .on_click(move |_, w, cx| {
                                        let _ = popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                        let _ = owner.update(cx, |table, cx| {
                                            table.open_column_form(w, cx);
                                            if let Some(editor) = &table.columns.editor {
                                                editor.update(cx, |editor, cx| {
                                                    editor.choose_kind(kind, w, cx)
                                                });
                                            }
                                        });
                                    })
                            }),
                        )
                },
            )
            .when("extract info".contains(&query), |picker| {
                picker.child(div().text_sm().child("AI-powered")).child(
                    Button::new("choose-extract-info-column")
                        .label("Extract info")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = extraction_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = extraction_owner.update(cx, |table, cx| {
                                table.open_column_form(w, cx);
                                if let Some(editor) = &table.columns.editor {
                                    editor.update(cx, |editor, cx| {
                                        editor.choose_kind(ColumnKind::ExtractInfo, w, cx)
                                    });
                                }
                            });
                        }),
                )
            })
            .when(!query.is_empty() && "rating".contains(&query), |picker| {
                picker
                    .child(
                        div()
                            .id("rating-column-section")
                            .role(Role::Heading)
                            .aria_label("More columns")
                            .test_support()
                            .text_sm()
                            .child("More columns"),
                    )
                    .child(
                        Button::new("choose-rating-column")
                            .label("Rating")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = rating_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = rating_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Rating, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(
                !query.is_empty() && "color picker".contains(&query),
                |picker| {
                    picker
                        .when(!"rating".contains(&query), |picker| {
                            picker.child(
                                div()
                                    .id("color-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        })
                        .child(
                            Button::new("choose-color-picker-column")
                                .label("Color picker")
                                .w_full()
                                .on_click(move |_, w, cx| {
                                    let _ =
                                        color_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                    let _ = color_owner.update(cx, |table, cx| {
                                        table.open_column_form(w, cx);
                                        if let Some(editor) = &table.columns.editor {
                                            editor.update(cx, |editor, cx| {
                                                editor.choose_kind(ColumnKind::ColorPicker, w, cx)
                                            });
                                        }
                                    });
                                }),
                        )
                },
            )
            .when(!query.is_empty() && "link".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query) && !"color picker".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("link-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-link-column")
                            .label("Link")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = link_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = link_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Link, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "country".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("country-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-country-column")
                            .label("Country")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = country_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = country_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Country, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "email".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("email-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-email-column")
                            .label("Email")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = email_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = email_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Email, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "phone".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query)
                            && !"email".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("phone-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-phone-column")
                            .label("Phone")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = phone_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = phone_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Phone, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "hour".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query)
                            && !"email".contains(&query)
                            && !"phone".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("hour-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-hour-column")
                            .label("Hour")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = hour_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = hour_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Hour, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "week".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query)
                            && !"email".contains(&query)
                            && !"phone".contains(&query)
                            && !"hour".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("week-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-week-column")
                            .label("Week")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = week_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = week_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Week, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "location".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query)
                            && !"email".contains(&query)
                            && !"phone".contains(&query)
                            && !"hour".contains(&query)
                            && !"week".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("location-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-location-column")
                            .label("Location")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = location_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = location_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Location, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "timeline".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query)
                            && !"email".contains(&query)
                            && !"phone".contains(&query)
                            && !"hour".contains(&query)
                            && !"week".contains(&query)
                            && !"location".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("timeline-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-timeline-column")
                            .label("Timeline")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = timeline_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = timeline_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Timeline, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(
                !query.is_empty() && "world clock".contains(&query),
                |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query)
                                && !"phone".contains(&query)
                                && !"hour".contains(&query)
                                && !"week".contains(&query)
                                && !"location".contains(&query)
                                && !"timeline".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("world-clock-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .text_sm()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(
                            Button::new("choose-world-clock-column")
                                .label("World clock")
                                .w_full()
                                .on_click(move |_, w, cx| {
                                    let _ = world_clock_popup
                                        .update(cx, |popup, cx| popup.dismiss(w, cx));
                                    let _ = world_clock_owner.update(cx, |table, cx| {
                                        table.open_column_form(w, cx);
                                        if let Some(editor) = &table.columns.editor {
                                            editor.update(cx, |editor, cx| {
                                                editor.choose_kind(ColumnKind::WorldClock, w, cx)
                                            });
                                        }
                                    });
                                }),
                        )
                },
            )
            .when(!query.is_empty() && "doc".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query)
                            && !"email".contains(&query)
                            && !"phone".contains(&query)
                            && !"hour".contains(&query)
                            && !"week".contains(&query)
                            && !"location".contains(&query)
                            && !"timeline".contains(&query)
                            && !"world clock".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("doc-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-doc-column")
                            .label("monday Doc")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = doc_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = doc_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Doc, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "vote".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query)
                            && !"email".contains(&query)
                            && !"phone".contains(&query)
                            && !"hour".contains(&query)
                            && !"week".contains(&query)
                            && !"location".contains(&query)
                            && !"timeline".contains(&query)
                            && !"world clock".contains(&query)
                            && !"doc".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("vote-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-vote-column")
                            .label("Vote")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = vote_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = vote_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Vote, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "item id".contains(&query), |picker| {
                picker
                    .when(
                        !"rating".contains(&query)
                            && !"color picker".contains(&query)
                            && !"link".contains(&query)
                            && !"country".contains(&query)
                            && !"email".contains(&query)
                            && !"phone".contains(&query)
                            && !"hour".contains(&query)
                            && !"week".contains(&query)
                            && !"location".contains(&query)
                            && !"timeline".contains(&query)
                            && !"world clock".contains(&query)
                            && !"doc".contains(&query)
                            && !"vote".contains(&query),
                        |picker| {
                            picker.child(
                                div()
                                    .id("item-id-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                        },
                    )
                    .child(
                        Button::new("choose-item-id-column")
                            .label("Item ID")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = item_id_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = item_id_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::ItemId, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(
                !query.is_empty() && "creation log".contains(&query),
                |picker| {
                    picker
                        .child(
                            div()
                                .id("creation-log-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .text_sm()
                                .child("More columns"),
                        )
                        .child(
                            Button::new("choose-creation-log-column")
                                .label("Creation log")
                                .w_full()
                                .on_click(move |_, w, cx| {
                                    let _ = creation_log_popup
                                        .update(cx, |popup, cx| popup.dismiss(w, cx));
                                    let _ = creation_log_owner.update(cx, |table, cx| {
                                        table.open_column_form(w, cx);
                                        if let Some(editor) = &table.columns.editor {
                                            editor.update(cx, |editor, cx| {
                                                editor.choose_kind(ColumnKind::CreationLog, w, cx)
                                            });
                                        }
                                    });
                                }),
                        )
                },
            )
            .when(
                !query.is_empty() && "last updated".contains(&query),
                |picker| {
                    picker
                        .child(
                            div()
                                .id("last-updated-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .text_sm()
                                .child("More columns"),
                        )
                        .child(
                            Button::new("choose-last-updated-column")
                                .label("Last updated")
                                .w_full()
                                .on_click(move |_, w, cx| {
                                    let _ = last_updated_popup
                                        .update(cx, |popup, cx| popup.dismiss(w, cx));
                                    let _ = last_updated_owner.update(cx, |table, cx| {
                                        table.open_column_form(w, cx);
                                        if let Some(editor) = &table.columns.editor {
                                            editor.update(cx, |editor, cx| {
                                                editor.choose_kind(ColumnKind::LastUpdated, w, cx)
                                            });
                                        }
                                    });
                                }),
                        )
                },
            )
            .when(
                !query.is_empty() && "auto number".contains(&query),
                |picker| {
                    picker
                        .child(
                            div()
                                .id("auto-number-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .text_sm()
                                .child("More columns"),
                        )
                        .child(
                            Button::new("choose-auto-number-column")
                                .label("Auto number")
                                .w_full()
                                .on_click(move |_, w, cx| {
                                    let _ = auto_number_popup
                                        .update(cx, |popup, cx| popup.dismiss(w, cx));
                                    let _ = auto_number_owner.update(cx, |table, cx| {
                                        table.open_column_form(w, cx);
                                        if let Some(editor) = &table.columns.editor {
                                            editor.update(cx, |editor, cx| {
                                                editor.choose_kind(ColumnKind::AutoNumber, w, cx)
                                            });
                                        }
                                    });
                                }),
                        )
                },
            )
            .when(
                !query.is_empty() && "progress tracking".contains(&query),
                |picker| {
                    picker
                        .child(
                            div()
                                .id("progress-tracking-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .text_sm()
                                .child("More columns"),
                        )
                        .child(
                            Button::new("choose-progress-tracking-column")
                                .label("Progress tracking")
                                .w_full()
                                .on_click(move |_, w, cx| {
                                    let _ =
                                        progress_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                    let _ = progress_owner.update(cx, |table, cx| {
                                        table.open_column_form(w, cx);
                                        if let Some(editor) = &table.columns.editor {
                                            editor.update(cx, |editor, cx| {
                                                editor.choose_kind(
                                                    ColumnKind::ProgressTracking,
                                                    w,
                                                    cx,
                                                )
                                            });
                                        }
                                    });
                                }),
                        )
                },
            )
            .when(
                !query.is_empty() && "time tracking".contains(&query),
                |picker| {
                    picker.child(div().text_sm().child("More columns")).child(
                        Button::new("choose-time-tracking-column")
                            .label("Time tracking")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = time_tracking_popup
                                    .update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = time_tracking_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::TimeTracking, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
                },
            )
            .when("dependency".contains(&query), |picker| {
                picker.child(div().text_sm().child("Board Power-Up")).child(
                    Button::new("choose-dependency-column")
                        .label("Dependency")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = dependency_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = dependency_owner.update(cx, |table, cx| {
                                table.open_column_form(w, cx);
                                if let Some(editor) = &table.columns.editor {
                                    editor.update(cx, |editor, cx| {
                                        editor.choose_kind(ColumnKind::Dependency, w, cx)
                                    });
                                }
                            });
                        }),
                )
            })
            .when(!query.is_empty() && "mirror".contains(&query), |picker| {
                picker.child(div().text_sm().child("More columns")).child(
                    Button::new("choose-mirror-column")
                        .label("Mirror")
                        .w_full()
                        .on_click(move |_, w, cx| {
                            let _ = mirror_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                            let _ = mirror_owner.update(cx, |table, cx| {
                                table.open_column_form(w, cx);
                                if let Some(editor) = &table.columns.editor {
                                    editor.update(cx, |editor, cx| {
                                        editor.choose_kind(ColumnKind::Mirror, w, cx)
                                    });
                                }
                            });
                        }),
                )
            })
            .when(!query.is_empty() && "button".contains(&query), |picker| {
                picker
                    .child(
                        div()
                            .id("button-column-section")
                            .role(Role::Heading)
                            .aria_label("More columns")
                            .test_support()
                            .text_sm()
                            .child("More columns"),
                    )
                    .child(
                        Button::new("choose-button-column")
                            .label("Button")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = button_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = button_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Button, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "people".contains(&query), |picker| {
                picker
                    .child(
                        div()
                            .id("people-column-section")
                            .role(Role::Heading)
                            .aria_label("More columns")
                            .test_support()
                            .text_sm()
                            .child("More columns"),
                    )
                    .child(
                        Button::new("choose-people-column")
                            .label("People")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = people_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = people_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::People, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "dropdown".contains(&query), |picker| {
                picker
                    .child(
                        div()
                            .id("dropdown-column-section")
                            .role(Role::Heading)
                            .aria_label("More columns")
                            .test_support()
                            .text_sm()
                            .child("More columns"),
                    )
                    .child(
                        Button::new("choose-dropdown-column")
                            .label("Dropdown")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = dropdown_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = dropdown_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Dropdown, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(!query.is_empty() && "tags".contains(&query), |picker| {
                picker
                    .child(
                        div()
                            .id("tags-column-section")
                            .role(Role::Heading)
                            .aria_label("More columns")
                            .test_support()
                            .text_sm()
                            .child("More columns"),
                    )
                    .child(
                        Button::new("choose-tags-column")
                            .label("Tags")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = tags_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = tags_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Tags, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when("files".contains(&query), |picker| {
                picker
                    .child(
                        div()
                            .id("files-column-section")
                            .role(Role::Heading)
                            .aria_label("Super useful")
                            .test_support()
                            .text_sm()
                            .child("Super useful"),
                    )
                    .child(
                        Button::new("choose-files-column")
                            .label("Files")
                            .w_full()
                            .on_click(move |_, w, cx| {
                                let _ = files_popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                let _ = files_owner.update(cx, |table, cx| {
                                    table.open_column_form(w, cx);
                                    if let Some(editor) = &table.columns.editor {
                                        editor.update(cx, |editor, cx| {
                                            editor.choose_kind(ColumnKind::Files, w, cx)
                                        });
                                    }
                                });
                            }),
                    )
            })
            .when(
                !"files".contains(&query)
                    && !"text".contains(&query)
                    && !"numbers".contains(&query)
                    && !"date".contains(&query)
                    && !"checkbox".contains(&query)
                    && !"formula".contains(&query)
                    && !"extract info".contains(&query)
                    && !"mirror".contains(&query)
                    && !"time tracking".contains(&query)
                    && !"dependency".contains(&query)
                    && !"rating".contains(&query)
                    && !"color picker".contains(&query)
                    && !"long text".contains(&query)
                    && !"link".contains(&query)
                    && !"country".contains(&query)
                    && !"email".contains(&query)
                    && !"phone".contains(&query)
                    && !"hour".contains(&query)
                    && !"week".contains(&query)
                    && !"location".contains(&query)
                    && !"timeline".contains(&query)
                    && !"world clock".contains(&query)
                    && !"doc".contains(&query)
                    && !"vote".contains(&query)
                    && !"item id".contains(&query)
                    && !"creation log".contains(&query)
                    && !"last updated".contains(&query)
                    && !"progress tracking".contains(&query)
                    && !"auto number".contains(&query)
                    && !"button".contains(&query)
                    && !"people".contains(&query)
                    && !"dropdown".contains(&query)
                    && !"tags".contains(&query)
                    && !"connect boards".contains(&query),
                |picker| picker.child("No matching column types"),
            )
            .into_any_element()
    }

    /// The phone board picker uses the same two-column icon sections as the
    /// creation dialog, opening the new column's form at the chosen kind.
    fn touch_column_picker_content(
        &self,
        owner: WeakEntity<Table>,
        popup: WeakEntity<PopoverState>,
        max_height: gpui_kit::Pixels,
        query: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sections = touch_type_sections(query);
        let has_results = sections.iter().any(|(_, entries)| !entries.is_empty());
        let mut picker = div()
            .id("column-type-picker")
            .role(Role::Dialog)
            .aria_label("Add a column")
            .flex()
            .flex_col()
            .gap_3()
            .w(rems(22.5))
            .p_3()
            .max_h(max_height)
            .overflow_y_scroll()
            .track_scroll(&self.columns.picker_scroll)
            .child(
                Input::new(&self.columns.search)
                    .id("column-search")
                    .aria_label("Search columns"),
            );
        for (title, entries) in sections {
            if entries.is_empty() {
                continue;
            }
            picker = picker.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id(format!(
                                "column-type-heading-{}",
                                title.to_lowercase().replace(' ', "-")
                            ))
                            .test_support()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .aria_label(title)
                            .child(title),
                    )
                    .child(
                        div()
                            .id(format!(
                                "column-type-section-{}",
                                title.to_lowercase().replace(' ', "-")
                            ))
                            .test_support()
                            .grid()
                            .grid_cols(2)
                            .gap_2()
                            .children(entries.into_iter().map(|(label, choice, icon)| {
                                let button =
                                    Button::new(SharedString::from(type_picker_id(choice)))
                                        .label(label)
                                        .icon(icon)
                                        .justify_start()
                                        .w_full()
                                        .min_h(rems(3.));
                                let owner = owner.clone();
                                let popup = popup.clone();
                                button.on_click(move |_, w, cx| {
                                    let _ = popup.update(cx, |popup, cx| popup.dismiss(w, cx));
                                    let _ = owner.update(cx, |table, cx| {
                                        table.open_column_form(w, cx);
                                        if let Some(editor) = &table.columns.editor {
                                            editor.update(cx, |editor, cx| match choice {
                                                TypeChoice::Kind(kind) => {
                                                    editor.choose_kind(kind, w, cx)
                                                }
                                                TypeChoice::Priority => {
                                                    editor.choose_priority(w, cx)
                                                }
                                            });
                                        }
                                    });
                                })
                            })),
                    ),
            );
        }
        if !has_results {
            picker = picker.child("No matching column types");
        }
        picker.into_any_element()
    }
    pub(super) fn open_column_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_column_dialog(false, w, cx);
    }
    pub(super) fn open_column_settings(
        &mut self,
        column: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.columns.menu = None;
        self.open_column_dialog(false, w, cx);
        let Some(editor) = &self.columns.editor else {
            return;
        };
        let snapshot = self.columns.accepted.clone();
        if let Some(snapshot) = snapshot {
            editor.update(cx, |editor, cx| {
                editor.prepare_settings(column, &snapshot, w, cx)
            });
        }
    }
    pub(super) fn open_column_picker_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_column_dialog(true, w, cx);
    }
    fn open_column_dialog(&mut self, choosing: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.columns.accepted.clone() else {
            return;
        };
        if !snapshot.can_manage || self.pending || self.text_pending(cx) {
            return;
        }
        self.columns.picker = None;
        let owner = cx.weak_entity();
        let editor = cx.new(|editor_cx| {
            let mut editor = ColumnEditor::new(
                owner,
                self.binding.clone(),
                self.board,
                snapshot,
                self.presentation,
                w,
                editor_cx,
            );
            editor.choosing = choosing;
            editor
        });
        self.columns.editor = Some(editor.clone());
        self.configure_text_cells(cx);
        let owner = cx.weak_entity();
        let cancel = editor.downgrade();
        let initial = std::cell::Cell::new(true);
        w.open_dialog(cx, move |dialog, w, cx| {
            if initial.replace(false) {
                let input = if editor.read(cx).choosing {
                    editor.read(cx).search.clone()
                } else {
                    editor.read(cx).name.clone()
                };
                input.update(cx, |input, cx| input.focus(w, cx));
            }
            let busy = editor.read(cx).interaction_busy(cx);
            let compact = editor.read(cx).presentation.is_touch()
                || w.viewport_size().width <= gpui_kit::px(700.);
            let owner = owner.clone();
            let cancel = cancel.clone();
            dialog
                .title(
                    div()
                        .id("column-form-heading")
                        .test_support()
                        .flex()
                        .items_center()
                        .min_h(rems(if compact { 3.75 } else { 4.5 }))
                        .px(if compact { rems(0.875) } else { rems(1.5) })
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(if editor.read(cx).editing {
                            "Column settings"
                        } else {
                            "Add a column"
                        }),
                )
                .width(w.rem_size() * 35.)
                .centered()
                .p_0()
                .gap_0()
                .close_button(!busy)
                .overlay_closable(false)
                .keyboard(false)
                .child(editor.clone())
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |table, cx| {
                        table.columns.editor = None;
                        table.configure_text_cells(cx);
                        cx.notify();
                    });
                })
                .on_cancel(move |_, w, cx| {
                    let _ = cancel.update(cx, |editor, cx| editor.cancel(w, cx));
                    false
                })
        });
        cx.notify();
    }
    pub(super) fn close_column_form(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self
            .columns
            .editor
            .as_ref()
            .is_some_and(|editor| editor.read(cx).interaction_busy(cx))
        {
            return true;
        }
        self.finish_column_form(w, cx)
    }
    fn finish_column_form(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.columns.editor.take().is_some() {
            w.close_dialog(cx);
            self.configure_text_cells(cx);
            cx.notify();
            return true;
        }
        false
    }
}

pub(super) struct ColumnMenu {
    owner: WeakEntity<Table>,
    id: Uuid,
}
impl Render for ColumnMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sort_state = self
            .owner
            .read_with(cx, |table, cx| {
                let settings = table.table_settings(cx)?;
                let column = table
                    .columns
                    .accepted
                    .as_ref()?
                    .columns
                    .iter()
                    .find(|column| column.id == self.id)?;
                Table::table_sortable_column(column.kind).then(|| {
                    (
                        settings.sorts.len(),
                        settings
                            .sorts
                            .iter()
                            .any(|sort| sort.column_id == self.id.to_string()),
                    )
                })
            })
            .ok()
            .flatten();
        let (can_left, can_right) = self
            .owner
            .read_with(cx, |table, _| {
                let columns = table.ordered_columns();
                let index = columns.iter().position(|column| column.id == self.id);
                (
                    index.is_some_and(|index| index > 0),
                    index.is_some_and(|index| index + 1 < columns.len()),
                )
            })
            .unwrap_or((false, false));
        let hidden = self
            .owner
            .read_with(cx, |table, cx| {
                let mut hidden = table
                    .columns
                    .accepted
                    .as_ref()
                    .map(|read| read.hidden_columns.clone())
                    .unwrap_or_default();
                if let Some(settings) = table.table_settings(cx)
                    && let Some(schema) = &table.columns.accepted
                {
                    hidden.extend(
                        schema
                            .columns
                            .iter()
                            .filter(|column| {
                                settings.hidden_column_ids.contains(&column.id.to_string())
                            })
                            .cloned(),
                    );
                }
                hidden
            })
            .unwrap_or_default();
        let is_dropdown = self
            .owner
            .read_with(cx, |table, _| {
                table.columns.accepted.as_ref().is_some_and(|read| {
                    read.columns
                        .iter()
                        .any(|column| column.id == self.id && column.kind == ColumnKind::Dropdown)
                })
            })
            .unwrap_or(false);
        let mut body = div()
            .id("column-menu-dialog")
            .role(Role::Dialog)
            .aria_label("Column menu")
            .test_support()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .w(rems(14.))
            .child(
                Button::new("column-menu-settings")
                    .label("Column settings")
                    .w_full()
                    .on_click(cx.listener(|menu, _, w, cx| {
                        let id = menu.id;
                        w.close_dialog(cx);
                        let _ = menu
                            .owner
                            .update(cx, |table, cx| table.open_column_settings(id, w, cx));
                    })),
            )
            .child(
                Button::new("column-menu-rename")
                    .label("Rename column")
                    .w_full()
                    .on_click(cx.listener(|menu, _, w, cx| {
                        let id = menu.id;
                        w.close_dialog(cx);
                        let _ = menu
                            .owner
                            .update(cx, |table, cx| table.open_column_settings(id, w, cx));
                    })),
            )
            .when(is_dropdown, |body| {
                body.child(
                    Button::new("column-menu-options")
                        .label("Edit options")
                        .w_full()
                        .on_click(cx.listener(|menu, _, w, cx| {
                            let id = menu.id;
                            w.close_dialog(cx);
                            let _ = menu
                                .owner
                                .update(cx, |table, cx| table.open_dropdown_options(id, w, cx));
                        })),
                )
            })
            .when_some(sort_state, |body, (count, sorted)| {
                let owner = self.owner.clone();
                let id = self.id.to_string();
                body.child(
                    Button::new("column-menu-sort")
                        .label("Sort")
                        .w_full()
                        .dropdown_menu(move |menu, _, _| {
                            let primary = owner.clone();
                            let subsort = owner.clone();
                            let clear = owner.clone();
                            let save = owner.clone();
                            let primary_id = id.clone();
                            let subsort_id = id.clone();
                            let clear_id = id.clone();
                            menu.item(PopupMenuItem::new("Sort column").on_click(
                                move |_, w, cx| {
                                    let _ = primary.update(cx, |table, cx| {
                                        table.sort_table_column(&primary_id, false, w, cx)
                                    });
                                },
                            ))
                            .item(
                                PopupMenuItem::new("Add subsort")
                                    .disabled(count == 0 || sorted || count >= 10)
                                    .on_click(move |_, w, cx| {
                                        let _ = subsort.update(cx, |table, cx| {
                                            table.sort_table_column(&subsort_id, true, w, cx)
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Clear column sort")
                                    .disabled(!sorted)
                                    .on_click(move |_, w, cx| {
                                        let _ = clear.update(cx, |table, cx| {
                                            table.clear_table_column_sort(&clear_id, w, cx)
                                        });
                                    }),
                            )
                            .when(sorted, |menu| {
                                menu.item(PopupMenuItem::new("Save sort to this view").on_click(
                                    move |_, w, cx| {
                                        let _ = save.update(cx, |table, cx| {
                                            if let Some(settings) = table.table_settings(cx) {
                                                table.change_table_settings(
                                                    settings,
                                                    super::map::Section::Sort,
                                                    true,
                                                    w,
                                                    cx,
                                                );
                                            }
                                        });
                                    },
                                ))
                            })
                        }),
                )
            })
            .child(
                Button::new("column-menu-left")
                    .label("Move column left")
                    .w_full()
                    .disabled(!can_left)
                    .on_click(cx.listener(|menu, _, w, cx| {
                        let id = menu.id;
                        w.close_dialog(cx);
                        let _ = menu
                            .owner
                            .update(cx, |table, cx| table.move_column(id, -1, w, cx));
                    })),
            )
            .child(
                Button::new("column-menu-right")
                    .label("Move column right")
                    .w_full()
                    .disabled(!can_right)
                    .on_click(cx.listener(|menu, _, w, cx| {
                        let id = menu.id;
                        w.close_dialog(cx);
                        let _ = menu
                            .owner
                            .update(cx, |table, cx| table.move_column(id, 1, w, cx));
                    })),
            )
            .child(
                Button::new("column-menu-hide")
                    .label("Hide column")
                    .w_full()
                    .on_click(cx.listener(|menu, _, w, cx| {
                        let id = menu.id;
                        w.close_dialog(cx);
                        let _ = menu
                            .owner
                            .update(cx, |table, cx| table.hide_column(id, w, cx));
                    })),
            )
            .child(
                Button::new("column-menu-delete")
                    .label("Delete column")
                    .w_full()
                    .text_color(cx.theme().danger)
                    .on_click(cx.listener(|menu, _, w, cx| {
                        let id = menu.id;
                        w.close_dialog(cx);
                        let _ = menu
                            .owner
                            .update(cx, |table, cx| table.open_column_removal(id, w, cx));
                    })),
            );
        if !hidden.is_empty() {
            body = body.child(div().text_sm().child("Hidden columns:"));
            for column in hidden {
                let id = column.id;
                let label = format!("Show {}", column.title);
                body = body.child(
                    Button::new(key(format!("column-menu-show-{id}")))
                        .label(label)
                        .w_full()
                        .on_click(cx.listener(move |menu, _, w, cx| {
                            w.close_dialog(cx);
                            let _ = menu
                                .owner
                                .update(cx, |table, cx| table.restore_column(id, w, cx));
                        })),
                );
            }
        }
        body.into_any_element()
    }
}

pub(super) struct DropdownOptionsEditor {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    column: Uuid,
    board_revision: i64,
    column_revision: i64,
    options: Vec<LabelDraft>,
    busy: bool,
    error: Option<String>,
    request: Option<Task<()>>,
}

impl DropdownOptionsEditor {
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn new(
        owner: WeakEntity<Table>,
        binding: session::Session,
        board: Uuid,
        column: Uuid,
        board_revision: i64,
        column_revision: i64,
        labels: Vec<DropdownOption>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let options = labels
            .into_iter()
            .map(|label| LabelDraft {
                id: label.id,
                name: cx.new(|cx| InputState::new(w, cx).default_value(label.name)),
                color: cx.new(|cx| {
                    ColorPickerState::new(w, cx).default_value(
                        Hsla::parse_hex(&label.color)
                            .unwrap_or_else(|_| Hsla::parse_hex("#c4c4c4").unwrap()),
                    )
                }),
                state: i16::from(label.archived),
                is_done: false,
            })
            .collect();
        Self {
            owner,
            binding,
            board,
            column,
            board_revision,
            column_revision,
            options,
            busy: false,
            error: None,
            request: None,
        }
    }

    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let labels = self
            .options
            .iter()
            .enumerate()
            .map(|(position, option)| {
                let color = option
                    .color
                    .read(cx)
                    .value()
                    .map(|color| Hsla { a: 1., ..color }.to_hex())
                    .unwrap_or_else(|| "#c4c4c4".into());
                DropdownOption::new(
                    option.id.clone(),
                    option.name.read(cx).value().to_string(),
                    color,
                    position as i64,
                    option.state != 0,
                )
            })
            .collect::<Vec<_>>();
        let input = SaveDropdownOptions {
            board_revision: self.board_revision,
            column_revision: self.column_revision,
            labels,
        };
        self.busy = true;
        self.error = None;
        let (binding, board, column, owner, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.owner.clone(),
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |editor, cx| {
            let result =
                session::save_dropdown_options(&binding, board, column, &input, &executor).await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                editor.busy = false;
                match result {
                    Ok(read) => {
                        let _ = owner.update(cx, |table, cx| {
                            table.accept_columns(read, w, cx);
                            w.close_dialog(cx);
                        });
                    }
                    Err(error) => {
                        editor.error = Some(
                            match error {
                                EditError::Conflict => {
                                    "The column changed. Close and reopen the options."
                                }
                                EditError::InvalidDraft => {
                                    "Use unique option names and #rrggbb colors."
                                }
                                _ => "The options could not be saved. Try again.",
                            }
                            .into(),
                        );
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }
}

impl Render for DropdownOptionsEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("dropdown-options-dialog")
            .role(Role::Dialog)
            .aria_label("Dropdown options")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .w(rems(22.))
            .max_h(gpui_kit::px(420.))
            .overflow_y_scroll();
        body = body.child(div().text_base().child("Labels"));
        for (index, option) in self.options.iter().enumerate() {
            let archived = option.state != 0;
            let name_label = option.name.read(cx).value().to_string();
            body = body.child(
                div()
                    .id(format!("dropdown-option-row-{index}"))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(rems(7. / 16.))
                    .my(rems(0.5))
                    .child(
                        div().w(rems(34. / 16.)).h(rems(2.)).flex_none().child(
                            ColorPicker::new(&option.color)
                                .accessibility_label(format!("Label {} colour", index + 1)),
                        ),
                    )
                    .child(
                        div().flex_1().min_w(rems(70. / 16.)).child(
                            Input::new(&option.name)
                                .small()
                                .id(key(format!("dropdown-option-name-{index}")))
                                .aria_label(format!("Label {} name", index + 1)),
                        ),
                    )
                    .child(
                        Button::new(key(format!("dropdown-option-up-{index}")))
                            .label("↑")
                            .accessibility_label(if name_label.is_empty() {
                                format!("Move label {} up", index + 1)
                            } else {
                                format!("Move label {name_label} up")
                            })
                            .disabled(self.busy || index == 0)
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                if index > 0 && index < editor.options.len() {
                                    editor.options.swap(index - 1, index);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(key(format!("dropdown-option-archive-{index}")))
                            .label(if archived { "Restore" } else { "Archive" })
                            .accessibility_label(format!(
                                "{} {}",
                                if archived { "Restore" } else { "Archive" },
                                if name_label.is_empty() {
                                    format!("label {}", index + 1)
                                } else {
                                    name_label
                                }
                            ))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                if let Some(option) = editor.options.get_mut(index) {
                                    option.state = if option.state == 0 { 1 } else { 0 };
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        body = body
            .child(
                Button::new("dropdown-option-add")
                    .label("Add label")
                    .icon(IconName::Plus)
                    .disabled(self.busy || self.options.len() >= 250)
                    .on_click(cx.listener(|editor, _, w, cx| {
                        let index = editor.options.len();
                        let color = STRUCTURE_COLORS[index % STRUCTURE_COLORS.len()];
                        editor.options.push(LabelDraft {
                            id: format!("l-{}", Uuid::new_v4()),
                            name: cx.new(|cx| InputState::new(w, cx).default_value("New label")),
                            color: cx.new(|cx| {
                                ColorPickerState::new(w, cx).default_value(
                                    Hsla::parse_hex(color)
                                        .unwrap_or_else(|_| Hsla::parse_hex("#c4c4c4").unwrap()),
                                )
                            }),
                            state: 0,
                            is_done: false,
                        });
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Archived labels remain visible in existing cells and can be restored."),
            );
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        body.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap_2()
                .child(
                    Button::new("dropdown-options-save")
                        .label("Save options")
                        .disabled(self.busy)
                        .on_click(cx.listener(|editor, _, w, cx| editor.save(w, cx))),
                )
                .child(
                    Button::new("dropdown-options-cancel")
                        .label("Cancel")
                        .on_click(cx.listener(|_, _, w, cx| w.close_dialog(cx))),
                ),
        )
    }
}

pub(super) struct ColumnRemoval {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    snapshot: ColumnTable,
    column: Uuid,
    title: String,
    busy: bool,
    error: Option<String>,
    request: Option<Task<()>>,
}
impl ColumnRemoval {
    fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.busy {
            w.close_dialog(cx);
        }
    }
    fn confirm(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let input = SetColumnState {
            board_revision: self.snapshot.board_revision,
            state: ColumnState::Deleted,
        };
        let (binding, board, column, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |removal, cx| {
            let result =
                session::set_column_state(&binding, board, column, &input, &executor).await;
            let _ = removal.update_in(cx, |removal, w, cx| {
                removal.busy = false;
                match result {
                    Ok(read) => {
                        let owner = removal.owner.clone();
                        let title = removal.title.clone();
                        let _ = owner.update(cx, |table, cx| {
                            table.accept_columns(read, w, cx);
                            table.columns.undo = Some((column, title));
                            table.reconcile = true;
                            table.reload(w, cx);
                        });
                        w.close_dialog(cx);
                    }
                    Err(error) => {
                        removal.error = Some(match error {
                            EditError::Conflict => {
                                "The board changed. Reload the latest board before deleting.".into()
                            }
                            EditError::Missing => "This column is no longer available.".to_string(),
                            _ => {
                                "Could not delete the column. Your board is unchanged.".to_string()
                            }
                        });
                        if matches!(
                            error,
                            EditError::PermissionDenied | EditError::SessionRejected
                        ) {
                            let owner = removal.owner.clone();
                            let _ = owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
impl Render for ColumnRemoval {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let message = format!(
            "{} will be hidden. Existing values are retained. Restore it from Archived & deleted content.",
            self.title
        );
        div()
            .id("column-removal")
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .min_w_0()
            .child(
                div()
                    .id("column-removal-message")
                    .aria_label(message.clone())
                    .test_support()
                    .text_sm()
                    .child(message),
            )
            .when_some(self.error.clone(), |body, error| {
                body.child(
                    div()
                        .id("column-removal-error")
                        .role(Role::Alert)
                        .text_color(cx.theme().danger)
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("column-delete-cancel")
                            .label("Cancel")
                            .disabled(self.busy)
                            .on_click(cx.listener(|removal, _, w, cx| removal.cancel(w, cx))),
                    )
                    .child(
                        Button::new("column-delete-confirm")
                            .label(if self.busy {
                                "Deleting…"
                            } else {
                                "Delete column"
                            })
                            .primary()
                            .disabled(self.busy)
                            .on_click(cx.listener(|removal, _, w, cx| removal.confirm(w, cx))),
                    ),
            )
    }
}

const AUTO_NUMBER_SCOPE: [&str; 2] = ["Within each group", "Across the board"];
const AUTO_NUMBER_ORDER: [&str; 2] = ["Ascending", "Descending"];

/// One editable label row shared by the Add a column and Dropdown editors.
struct LabelDraft {
    id: String,
    name: Entity<InputState>,
    color: Entity<ColorPickerState>,
    /// 0 active, 1 archived.
    state: i16,
    is_done: bool,
}

/// Color palette for new columns and dropdown labels.
const STRUCTURE_COLORS: [&str; 12] = [
    "#579bfc", "#00c875", "#fdab3d", "#e2445c", "#a25ddc", "#ffcb00", "#0086c0", "#ff158a",
    "#9aadbd", "#784bd1", "#037f4c", "#c4c4c4",
];

fn label_defaults(
    kind: ColumnKind,
    account: Option<&[StatusDefaultLabel]>,
    w: &mut Window,
    cx: &mut Context<ColumnEditor>,
) -> Vec<LabelDraft> {
    let entries: Vec<(String, String, String, bool)> = match kind {
        ColumnKind::Status => account
            .filter(|labels| !labels.is_empty())
            .map(|labels| {
                labels
                    .iter()
                    .map(|label| {
                        (
                            label.id.clone(),
                            label.name.clone(),
                            label.color.clone(),
                            label.id == "done",
                        )
                    })
                    .collect()
            })
            .unwrap_or_else(|| {
                vec![
                    (
                        "working".into(),
                        "Working on it".into(),
                        "#579bfc".into(),
                        false,
                    ),
                    ("done".into(), "Done".into(), "#00c875".into(), true),
                    ("stuck".into(), "Stuck".into(), "#fdab3d".into(), false),
                ]
            }),
        ColumnKind::Dropdown => vec![
            (String::new(), "Option 1".into(), String::new(), false),
            (String::new(), "Option 2".into(), String::new(), false),
        ],
        _ => return Vec::new(),
    };
    entries
        .into_iter()
        .enumerate()
        .map(|(index, (id, name, color, is_done))| {
            let color = if color.is_empty() {
                STRUCTURE_COLORS[index % STRUCTURE_COLORS.len()].to_owned()
            } else {
                color
            };
            LabelDraft {
                id: if id.is_empty() {
                    format!("l-{}", Uuid::new_v4())
                } else {
                    id
                },
                name: cx.new(|cx| InputState::new(w, cx).default_value(name)),
                color: cx.new(|cx| {
                    ColorPickerState::new(w, cx).default_value(
                        Hsla::parse_hex(&color)
                            .unwrap_or_else(|_| Hsla::parse_hex("#579bfc").unwrap()),
                    )
                }),
                state: 0,
                is_done,
            }
        })
        .collect()
}

/// The product's Priority preset seeds a Status column with these labels.
const PRIORITY_LABELS: [(&str, &str, &str); 5] = [
    ("urgent", "Urgent", "#333333"),
    ("high", "High", "#df2f4a"),
    ("medium", "Medium", "#784bd1"),
    ("low", "Low", "#579bfc"),
    ("very-low", "Very Low", "#a9bee8"),
];

fn priority_label_defaults(w: &mut Window, cx: &mut Context<ColumnEditor>) -> Vec<LabelDraft> {
    PRIORITY_LABELS
        .iter()
        .map(|(id, name, color)| LabelDraft {
            id: (*id).to_owned(),
            name: cx.new(|cx| InputState::new(w, cx).default_value(*name)),
            color: cx.new(|cx| {
                ColorPickerState::new(w, cx).default_value(
                    Hsla::parse_hex(color).unwrap_or_else(|_| Hsla::parse_hex("#579bfc").unwrap()),
                )
            }),
            state: 0,
            is_done: false,
        })
        .collect()
}

pub(super) struct ColumnEditor {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    snapshot: ColumnTable,
    id: Uuid,
    column_revision: i64,
    kind: ColumnKind,
    original_kind: Option<ColumnKind>,
    preserve_text_on_connect: bool,
    focus: FocusHandle,
    name: Entity<InputState>,
    width: Entity<InputState>,
    auto_number_scope: Entity<SelectState<Vec<&'static str>>>,
    auto_number_order: Entity<SelectState<Vec<&'static str>>>,
    auto_number_prefix: Entity<InputState>,
    formula: formula::Draft,
    extraction: Option<extraction::SettingsDraft>,
    mirror: Option<mirror::settings::Draft>,
    status_completion_edits: HashMap<String, bool>,
    /// Form-owned label rows for a new Status or Dropdown column.
    label_drafts: Vec<LabelDraft>,
    labels: Option<super::labels::Workflow>,
    labels_generation: Uuid,
    pub(super) progress: Option<ProgressDraft>,
    button_text: Entity<InputState>,
    button_color: Entity<ColorPickerState>,
    button_color_value: String,
    search: Entity<InputState>,
    choosing: bool,
    pub(super) connections: Entity<ConnectionSettings>,
    editing: bool,
    presentation: UiPresentation,
    busy: bool,
    pub(super) automation_busy: bool,
    uncertain: bool,
    error: Option<String>,
    latest: Option<ColumnTable>,
    request: Option<Task<()>>,
    _inputs: Vec<Subscription>,
}
impl ColumnEditor {
    pub(super) fn interaction_busy(&self, cx: &App) -> bool {
        self.busy
            || self.automation_busy
            || self
                .labels
                .as_ref()
                .is_some_and(|labels| labels.blocked(cx))
    }

    fn new(
        owner: WeakEntity<Table>,
        binding: session::Session,
        board: Uuid,
        snapshot: ColumnTable,
        presentation: UiPresentation,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(w, cx).default_value("Text"));
        let width = cx.new(|cx| InputState::new(w, cx).default_value("160"));
        let auto_number_scope = cx
            .new(|cx| SelectState::new(AUTO_NUMBER_SCOPE.to_vec(), Some(IndexPath::new(0)), w, cx));
        let auto_number_order = cx
            .new(|cx| SelectState::new(AUTO_NUMBER_ORDER.to_vec(), Some(IndexPath::new(0)), w, cx));
        let auto_number_prefix = cx.new(|cx| {
            InputState::new(w, cx).validate(|prefix, _| prefix.encode_utf16().count() <= 160)
        });
        let formula = formula::Draft::new(&snapshot, w, cx);
        let button_text = cx.new(|cx| InputState::new(w, cx).default_value("Click me"));
        let button_color_value = ButtonColumnSettings::default().color;
        let button_color = cx.new(|cx| {
            ColorPickerState::new(w, cx).default_value(
                Hsla::parse_hex(&button_color_value)
                    .unwrap_or_else(|_| Hsla::parse_hex("#0073ea").unwrap()),
            )
        });
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search columns"));
        let connections = cx.new(|cx| {
            ConnectionSettings::new(binding.clone(), board, presentation.is_touch(), w, cx)
        });
        let mut inputs: Vec<Subscription> =
            [&name, &width, &auto_number_prefix, &button_text, &search]
                .into_iter()
                .map(|input| {
                    cx.subscribe_in(input, w, |editor, _, event, w, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) && !editor.choosing {
                            editor.save(w, cx);
                            cx.stop_propagation();
                        } else {
                            cx.notify();
                        }
                    })
                })
                .collect();
        inputs.push(
            cx.subscribe_in(&button_color, w, |editor, _, event, w, cx| {
                if let ColorPickerEvent::Change(Some(color)) = event {
                    let color = Hsla {
                        h: color.h,
                        s: color.s,
                        l: color.l,
                        a: 1.,
                    };
                    editor.button_color_value = color.to_hex();
                    editor
                        .button_color
                        .update(cx, |picker, cx| picker.set_value(color, w, cx));
                    cx.notify();
                }
            }),
        );
        Self {
            owner,
            binding,
            board,
            snapshot,
            id: Uuid::new_v4(),
            column_revision: 0,
            kind: ColumnKind::Text,
            original_kind: None,
            preserve_text_on_connect: false,
            focus: cx.focus_handle(),
            name,
            width,
            auto_number_scope,
            auto_number_order,
            auto_number_prefix,
            formula,
            extraction: None,
            mirror: None,
            status_completion_edits: HashMap::new(),
            label_drafts: Vec::new(),
            labels: None,
            labels_generation: Uuid::new_v4(),
            progress: None,
            button_text,
            button_color,
            button_color_value,
            search,
            choosing: false,
            connections,
            editing: false,
            presentation,
            busy: false,
            automation_busy: false,
            uncertain: false,
            error: None,
            latest: None,
            request: None,
            _inputs: inputs,
        }
    }
    fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.interaction_busy(cx) {
            let _ = self
                .owner
                .update(cx, |table, cx| table.finish_column_form(w, cx));
        }
    }
    fn open_button_automation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_busy(cx) || self.kind != ColumnKind::Button || !self.editing {
            return;
        }
        self.automation_busy = true;
        cx.notify();
        let column = self.id;
        let _ = self.owner.update(cx, |table, cx| {
            table.open_automation_for_button(column, w, cx);
        });
    }
    pub(super) fn finish_button_automation_lookup(&mut self, cx: &mut Context<Self>) {
        self.automation_busy = false;
        cx.notify();
    }
    pub(super) fn fail_button_automation_lookup(
        &mut self,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.automation_busy = false;
        self.error = Some(message);
        cx.notify();
    }
    /// Fill existing settings, retaining the opening kind for conversion validation.
    fn prepare_settings(
        &mut self,
        column: Uuid,
        snapshot: &ColumnTable,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(accepted) = snapshot.columns.iter().find(|entry| entry.id == column) else {
            let _ = self
                .owner
                .update(cx, |table, cx| table.finish_column_form(w, cx));
            return;
        };
        self.editing = true;
        self.id = accepted.id;
        self.column_revision = accepted.revision;
        self.kind = accepted.kind;
        self.original_kind = Some(accepted.kind);
        self.preserve_text_on_connect = false;
        self.status_completion_edits.clear();
        if accepted.kind == ColumnKind::ConnectBoards {
            self.connections
                .update(cx, |settings, cx| settings.prepare(Some(accepted), w, cx));
        }
        let name = accepted.title.clone();
        let width = accepted.width.to_string();
        let button = accepted.button.clone().unwrap_or_default();
        self.snapshot = snapshot.clone();
        self.labels = None;
        self.name
            .update(cx, |input, cx| input.set_value(name, w, cx));
        self.width
            .update(cx, |input, cx| input.set_value(width, w, cx));
        if accepted.kind == ColumnKind::Status {
            self.labels_generation = Uuid::new_v4();
            self.labels = Some(super::labels::Workflow::new());
            self.open_labels(accepted.id, w, cx);
        }
        if accepted.kind == ColumnKind::ProgressTracking {
            self.progress
                .get_or_insert_with(ProgressDraft::default)
                .prepare(accepted.progress_tracking.as_ref(), snapshot, w, cx);
        }
        if accepted.kind == ColumnKind::Formula {
            self.formula
                .prepare(accepted.formula.as_ref(), snapshot, accepted.id, w, cx);
        }
        if accepted.kind == ColumnKind::Mirror {
            self.mirror = Some(mirror::settings::Draft::new(
                accepted.mirror.clone(),
                snapshot,
                w,
                cx,
            ));
            if let Some(draft) = &mut self.mirror {
                draft.load(self.binding.clone(), self.board, w, cx);
            }
        }
        if accepted.kind == ColumnKind::ExtractInfo {
            self.extraction = Some(extraction::SettingsDraft::new(
                accepted.extraction.as_ref(),
                snapshot,
                column,
                self.binding.clone(),
                w,
                cx,
            ));
        }
        if accepted.kind == ColumnKind::AutoNumber {
            let auto_number = accepted.auto_number.clone().unwrap_or_default();
            self.auto_number_scope.update(cx, |select, cx| {
                select.set_selected_index(
                    Some(IndexPath::new(auto_number.across_board.into())),
                    w,
                    cx,
                );
            });
            self.auto_number_order.update(cx, |select, cx| {
                select.set_selected_index(
                    Some(IndexPath::new(auto_number.descending.into())),
                    w,
                    cx,
                );
            });
            self.auto_number_prefix
                .update(cx, |input, cx| input.set_value(auto_number.prefix, w, cx));
        }
        self.button_text
            .update(cx, |input, cx| input.set_value(button.text, w, cx));
        self.button_color_value = button.color.clone();
        if let Ok(color) = Hsla::parse_hex(&button.color) {
            self.button_color
                .update(cx, |picker, cx| picker.set_value(color, w, cx));
        }
        self.name.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }
    fn choose_kind(&mut self, kind: ColumnKind, w: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_busy(cx)
            || (self.editing
                && !(self.original_kind == Some(ColumnKind::Text)
                    && kind == ColumnKind::ConnectBoards))
        {
            return;
        }
        // Existing custom names survive conversion; canonical type names follow the chosen kind.
        if !self.editing
            || SETTINGS_COLUMN_TYPES
                .iter()
                .any(|(name, _)| self.name.read(cx).value() == *name)
        {
            self.name
                .update(cx, |input, cx| input.set_value(kind_name(kind), w, cx));
        }
        let changed = self.kind != kind;
        self.kind = kind;
        if !self.editing && changed {
            self.label_drafts = label_defaults(kind, None, w, cx);
            if kind == ColumnKind::Status {
                // The application seeds a new Status column from the account's
                // default labels. Keep the built-in labels while the
                // read is in flight and if the account template is unavailable.
                let (binding, executor) = (self.binding.clone(), cx.background_executor().clone());
                self.request = Some(cx.spawn_in(w, async move |editor, cx| {
                    let defaults = session::read_status_defaults(&binding, &executor).await;
                    let _ = editor.update_in(cx, |editor, w, cx| {
                        let untouched = editor.label_drafts.len() == 3
                            && editor
                                .label_drafts
                                .iter()
                                .zip(["working", "done", "stuck"])
                                .all(|(draft, id)| draft.id == id)
                            && editor
                                .label_drafts
                                .iter()
                                .zip(["Working on it", "Done", "Stuck"])
                                .all(|(draft, name)| draft.name.read(cx).value() == name);
                        if editor.kind == ColumnKind::Status && !editor.editing && untouched {
                            if let Ok(defaults) = defaults {
                                editor.label_drafts = label_defaults(
                                    ColumnKind::Status,
                                    Some(&defaults.labels),
                                    w,
                                    cx,
                                );
                            }
                            cx.notify();
                        }
                    });
                }));
            }
        }
        if kind == ColumnKind::ProgressTracking && self.progress.is_none() {
            let mut progress = ProgressDraft::default();
            progress.prepare(None, &self.snapshot, w, cx);
            self.progress = Some(progress);
        }
        if kind == ColumnKind::Mirror && self.mirror.is_none() {
            self.mirror = Some(mirror::settings::Draft::new(None, &self.snapshot, w, cx));
        }
        if kind == ColumnKind::ExtractInfo && self.extraction.is_none() {
            self.extraction = Some(extraction::SettingsDraft::new(
                None,
                &self.snapshot,
                self.id,
                self.binding.clone(),
                w,
                cx,
            ));
        }
        if kind == ColumnKind::ConnectBoards && changed {
            self.connections
                .update(cx, |settings, cx| settings.prepare(None, w, cx));
        }
        if kind == ColumnKind::Button && changed {
            let button = ButtonColumnSettings::default();
            self.button_text
                .update(cx, |input, cx| input.set_value(button.text, w, cx));
            self.button_color_value = button.color.clone();
            if let Ok(color) = Hsla::parse_hex(&button.color) {
                self.button_color
                    .update(cx, |picker, cx| picker.set_value(color, w, cx));
            }
        }
        self.choosing = false;
        if self.editing && self.presentation.is_touch() {
            // A type selection leaves text entry so the mobile IME can dismiss.
            self.focus.focus(w, cx);
        } else {
            self.name.update(cx, |input, cx| input.focus(w, cx));
        }
        cx.notify();
    }

    /// The product's Priority tile is a Status preset, not a distinct kind.
    fn choose_priority(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_busy(cx) || self.editing {
            return;
        }
        self.choose_kind(ColumnKind::Status, w, cx);
        if self.kind != ColumnKind::Status || self.editing {
            return;
        }
        self.name
            .update(cx, |input, cx| input.set_value("Priority", w, cx));
        self.label_drafts = priority_label_defaults(w, cx);
        self.status_completion_edits.clear();
        self.name.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }
    fn auto_number_draft(&self, cx: &App) -> AutoNumberSettings {
        AutoNumberSettings {
            across_board: self.auto_number_scope.read(cx).selected_value()
                == Some(&AUTO_NUMBER_SCOPE[1]),
            descending: self.auto_number_order.read(cx).selected_value()
                == Some(&AUTO_NUMBER_ORDER[1]),
            prefix: self.auto_number_prefix.read(cx).value().to_string(),
        }
    }

    fn status_completion(&self) -> &[StatusCompletionLabel] {
        self.snapshot
            .columns
            .iter()
            .find(|column| column.id == self.id)
            .map_or(&[], |column| column.status_completion.as_slice())
    }

    /// Label payload for a new Status or Dropdown column. `None` leaves existing
    /// columns and other kinds untouched.
    fn labels_input(&self, cx: &App) -> Option<Vec<ColumnLabelInput>> {
        if self.editing || !matches!(self.kind, ColumnKind::Status | ColumnKind::Dropdown) {
            return None;
        }
        Some(
            self.label_drafts
                .iter()
                .enumerate()
                .map(|(position, row)| {
                    let color = row
                        .color
                        .read(cx)
                        .value()
                        .map(|color| Hsla { a: 1., ..color }.to_hex())
                        .unwrap_or_else(|| "#c4c4c4".into());
                    ColumnLabelInput {
                        id: row.id.clone(),
                        name: row.name.read(cx).value().to_string(),
                        color,
                        position: position as i64,
                        state: row.state,
                        is_done: (self.kind == ColumnKind::Status).then_some(row.is_done),
                    }
                })
                .collect(),
        )
    }

    /// Editable label rows: colour, name, Move up, Archive/Restore, Add label
    /// and the retained note.
    fn label_rows(&mut self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let touch = self.presentation.is_touch();
        let mut rows = div().id("column-labels").flex().flex_col().w_full();
        for (index, row) in self.label_drafts.iter().enumerate() {
            let archived = row.state != 0;
            let name_label = row.name.read(cx).value().to_string();
            rows = rows.child(
                div()
                    .id(format!("column-label-row-{index}"))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(rems(7. / 16.))
                    .my(rems(0.5))
                    .when(touch, |row| row.flex_wrap())
                    .child(
                        div().w(rems(34. / 16.)).h(rems(2.)).flex_none().child(
                            ColorPicker::new(&row.color)
                                .accessibility_label(format!("Label {} colour", index + 1)),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(rems(70. / 16.))
                            .when(touch, |field| field.w(rems(150. / 16.)))
                            .child(
                                Input::new(&row.name)
                                    .small()
                                    .id(key(format!("column-label-name-{index}")))
                                    .aria_label(format!("Label {} name", index + 1)),
                            ),
                    )
                    .child(
                        Button::new(key(format!("column-label-up-{index}")))
                            .label("↑")
                            .accessibility_label(if name_label.is_empty() {
                                format!("Move label {} up", index + 1)
                            } else {
                                format!("Move label {name_label} up")
                            })
                            .disabled(busy || index == 0)
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                if index > 0 && index < editor.label_drafts.len() {
                                    editor.label_drafts.swap(index - 1, index);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(key(format!("column-label-archive-{index}")))
                            .label(if archived { "Restore" } else { "Archive" })
                            .accessibility_label(format!(
                                "{} {}",
                                if archived { "Restore" } else { "Archive" },
                                if name_label.is_empty() {
                                    format!("label {}", index + 1)
                                } else {
                                    name_label
                                }
                            ))
                            .disabled(busy)
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                if let Some(row) = editor.label_drafts.get_mut(index) {
                                    row.state = if row.state == 0 { 1 } else { 0 };
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        rows = rows
            .child(
                Button::new("column-label-add")
                    .label("Add label")
                    .icon(IconName::Plus)
                    .disabled(busy || self.label_drafts.len() >= 250)
                    .on_click(cx.listener(|editor, _, w, cx| {
                        let index = editor.label_drafts.len();
                        let color = STRUCTURE_COLORS[index % STRUCTURE_COLORS.len()];
                        editor.label_drafts.push(LabelDraft {
                            id: format!("l-{}", Uuid::new_v4()),
                            name: cx.new(|cx| InputState::new(w, cx).default_value("New label")),
                            color: cx.new(|cx| {
                                ColorPickerState::new(w, cx).default_value(
                                    Hsla::parse_hex(color)
                                        .unwrap_or_else(|_| Hsla::parse_hex("#c4c4c4").unwrap()),
                                )
                            }),
                            state: 0,
                            is_done: false,
                        });
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Archived labels remain visible in existing cells and can be restored."),
            );
        div()
            .id("column-labels-editor")
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .child(div().text_base().child("Labels"))
            .child(rows)
            .into_any_element()
    }

    fn done_status_labels(&self) -> Option<Vec<String>> {
        if self.kind != ColumnKind::Status || self.status_completion_edits.is_empty() {
            return None;
        }
        let mut changed = false;
        let mut keys = Vec::new();
        for label in self.status_completion() {
            let done = self
                .status_completion_edits
                .get(&label.key)
                .copied()
                .unwrap_or(label.is_done);
            changed |= done != label.is_done;
            if done {
                keys.push(label.key.clone());
            }
        }
        changed.then_some(keys)
    }

    /// The product's phone type picker: two-column icon grids under the
    /// Essentials, Super useful and More columns headings.
    fn touch_type_picker(&mut self, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let sections = touch_type_sections(query);
        let has_results = sections.iter().any(|(_, entries)| !entries.is_empty());
        let mut picker = div()
            .id("column-form-type-picker")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .capture_action(
                cx.listener(|editor, _: &gpui_kit::component::input::Escape, w, cx| {
                    editor.cancel(w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                Input::new(&self.search)
                    .id("column-search")
                    .aria_label("Search columns"),
            );
        for (title, entries) in sections {
            if entries.is_empty() {
                continue;
            }
            picker = picker.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id(format!(
                                "column-type-heading-{}",
                                title.to_lowercase().replace(' ', "-")
                            ))
                            .test_support()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .aria_label(title)
                            .child(title),
                    )
                    .child(
                        div()
                            .id(format!(
                                "column-type-section-{}",
                                title.to_lowercase().replace(' ', "-")
                            ))
                            .test_support()
                            .grid()
                            .grid_cols(2)
                            .gap_2()
                            .children(entries.into_iter().map(|(label, choice, icon)| {
                                let button =
                                    Button::new(SharedString::from(type_picker_id(choice)))
                                        .label(label)
                                        .icon(icon)
                                        .justify_start()
                                        .w_full()
                                        .min_h(rems(3.));
                                button.on_click(cx.listener(move |editor, _, w, cx| match choice {
                                    TypeChoice::Kind(kind) => editor.choose_kind(kind, w, cx),
                                    TypeChoice::Priority => editor.choose_priority(w, cx),
                                }))
                            })),
                    ),
            );
        }
        if !has_results {
            picker = picker.child("No matching column types");
        }
        picker.into_any_element()
    }

    pub(super) fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_busy(cx)
            || self.uncertain
            || self.name.read(cx).value().trim().is_empty()
        {
            return;
        }
        let title = self.name.read(cx).value().to_string();
        let width = self.width.read(cx).value().parse::<i64>().ok();
        if title.trim().encode_utf16().count() > 160
            || !width.is_some_and(|width| (48..=800).contains(&width))
        {
            self.error =
                Some("Use a column name of 1–160 characters and width of 48–800 pixels.".into());
            cx.notify();
            return;
        }
        let button = if self.kind == ColumnKind::Button {
            let text = self.button_text.read(cx).value().trim().to_owned();
            if text.is_empty() || text.encode_utf16().count() > 160 {
                self.error = Some("Use a name of 1–160 characters.".into());
                cx.notify();
                return;
            }
            if !valid_button_color(&self.button_color_value) {
                self.error = Some("Choose a six-digit hex colour.".into());
                cx.notify();
                return;
            }
            Some(ButtonColumnSettings::new(
                text,
                self.button_color_value.clone(),
            ))
        } else {
            None
        };
        let progress_tracking = if self.kind == ColumnKind::ProgressTracking {
            let Some(draft) = &self.progress else {
                return;
            };
            match draft.settings(&self.snapshot, cx) {
                Ok(settings) => Some(settings),
                Err(message) => {
                    self.error = Some(message.into());
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let formula = if self.kind == ColumnKind::Formula {
            match self.formula.settings(cx) {
                Ok(settings) => Some(settings),
                Err(message) => {
                    self.error = Some(message.into());
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let extraction = if self.kind == ColumnKind::ExtractInfo {
            let Some(draft) = &self.extraction else {
                return;
            };
            match draft.settings(cx) {
                Ok(settings) => Some(settings),
                Err(message) => {
                    self.error = Some(message.into());
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let mirror = if self.kind == ColumnKind::Mirror {
            let Some(draft) = &self.mirror else {
                return;
            };
            match draft.settings() {
                Ok(settings) => settings,
                Err(message) => {
                    self.error = Some(message.into());
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        self.busy = true;
        self.error = None;
        self.connections
            .update(cx, |settings, cx| settings.set_disabled(true, cx));
        let input = CreateColumn {
            id: self.id,
            column_revision: self.column_revision,
            board_revision: self.snapshot.board_revision,
            title,
            kind: self.kind,
            position: self
                .snapshot
                .columns
                .iter()
                .find(|column| column.id == self.id)
                .map_or_else(
                    || {
                        self.snapshot
                            .columns
                            .iter()
                            .map(|column| column.position)
                            .max()
                            .unwrap_or(-1)
                            + 1
                    },
                    |column| column.position,
                ),
            width: width.unwrap(),
            connection_config: (self.kind == ColumnKind::ConnectBoards)
                .then(|| self.connections.read(cx).config()),
            preserve_text_on_connect: self.kind == ColumnKind::ConnectBoards
                && self.preserve_text_on_connect,
            button,
            auto_number: (self.kind == ColumnKind::AutoNumber).then(|| self.auto_number_draft(cx)),
            progress_tracking,
            formula,
            extraction,
            mirror,
            done_status_labels: self.done_status_labels(),
            labels: self.labels_input(cx),
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |editor, cx| {
            let result = session::create_column(&binding, board, &input, &executor).await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                editor.busy = false;
                editor
                    .connections
                    .update(cx, |settings, cx| settings.set_disabled(false, cx));
                match result {
                    Ok(read) => editor.accept_review(read, w, cx),
                    Err(ColumnSaveError::Edit(error)) => editor.fail_save(error, cx),
                    Err(
                        ColumnSaveError::FormulaInvalid(message)
                        | ColumnSaveError::MirrorInvalid(message)
                        | ColumnSaveError::ExtractionInvalid(message),
                    ) => {
                        editor.uncertain = false;
                        editor.error = Some(message);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn fail_save(&mut self, error: EditError, cx: &mut Context<Self>) {
        self.uncertain = !matches!(
            error,
            EditError::InvalidDraft
                | EditError::ConnectionTextConfirmation
                | EditError::DependencyExists
        );
        self.error = Some(match error {
            EditError::ConnectionTextConfirmation => "Confirm that the original text should be retained as a source note before configuring connections.",
            EditError::DependencyExists => "This board already has an active Dependency column.",
            EditError::InvalidDraft => "The column could not be saved. Check its name and width.",
            EditError::Conflict => "The board changed. Review the latest board before applying your retained draft.",
            _ => "The column could not be confirmed. Your draft is retained. Review the latest board before retrying.",
        }.into());
        if matches!(
            error,
            EditError::PermissionDenied | EditError::SessionRejected
        ) {
            let _ = self.owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
        }
        cx.notify();
    }
    fn review_kind_compatible(&self, kind: ColumnKind) -> bool {
        kind == self.kind
            || (self.original_kind == Some(ColumnKind::Text)
                && self.kind == ColumnKind::ConnectBoards
                && kind == ColumnKind::Text)
    }
    fn review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_busy(cx) {
            return;
        }
        self.busy = true;
        self.connections
            .update(cx, |settings, cx| settings.set_disabled(true, cx));
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |editor, cx| {
            let read = session::read_columns(&binding, board, &executor).await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                editor.busy = false;
                editor
                    .connections
                    .update(cx, |settings, cx| settings.set_disabled(false, cx));
                match read {
                    Ok(read) => editor.accept_review(read, w, cx),
                    Err(error) => {
                        editor.error =
                            Some("Could not read the latest board. Your draft is retained.".into());
                        if matches!(
                            error,
                            EditError::PermissionDenied | EditError::SessionRejected
                        ) {
                            let _ = editor.owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn accept_review(&mut self, read: ColumnTable, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(column) = read.columns.iter().find(|column| column.id == self.id) {
            if column.kind == self.kind
                && column.title == self.name.read(cx).value().trim()
                && Some(column.width) == self.width.read(cx).value().parse::<i64>().ok()
                && (self.kind != ColumnKind::ConnectBoards
                    || column.connection_config.as_ref()
                        == Some(&self.connections.read(cx).config()))
                && (self.kind != ColumnKind::AutoNumber
                    || column.auto_number.clone().unwrap_or_default() == self.auto_number_draft(cx))
                && (self.kind != ColumnKind::ProgressTracking
                    || self
                        .progress
                        .as_ref()
                        .and_then(|draft| draft.settings(&read, cx).ok())
                        .as_ref()
                        == column.progress_tracking.as_ref())
                && (self.kind != ColumnKind::Formula
                    || self.formula.settings(cx).ok().as_ref() == column.formula.as_ref())
                && (self.kind != ColumnKind::ExtractInfo
                    || self
                        .extraction
                        .as_ref()
                        .and_then(|draft| draft.settings(cx).ok())
                        .as_ref()
                        == column.extraction.as_ref())
                && (self.kind != ColumnKind::Mirror
                    || self.mirror.as_ref().and_then(|draft| draft.retained())
                        == column.mirror.as_ref())
                && (self.kind != ColumnKind::Button
                    || column.button.as_ref()
                        == Some(&ButtonColumnSettings::new(
                            self.button_text.read(cx).value().trim().to_owned(),
                            self.button_color_value.clone(),
                        )))
                && self.done_status_labels().is_none_or(|keys| {
                    let mut done = column
                        .status_completion
                        .iter()
                        .filter(|label| label.is_done);
                    done.clone().count() == keys.len()
                        && done.all(|label| keys.contains(&label.key))
                })
            {
                let open_button_automation = self.kind == ColumnKind::Button && !self.editing;
                let button_column = self.id;
                let _ = self.owner.update(cx, |table, cx| {
                    table.accept_columns(read, w, cx);
                    table.finish_column_form(w, cx);
                    if open_button_automation {
                        table.open_automation_for_button(button_column, w, cx);
                    }
                    table.reconcile = true;
                    table.reload(w, cx);
                });
                return;
            }
            self.error = Some(if !self.review_kind_compatible(column.kind) {
                format!(
                    "This column was saved as {} and its type cannot be changed. Your draft is retained. Cancel and add a new {} column to use this type.",
                    kind_name(column.kind),
                    kind_name(self.kind)
                )
            } else {
                "The column was saved with earlier settings. Your newer draft is retained. Review the accepted settings before applying it.".into()
            });
            self.uncertain = true;
        }
        self.latest = Some(read);
        cx.notify();
    }
}
impl Render for ColumnEditor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = self.presentation.is_touch() || w.viewport_size().width <= gpui_kit::px(700.);
        if self.choosing {
            let query = self.search.read(cx).value().trim().to_lowercase();
            if self.presentation.is_touch() {
                return self.touch_type_picker(&query, cx);
            }
            return div()
                .id("column-form-type-picker")
                .test_support()
                .track_focus(&self.focus)
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .capture_action(cx.listener(
                    |editor, _: &gpui_kit::component::input::Escape, w, cx| {
                        editor.cancel(w, cx);
                        cx.stop_propagation();
                    },
                ))
                .child(
                    Input::new(&self.search)
                        .id("column-search")
                        .aria_label("Search columns"),
                )
                .when("connect boards".contains(&query), |picker| {
                    picker.child("More columns").child(
                        Button::new("choose-connect-boards-column")
                            .label("Connect boards")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::ConnectBoards, w, cx)
                            })),
                    )
                })
                .when("status".contains(&query), |picker| {
                    picker.child("Essentials").child(
                        Button::new("choose-status-column")
                            .label("Status")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Status, w, cx)
                            })),
                    )
                })
                .when("text".contains(&query), |picker| {
                    picker.child("Essentials").child(
                        Button::new("choose-text-column")
                            .label("Text")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Text, w, cx);
                            })),
                    )
                })
                .when("long text".contains(&query), |picker| {
                    picker.child(
                        Button::new("choose-long-text-column")
                            .label("Long text")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::LongText, w, cx)
                            })),
                    )
                })
                .when("numbers".contains(&query), |picker| {
                    picker.child(
                        Button::new("choose-number-column")
                            .label("Numbers")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Number, w, cx)
                            })),
                    )
                })
                .when("date".contains(&query), |picker| {
                    picker.child(Button::new("choose-date-column").label("Date").on_click(
                        cx.listener(|editor, _, w, cx| editor.choose_kind(ColumnKind::Date, w, cx)),
                    ))
                })
                .when(
                    "checkbox".contains(&query) || "formula".contains(&query),
                    |picker| {
                        picker.child("Super useful").children(
                            [
                                ("checkbox", ColumnKind::Checkbox),
                                ("formula", ColumnKind::Formula),
                            ]
                            .into_iter()
                            .filter(|(key, _)| key.contains(&query))
                            .map(|(key, kind)| {
                                Button::new(SharedString::from(format!("choose-{key}-column")))
                                    .label(kind_name(kind))
                                    .on_click(cx.listener(move |editor, _, w, cx| {
                                        editor.choose_kind(kind, w, cx)
                                    }))
                            }),
                        )
                    },
                )
                .when("extract info".contains(&query), |picker| {
                    picker.child("AI-powered").child(
                        Button::new("choose-extract-info-column")
                            .label("Extract info")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::ExtractInfo, w, cx)
                            })),
                    )
                })
                .when(!query.is_empty() && "rating".contains(&query), |picker| {
                    picker
                        .child(
                            div()
                                .id("rating-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .child("More columns"),
                        )
                        .child(
                            Button::new("choose-rating-column")
                                .label("Rating")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::Rating, w, cx)
                                })),
                        )
                })
                .when(
                    !query.is_empty() && "color picker".contains(&query),
                    |picker| {
                        picker
                            .when(!"rating".contains(&query), |picker| {
                                picker.child(
                                    div()
                                        .id("color-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            })
                            .child(
                                Button::new("choose-color-picker-column")
                                    .label("Color picker")
                                    .on_click(cx.listener(|editor, _, w, cx| {
                                        editor.choose_kind(ColumnKind::ColorPicker, w, cx)
                                    })),
                            )
                    },
                )
                .when(!query.is_empty() && "link".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query) && !"color picker".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("link-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(Button::new("choose-link-column").label("Link").on_click(
                            cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Link, w, cx)
                            }),
                        ))
                })
                .when(!query.is_empty() && "country".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("country-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(
                            Button::new("choose-country-column")
                                .label("Country")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::Country, w, cx)
                                })),
                        )
                })
                .when(!query.is_empty() && "email".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("email-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(Button::new("choose-email-column").label("Email").on_click(
                            cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Email, w, cx)
                            }),
                        ))
                })
                .when(!query.is_empty() && "phone".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("phone-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(Button::new("choose-phone-column").label("Phone").on_click(
                            cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Phone, w, cx)
                            }),
                        ))
                })
                .when(!query.is_empty() && "hour".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query)
                                && !"phone".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("hour-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(Button::new("choose-hour-column").label("Hour").on_click(
                            cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Hour, w, cx)
                            }),
                        ))
                })
                .when(!query.is_empty() && "week".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query)
                                && !"phone".contains(&query)
                                && !"hour".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("week-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(Button::new("choose-week-column").label("Week").on_click(
                            cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Week, w, cx)
                            }),
                        ))
                })
                .when(!query.is_empty() && "location".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query)
                                && !"phone".contains(&query)
                                && !"hour".contains(&query)
                                && !"week".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("location-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(
                            Button::new("choose-location-column")
                                .label("Location")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::Location, w, cx)
                                })),
                        )
                })
                .when(!query.is_empty() && "timeline".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query)
                                && !"phone".contains(&query)
                                && !"hour".contains(&query)
                                && !"week".contains(&query)
                                && !"location".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("timeline-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(
                            Button::new("choose-timeline-column")
                                .label("Timeline")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::Timeline, w, cx)
                                })),
                        )
                })
                .when(
                    !query.is_empty() && "world clock".contains(&query),
                    |picker| {
                        picker
                            .when(
                                !"rating".contains(&query)
                                    && !"color picker".contains(&query)
                                    && !"link".contains(&query)
                                    && !"country".contains(&query)
                                    && !"email".contains(&query)
                                    && !"phone".contains(&query)
                                    && !"hour".contains(&query)
                                    && !"week".contains(&query)
                                    && !"location".contains(&query)
                                    && !"timeline".contains(&query),
                                |picker| {
                                    picker.child(
                                        div()
                                            .id("world-clock-column-section")
                                            .role(Role::Heading)
                                            .aria_label("More columns")
                                            .test_support()
                                            .child("More columns"),
                                    )
                                },
                            )
                            .child(
                                Button::new("choose-world-clock-column")
                                    .label("World clock")
                                    .on_click(cx.listener(|editor, _, w, cx| {
                                        editor.choose_kind(ColumnKind::WorldClock, w, cx)
                                    })),
                            )
                    },
                )
                .when(!query.is_empty() && "doc".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query)
                                && !"phone".contains(&query)
                                && !"hour".contains(&query)
                                && !"week".contains(&query)
                                && !"location".contains(&query)
                                && !"timeline".contains(&query)
                                && !"world clock".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("doc-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(
                            Button::new("choose-doc-column")
                                .label("monday Doc")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::Doc, w, cx)
                                })),
                        )
                })
                .when(!query.is_empty() && "vote".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query)
                                && !"phone".contains(&query)
                                && !"hour".contains(&query)
                                && !"week".contains(&query)
                                && !"location".contains(&query)
                                && !"timeline".contains(&query)
                                && !"world clock".contains(&query)
                                && !"doc".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("vote-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(Button::new("choose-vote-column").label("Vote").on_click(
                            cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Vote, w, cx)
                            }),
                        ))
                })
                .when(!query.is_empty() && "item id".contains(&query), |picker| {
                    picker
                        .when(
                            !"rating".contains(&query)
                                && !"color picker".contains(&query)
                                && !"link".contains(&query)
                                && !"country".contains(&query)
                                && !"email".contains(&query)
                                && !"phone".contains(&query)
                                && !"hour".contains(&query)
                                && !"week".contains(&query)
                                && !"location".contains(&query)
                                && !"timeline".contains(&query)
                                && !"world clock".contains(&query)
                                && !"doc".contains(&query)
                                && !"vote".contains(&query),
                            |picker| {
                                picker.child(
                                    div()
                                        .id("item-id-column-section")
                                        .role(Role::Heading)
                                        .aria_label("More columns")
                                        .test_support()
                                        .child("More columns"),
                                )
                            },
                        )
                        .child(
                            Button::new("choose-item-id-column")
                                .label("Item ID")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::ItemId, w, cx)
                                })),
                        )
                })
                .when(
                    !query.is_empty() && "creation log".contains(&query),
                    |picker| {
                        picker
                            .child(
                                div()
                                    .id("creation-log-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .child("More columns"),
                            )
                            .child(
                                Button::new("choose-creation-log-column")
                                    .label("Creation log")
                                    .on_click(cx.listener(|editor, _, w, cx| {
                                        editor.choose_kind(ColumnKind::CreationLog, w, cx)
                                    })),
                            )
                    },
                )
                .when(
                    !query.is_empty() && "last updated".contains(&query),
                    |picker| {
                        picker
                            .child(
                                div()
                                    .id("last-updated-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .child("More columns"),
                            )
                            .child(
                                Button::new("choose-last-updated-column")
                                    .label("Last updated")
                                    .on_click(cx.listener(|editor, _, w, cx| {
                                        editor.choose_kind(ColumnKind::LastUpdated, w, cx)
                                    })),
                            )
                    },
                )
                .when(
                    !query.is_empty() && "auto number".contains(&query),
                    |picker| {
                        picker
                            .child(
                                div()
                                    .id("auto-number-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .child("More columns"),
                            )
                            .child(
                                Button::new("choose-auto-number-column")
                                    .label("Auto number")
                                    .on_click(cx.listener(|editor, _, w, cx| {
                                        editor.choose_kind(ColumnKind::AutoNumber, w, cx)
                                    })),
                            )
                    },
                )
                .when(
                    !query.is_empty() && "progress tracking".contains(&query),
                    |picker| {
                        picker
                            .child(
                                div()
                                    .id("progress-tracking-column-section")
                                    .role(Role::Heading)
                                    .aria_label("More columns")
                                    .test_support()
                                    .text_sm()
                                    .child("More columns"),
                            )
                            .child(
                                Button::new("choose-progress-tracking-column")
                                    .label("Progress tracking")
                                    .on_click(cx.listener(|editor, _, w, cx| {
                                        editor.choose_kind(ColumnKind::ProgressTracking, w, cx)
                                    })),
                            )
                    },
                )
                .when(
                    !query.is_empty() && "time tracking".contains(&query),
                    |picker| {
                        picker.child(div().text_sm().child("More columns")).child(
                            Button::new("choose-time-tracking-column")
                                .label("Time tracking")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::TimeTracking, w, cx)
                                })),
                        )
                    },
                )
                .when("dependency".contains(&query), |picker| {
                    picker.child(div().text_sm().child("Board Power-Up")).child(
                        Button::new("choose-dependency-column")
                            .label("Dependency")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Dependency, w, cx)
                            })),
                    )
                })
                .when(!query.is_empty() && "mirror".contains(&query), |picker| {
                    picker.child(div().text_sm().child("More columns")).child(
                        Button::new("choose-mirror-column")
                            .label("Mirror")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Mirror, w, cx)
                            })),
                    )
                })
                .when(!query.is_empty() && "button".contains(&query), |picker| {
                    picker
                        .child(
                            div()
                                .id("button-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .child("More columns"),
                        )
                        .child(
                            Button::new("choose-button-column")
                                .label("Button")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::Button, w, cx)
                                })),
                        )
                })
                .when(!query.is_empty() && "people".contains(&query), |picker| {
                    picker
                        .child(
                            div()
                                .id("people-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .child("More columns"),
                        )
                        .child(
                            Button::new("choose-people-column")
                                .label("People")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::People, w, cx)
                                })),
                        )
                })
                .when(!query.is_empty() && "dropdown".contains(&query), |picker| {
                    picker
                        .child(
                            div()
                                .id("dropdown-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .child("More columns"),
                        )
                        .child(
                            Button::new("choose-dropdown-column")
                                .label("Dropdown")
                                .on_click(cx.listener(|editor, _, w, cx| {
                                    editor.choose_kind(ColumnKind::Dropdown, w, cx)
                                })),
                        )
                })
                .when(!query.is_empty() && "tags".contains(&query), |picker| {
                    picker
                        .child(
                            div()
                                .id("tags-column-section")
                                .role(Role::Heading)
                                .aria_label("More columns")
                                .test_support()
                                .child("More columns"),
                        )
                        .child(Button::new("choose-tags-column").label("Tags").on_click(
                            cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Tags, w, cx)
                            }),
                        ))
                })
                .when("files".contains(&query), |picker| {
                    picker
                        .child(
                            div()
                                .id("files-column-section")
                                .role(Role::Heading)
                                .aria_label("Super useful")
                                .test_support()
                                .text_sm()
                                .child("Super useful"),
                        )
                        .child(Button::new("choose-files-column").label("Files").on_click(
                            cx.listener(|editor, _, w, cx| {
                                editor.choose_kind(ColumnKind::Files, w, cx)
                            }),
                        ))
                })
                .when(
                    !"files".contains(&query)
                        && !"text".contains(&query)
                        && !"numbers".contains(&query)
                        && !"date".contains(&query)
                        && !"checkbox".contains(&query)
                        && !"formula".contains(&query)
                        && !"extract info".contains(&query)
                        && !"mirror".contains(&query)
                        && !"time tracking".contains(&query)
                        && !"dependency".contains(&query)
                        && !"rating".contains(&query)
                        && !"color picker".contains(&query)
                        && !"long text".contains(&query)
                        && !"link".contains(&query)
                        && !"country".contains(&query)
                        && !"email".contains(&query)
                        && !"phone".contains(&query)
                        && !"hour".contains(&query)
                        && !"week".contains(&query)
                        && !"location".contains(&query)
                        && !"timeline".contains(&query)
                        && !"world clock".contains(&query)
                        && !"doc".contains(&query)
                        && !"vote".contains(&query)
                        && !"item id".contains(&query)
                        && !"creation log".contains(&query)
                        && !"last updated".contains(&query)
                        && !"progress tracking".contains(&query)
                        && !"auto number".contains(&query)
                        && !"button".contains(&query)
                        && !"people".contains(&query)
                        && !"dropdown".contains(&query)
                        && !"tags".contains(&query)
                        && !"connect boards".contains(&query),
                    |picker| picker.child("No matching column types"),
                )
                .into_any_element();
        }
        let busy = self.interaction_busy(cx);
        let input = |input: &Entity<InputState>, id, label| {
            Input::new(input)
                .id(id)
                .aria_label(label)
                .disabled(busy)
                .min_h(rems(2.625))
                .when(self.presentation.is_touch(), |input| input.large())
        };
        let mut body = div()
            .id("add-column-form")
            .flex()
            .flex_col()
            .gap_3()
            .p(if compact { rems(1.) } else { rems(1.5) })
            .capture_action(
                cx.listener(|editor, _: &gpui_kit::component::input::Escape, w, cx| {
                    if editor.kind == ColumnKind::Button
                        && editor.button_color.read(cx).is_open()
                    {
                        let picker_focus = editor.button_color.read(cx).focus_handle(cx);
                        editor
                            .button_color
                            .update(cx, |picker, cx| picker.set_open(false, cx));
                        picker_focus.focus(w, cx);
                        cx.stop_propagation();
                        return;
                    }
                    editor.cancel(w, cx);
                    cx.stop_propagation();
                }),
            )
            .child("Column name")
            .child(input(&self.name, "column-name", "Column name"))
            .when(!self.editing, |body| {
                body.child(
                    Button::new("column-change-type")
                        .label(format!("{} · Change type", kind_name(self.kind)))
                        .self_start()
                        .disabled(busy)
                        .on_click(cx.listener(|editor, _, w, cx| {
                            editor.choosing = true;
                            editor.search.update(cx, |input, cx| {
                                input.set_value("", w, cx);
                                input.focus(w, cx);
                            });
                            cx.notify();
                        })),
                )
            })
            .when(self.editing && self.kind == ColumnKind::Formula, |body| {
                body.child(
                    div().id("column-existing-type").role(Role::Group)
                        .aria_label("Column type: Formula").test_support()
                        .flex().items_center().gap_2().text_sm()
                        .child(IconName::Asterisk).child("Formula"),
                ).child(
                    div().id("column-existing-note").test_support().text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Existing values keep their column type."),
                )
            })
            .when(self.editing && self.kind != ColumnKind::Formula, |body| {
                let mut types = div().id("column-existing-type").role(Role::Group).aria_label("Column type").test_support().grid().grid_cols(if compact { 2 } else { 3 }).gap_2().my_3();
                for (label, kind) in SETTINGS_COLUMN_TYPES {
                    let enabled = self.original_kind == Some(ColumnKind::Text) && kind == Some(ColumnKind::ConnectBoards);
                    types = types.child(Button::new(key(format!("column-type-{label}"))).accessibility_label(label).icon(match kind {
                        Some(ColumnKind::People) => IconName::User,
                        Some(ColumnKind::Date | ColumnKind::Timeline | ColumnKind::Week) => IconName::Calendar,
                        Some(ColumnKind::Number | ColumnKind::Formula | ColumnKind::AutoNumber | ColumnKind::ItemId) => IconName::Asterisk,
                        Some(ColumnKind::ProgressTracking) => IconName::Activity,
                        Some(ColumnKind::TimeTracking) => IconName::Clock,
                        Some(ColumnKind::Files | ColumnKind::Doc) => IconName::File,
                        Some(ColumnKind::ConnectBoards | ColumnKind::Dependency | ColumnKind::Link) => IconName::ExternalLink,
                        Some(ColumnKind::Checkbox | ColumnKind::Status) => IconName::Check,
                        Some(ColumnKind::Rating | ColumnKind::Vote) => IconName::Star,
                        Some(ColumnKind::Dropdown | ColumnKind::Tags) => IconName::ChevronDown,
                        Some(ColumnKind::Country | ColumnKind::WorldClock) => IconName::Globe,
                        Some(ColumnKind::Location) => IconName::Map,
                        Some(ColumnKind::ColorPicker) => IconName::Palette,
                        _ => IconName::FileText,
                    }).child(div().flex_1().min_w_0().whitespace_normal().child(label)).selected(kind == Some(self.kind)).toggled(kind == Some(self.kind)).disabled(busy || !enabled).min_w_0().w_full().min_h(rems(3.)).px_3().text_sm().justify_start().on_click(cx.listener(move |editor, _, w, cx| {
                        if let Some(kind) = kind { editor.choose_kind(kind,w,cx); }
                    })));
                }
                body.child(
                    types,
                )
                .child(
                    div()
                        .id("column-existing-note")
                        .test_support()
                        .aria_label(if self.original_kind == Some(ColumnKind::Text) {
                            "You can configure this text column as Connect boards while retaining its original text. Other type changes require a new column."
                        } else { "Existing values keep their column type." })
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if self.original_kind == Some(ColumnKind::Text) {
                            "You can configure this text column as Connect boards while retaining its original text. Other type changes require a new column."
                        } else { "Existing values keep their column type." }),
                )
            })
            .child("Width (pixels)")
            .child(input(&self.width, "column-width", "Width (pixels)"));
        if self.kind == ColumnKind::ProgressTracking
            && let Some(progress) = &self.progress
        {
            body =
                body.child(progress.render(&self.snapshot, busy, self.presentation.is_touch(), cx));
        }
        if self.kind == ColumnKind::Formula {
            body = body.child(self.formula.render(busy, self.presentation.is_touch(), cx));
        }
        if self.kind == ColumnKind::ExtractInfo
            && let Some(extraction) = &self.extraction
        {
            body = body.child(extraction.render(busy, self.presentation.is_touch(), cx));
        }
        if self.kind == ColumnKind::Mirror
            && let Some(mirror) = &self.mirror
        {
            body = body.child(mirror.render(
                mirror::settings::has_connections(&self.snapshot),
                busy,
                self.presentation.is_touch(),
                cx,
            ));
        }
        if self.kind == ColumnKind::AutoNumber {
            for (id, label, state) in [
                (
                    "column-auto-number-scope",
                    "Number items",
                    &self.auto_number_scope,
                ),
                ("column-auto-number-order", "Order", &self.auto_number_order),
            ] {
                body = body.child(label).child(
                    div().h(rems(2.625)).child(
                        Select::new(state)
                            .id(id)
                            .accessibility_label(label)
                            .disabled(busy)
                            .h_full()
                            .when(self.presentation.is_touch(), |select| select.large()),
                    ),
                );
            }
            body = body.child("Prefix").child(input(
                &self.auto_number_prefix,
                "column-auto-number-prefix",
                "Prefix",
            ));
        }
        if self.kind == ColumnKind::Button {
            let button_color = Hsla::parse_hex(&self.button_color_value)
                .unwrap_or_else(|_| Hsla::parse_hex("#0073ea").unwrap());
            let color_control = if busy {
                Button::new("column-button-color-disabled")
                    .disabled(true)
                    .w(rems(3.5))
                    .h(rems(2.25))
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(button_color)
                            .foreground(gpui_kit::white()),
                    )
                    .bg(button_color)
                    .into_any_element()
            } else {
                ColorPicker::new(&self.button_color)
                    .label("Button color")
                    .accessibility_label("Button color")
                    .into_any_element()
            };
            body = body
                .child("Button text")
                .child(input(
                    &self.button_text,
                    "column-button-text",
                    "Button text",
                ))
                .child(
                    div()
                        .id("column-button-color-field")
                        .test_support()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child("Button color")
                        .child(color_control),
                );
            if self.editing {
                body = body.child(
                    Button::new("column-button-automation")
                        .label("Configure button automation")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|editor, _, w, cx| editor.open_button_automation(w, cx)),
                        ),
                );
            }
        }
        if self.kind == ColumnKind::ConnectBoards {
            body = body.child(self.connections.clone());
            if self.original_kind == Some(ColumnKind::Text) {
                body = body.child(Checkbox::new("connection-preserve-text").label("Keep original text and link unique matching item names on the selected boards").checked(self.preserve_text_on_connect).disabled(busy).when(self.presentation.is_touch(), |checkbox| checkbox.min_h(rems(2.75))).on_click(cx.listener(|editor, checked, _, cx| { editor.preserve_text_on_connect = *checked; cx.notify(); })));
            }
        }
        if self.kind == ColumnKind::Dependency {
            let hint = "Choose predecessors from this board. Dates are scheduled manually.";
            body = body.child(
                div()
                    .id("column-dependency-hint")
                    .test_support()
                    .aria_label(hint)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .whitespace_normal()
                    .child(hint),
            );
        }
        if self.kind == ColumnKind::Status && !self.status_completion().is_empty() {
            let legend = "Labels that count as done";
            body = body.child(
                div()
                    .id("status-completion-labels")
                    .role(Role::Group)
                    .aria_label(legend)
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .p_3()
                    .child(legend)
                    .child(
                        div().flex().flex_wrap().gap_2().children(
                            self.status_completion()
                                .iter()
                                .filter(|label| label.state == 0)
                                .map(|label| {
                                    let baseline = label.is_done;
                                    let label_key = label.key.clone();
                                    Checkbox::new(key(format!("status-completion-{}", label.key)))
                                        .label(if label.label.is_empty() {
                                            "Empty".into()
                                        } else {
                                            label.label.clone()
                                        })
                                        .checked(
                                            self.status_completion_edits
                                                .get(&label.key)
                                                .copied()
                                                .unwrap_or(baseline),
                                        )
                                        .disabled(busy)
                                        .when(self.presentation.is_touch(), |checkbox| {
                                            checkbox.min_h(rems(2.75))
                                        })
                                        .on_change(cx.listener(move |editor, checked, _, cx| {
                                            if editor.interaction_busy(cx) {
                                                return;
                                            }
                                            if *checked == baseline {
                                                editor.status_completion_edits.remove(&label_key);
                                            } else {
                                                editor
                                                    .status_completion_edits
                                                    .insert(label_key.clone(), *checked);
                                            }
                                            cx.notify();
                                        }))
                                }),
                        ),
                    ),
            );
        }
        if self.kind == ColumnKind::Status
            && !self.editing
            && self.label_drafts.iter().any(|row| row.state == 0)
        {
            // The product's creation form lists the labels above the editable
            // rows so a new Status column can choose its completed labels too.
            let legend = "Labels that count as done";
            body = body.child(
                div()
                    .id("status-completion-labels")
                    .role(Role::Group)
                    .aria_label(legend)
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .p_3()
                    .child(legend)
                    .child(
                        div().flex().flex_wrap().gap_2().children(
                            self.label_drafts
                                .iter()
                                .enumerate()
                                .filter(|(_, row)| row.state == 0)
                                .map(|(index, row)| {
                                    let name = row.name.read(cx).value().to_string();
                                    let label: SharedString = if name.is_empty() {
                                        "Empty".into()
                                    } else {
                                        name.into()
                                    };
                                    Checkbox::new(key(format!("status-completion-draft-{index}")))
                                        .label(label)
                                        .checked(row.is_done)
                                        .disabled(busy)
                                        .when(self.presentation.is_touch(), |checkbox| {
                                            checkbox.min_h(rems(2.75))
                                        })
                                        .on_change(cx.listener(move |editor, checked, _, cx| {
                                            if editor.interaction_busy(cx) {
                                                return;
                                            }
                                            if let Some(row) = editor.label_drafts.get_mut(index) {
                                                row.is_done = *checked;
                                            }
                                            cx.notify();
                                        }))
                                }),
                        ),
                    ),
            );
        }
        if self.kind == ColumnKind::Status && self.labels.is_some() {
            let labels = self.labels_content(w, cx);
            body = body.child(labels);
        }
        if !self.editing && matches!(self.kind, ColumnKind::Status | ColumnKind::Dropdown) {
            body = body.child(self.label_rows(busy, cx));
        }
        let feedback = self.error.as_ref().map(|error| {
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_2()
                .px(if compact { rems(1.) } else { rems(1.5) })
                .pt_3()
                .child(
                    div()
                        .id("column-save-error")
                        .test_support()
                        .aria_label(error.clone())
                        .role(Role::Alert)
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                )
                .when(
                    !matches!(
                        self.kind,
                        ColumnKind::ProgressTracking | ColumnKind::Formula | ColumnKind::Mirror
                    ) || self.uncertain,
                    |feedback| {
                        feedback.child(
                            Button::new("column-review")
                                .label("Review latest board")
                                .disabled(busy)
                                .on_click(cx.listener(|editor, _, w, cx| editor.review(w, cx))),
                        )
                    },
                )
        });
        if let Some(latest) = &self.latest {
            let incompatible = latest
                .columns
                .iter()
                .find(|column| column.id == self.id)
                .is_some_and(|column| !self.review_kind_compatible(column.kind));
            body=body.child(div().id("column-latest").flex().flex_col().gap_2()
                .child(format!("Latest board revision: {}. Review the accepted names below before applying your retained draft.",latest.board_revision))
                .child(latest.columns.iter().map(|column|column.title.as_str()).collect::<Vec<_>>().join(" · "))
                .children(latest.columns.iter().find(|column|column.id==self.id).map(|column| {
                    let mut accepted = format!("Accepted column: {} · {} · Width {} pixels · Revision {}", column.title, kind_name(column.kind), column.width, column.revision);
                    if let Some(button) = &column.button {
                        accepted.push_str(&format!(" · Button text: {} · Color: {}", button.text, button.color));
                    }
                    if let Some(settings) = &column.auto_number {
                        accepted.push_str(&format!(" · {} · {} · Prefix: {:?}", AUTO_NUMBER_SCOPE[usize::from(settings.across_board)], AUTO_NUMBER_ORDER[usize::from(settings.descending)], settings.prefix));
                    }
                    if let Some(settings) = &column.formula {
                        accepted.push_str(&format!(" · {} · Expression: {}", formula::scope_label(&settings.scope), settings.expression));
                    }
                    if column.kind == ColumnKind::Status {
                        let names = column.status_completion.iter().filter(|label| label.is_done)
                            .map(|label| if label.label.is_empty() { "Empty" } else { &label.label })
                            .collect::<Vec<_>>();
                        let shown = if names.is_empty() { "None".into() } else { names.join(", ") };
                        accepted.push_str(&format!(" · Labels that count as done: {shown}"));
                    }
                    accepted
                }))
                .child(
                    Button::new("column-use-revision")
                        .label("Keep my draft and use this revision")
                        .disabled(busy || incompatible)
                        .on_click(cx.listener(|editor, _, w, cx| {
                            if editor.latest.as_ref().is_some_and(|read| {
                                read.columns.iter().any(|column| {
                                    column.id == editor.id
                                        && !editor.review_kind_compatible(column.kind)
                                })
                            }) {
                                return;
                            }
                            if let Some(read) = editor.latest.take() {
                                editor.column_revision = read
                                    .columns
                                    .iter()
                                    .find(|column| column.id == editor.id)
                                    .map_or(0, |column| column.revision);
                                if editor.kind == ColumnKind::Formula {
                                    editor.formula.refresh_references(&read, editor.id, w, cx);
                                }
                                if editor.kind == ColumnKind::Mirror
                                    && let Some(draft) = &mut editor.mirror
                                {
                                    draft.refresh_connections(&read, w, cx);
                                    draft.load(editor.binding.clone(), editor.board, w, cx);
                                }
                                editor.snapshot = read;
                                editor.uncertain = false;
                                editor.error = None;
                                cx.notify();
                            }
                        })),
                ));
        }
        div()
            .id("column-form-content")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .min_h_0()
            .max_h(w.viewport_size().height - w.rem_size() * 9.)
            .children(feedback)
            .child(
                body.flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id("column-form-scroll"),
            )
            .child(
                div()
                    .id("column-form-actions")
                    .test_support()
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .gap_3()
                    .p(if compact { rems(0.75) } else { rems(1.5) })
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("column-cancel")
                            .label("Cancel")
                            .disabled(busy)
                            .on_click(cx.listener(|editor, _, w, cx| editor.cancel(w, cx))),
                    )
                    .child(
                        Button::new("column-create")
                            .label(if self.editing {
                                "Save column"
                            } else {
                                "Add column"
                            })
                            .primary()
                            .disabled(
                                busy || self.uncertain
                                    || self.name.read(cx).value().trim().is_empty(),
                            )
                            .on_click(cx.listener(|editor, _, w, cx| editor.save(w, cx))),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
pub(super) mod tests {
    use super::*;
    use gpui_kit::{
        TestAppContext,
        test::{TestEventExt, TestWindowExt},
    };
    pub(in crate::groups) fn snapshot(width: i64) -> ColumnTable {
        ColumnTable {
            user_presentation: boardcraft_client::UserPresentation::default(),
            actor_id: Uuid::from_u128(700),
            board_revision: 7,
            can_manage: true,
            columns: vec![
                BoardColumn {
                    legacy_field: None,
                    is_imported_connection: false,
                    id: Uuid::from_u128(500),
                    title: "Status".into(),
                    kind: ColumnKind::Status,
                    position: 0,
                    width: 160,
                    revision: 1,
                    labels: Vec::new(),
                    connection_config: None,
                    connected_boards: Vec::new(),
                    button: None,
                    auto_number: None,
                    extraction: None,
                    progress_tracking: None,
                    formula: None,
                    mirror: None,
                    status_completion: Vec::new(),
                },
                BoardColumn {
                    legacy_field: None,
                    is_imported_connection: false,
                    id: Uuid::from_u128(501),
                    title: "Notes".into(),
                    kind: ColumnKind::Text,
                    position: 1,
                    width,
                    revision: 1,
                    labels: Vec::new(),
                    connection_config: None,
                    connected_boards: Vec::new(),
                    button: None,
                    auto_number: None,
                    extraction: None,
                    progress_tracking: None,
                    formula: None,
                    mirror: None,
                    status_completion: Vec::new(),
                },
            ],
            cells: [59, 61]
                .into_iter()
                .map(|id| boardcraft_client::TypedCell {
                    column_id: Uuid::from_u128(501),
                    item_id: Uuid::from_u128(id),
                    revision: 1,
                    value: CellValue::Text(None),
                })
                .collect(),
            hidden_columns: Vec::new(),
        }
    }
    pub(in crate::groups) fn number_snapshot(width: i64) -> ColumnTable {
        let mut read = snapshot(width);
        read.columns[1].kind = ColumnKind::Number;
        read.columns[1].title = "Numbers".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Number(None);
        }
        read
    }
    #[gpui_kit::test]
    fn hour_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-hour-column").is_none());
            w.input("hour", cx);
            assert_eq!(w.find("hour-column-section").label(), Some("More columns"));
            w.click("choose-hour-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Hour"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Hour · Change type")
            );
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Custom", cx);
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("hour", cx);
            w.click("choose-hour-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Hour"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Hour;
            read.columns[1].title = "Hour".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Hour(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{w.render_frame(cx);assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("Hour for Ink: Empty"));}).unwrap();
    }
    #[gpui_kit::test]
    fn phone_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-phone-column").is_none());
            w.input("phone", cx);
            assert_eq!(w.find("phone-column-section").label(), Some("More columns"));
            w.click("choose-phone-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Phone"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Phone · Change type")
            );
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Custom", cx);
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("phone", cx);
            w.click("choose-phone-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Phone"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Phone;
            read.columns[1].title = "Phone".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Phone(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_,w,cx| {
            w.render_frame(cx);
            assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());
            assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("Edit Phone for Ink: Empty"));
        }).unwrap();
    }
    #[gpui_kit::test]
    fn email_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-email-column").is_none());
            w.input("email", cx);
            assert_eq!(w.find("email-column-section").label(), Some("More columns"));
            w.click("choose-email-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Email"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Email · Change type")
            );
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Custom", cx);
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("email", cx);
            assert_eq!(w.find("email-column-section").label(), Some("More columns"));
            w.click("choose-email-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Email"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Email;
            read.columns[1].title = "Email".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Email(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{w.render_frame(cx);assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("Edit Email for Ink: Empty"));}).unwrap();
    }
    #[gpui_kit::test]
    fn country_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-country-column").is_none());
            w.input("country", cx);
            assert_eq!(
                w.find("country-column-section").label(),
                Some("More columns")
            );
            w.click("choose-country-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Country"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Country · Change type")
            );
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Custom", cx);
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("country", cx);
            assert_eq!(
                w.find("country-column-section").label(),
                Some("More columns")
            );
            w.click("choose-country-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Country"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Country;
            read.columns[1].title = "Country".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Country(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{w.render_frame(cx);assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("Country for Ink: Empty"));}).unwrap();
    }
    #[gpui_kit::test]
    fn location_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-location-column").is_none());
            w.input("location", cx);
            assert_eq!(
                w.find("location-column-section").label(),
                Some("More columns")
            );
            w.click("choose-location-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Location"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Location · Change type")
            );
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Location;
            read.columns[1].title = "Location".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Location(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{w.render_frame(cx);assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("Location for Ink: Empty"));}).unwrap();
    }
    #[gpui_kit::test]
    fn timeline_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-timeline-column").is_none());
            w.input("timeline", cx);
            assert_eq!(
                w.find("timeline-column-section").label(),
                Some("More columns")
            );
            w.click("choose-timeline-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Timeline"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Timeline · Change type")
            );
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Timeline;
            read.columns[1].title = "Timeline".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Timeline(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{w.render_frame(cx);assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("Timeline for Ink: Empty"));}).unwrap();
    }
    #[gpui_kit::test]
    fn world_clock_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-world-clock-column").is_none());
            w.input("world clock", cx);
            assert_eq!(
                w.find("world-clock-column-section").label(),
                Some("More columns")
            );
            w.click("choose-world-clock-column", cx);
            assert_eq!(w.find("column-name").value(), Some("World clock"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("World clock · Change type")
            );
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::WorldClock;
            read.columns[1].title = "World clock".into();
            for cell in &mut read.cells {
                cell.value = CellValue::WorldClock(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{w.render_frame(cx);assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("World clock for Ink: Empty"));}).unwrap();
    }
    #[gpui_kit::test]
    fn doc_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-doc-column").is_none());
            w.input("doc", cx);
            assert_eq!(w.find("doc-column-section").label(), Some("More columns"));
            w.click("choose-doc-column", cx);
            assert_eq!(w.find("column-name").value(), Some("monday Doc"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("monday Doc · Change type")
            );
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Doc;
            read.columns[1].title = "monday Doc".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Doc(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{w.render_frame(cx);assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("monday Doc for Ink: Untitled document"));}).unwrap();
    }
    #[gpui_kit::test]
    fn vote_column_defaults_search_group_and_zero_button(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-vote-column").is_none());
            w.input("vote", cx);
            assert_eq!(w.find("vote-column-section").label(), Some("More columns"));
            w.click("choose-vote-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Vote"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Vote · Change type")
            );
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Vote;
            read.columns[1].title = "Vote".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Vote(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let button = w.find("cell-vote-00000000-0000-0000-0000-00000000003b-00000000-0000-0000-0000-0000000001f5");
            assert_eq!(button.label(), Some("Vote for Ink, 0 votes"));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn item_id_column_is_read_only_and_shows_the_item_identity(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-item-id-column").is_none());
            w.input("item id", cx);
            assert_eq!(
                w.find("item-id-column-section").label(),
                Some("More columns")
            );
            w.click("choose-item-id-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Item ID"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Item ID · Change type")
            );
            w.click("column-cancel", cx);
            let item = "00000000-0000-0000-0000-00000000003b";
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::ItemId;
            read.columns[1].title = "Item ID".into();
            read.cells[0].value = CellValue::ItemId(item.into());
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),
                Some("Item ID for Ink: 00000000-0000-0000-0000-00000000003b")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn audit_columns_are_read_only_and_show_the_actor_and_local_timestamp(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        let cell = format!("text-cell-{}-{}", Uuid::from_u128(501), Uuid::from_u128(59));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("creation log", cx);
            w.click("choose-creation-log-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Creation log"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::CreationLog;
            read.columns[1].title = "Creation log".into();
            read.cells[0].value = CellValue::CreationLog(boardcraft_client::ItemAuditStamp {
                actor_id: Some(read.actor_id),
                actor_name: "Review Team".into(),
                at: "2026-11-30T00:15:00.000000Z".into(),
                local_date: "2026-11-30".into(),
                local_time: "10:15".into(),
            });
            read.cells.truncate(1);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(cell.clone()).label(),
                Some("Creation log for Ink: Review Team · 30 November, 2026 at 10:15")
            );
            assert_eq!(w.find(cell.clone()).role(), Some(Role::Cell));
            w.double_click(cell, cx);
            assert!(
                table
                    .read(cx)
                    .columns
                    .text
                    .values()
                    .all(|entry| !entry.read(cx).is_editing())
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn accepted_rename_refreshes_only_its_last_updated_cell_in_a_paged_board(
        cx: &mut TestAppContext,
    ) {
        use boardcraft_client::{ItemAuditStamp, SavedItem};

        let (window, table) = visit(cx);
        let item = Uuid::from_u128(61);
        let note = Uuid::from_u128(501);
        let audit = Uuid::from_u128(502);
        let cell_id = format!("text-cell-{audit}-{item}");
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":1},
            {"id":"g-b","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":1}
        ])).unwrap();
        let structure = MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
        let mut read = snapshot(160);
        let mut definition = read.columns[1].clone();
        definition.id = audit;
        definition.kind = ColumnKind::LastUpdated;
        definition.title = "Last updated".into();
        definition.position = 2;
        read.columns.push(definition);
        read.cells[1].value = CellValue::Text(Some("Keep this accepted note".into()));
        read.cells.push(TypedCell {
            column_id: audit,
            item_id: item,
            revision: 1,
            value: CellValue::LastUpdated(ItemAuditStamp {
                actor_id: Some(read.actor_id),
                actor_name: "Original actor".into(),
                at: "2026-11-30T00:15:00Z".into(),
                local_date: "2026-11-30".into(),
                local_time: "10:15".into(),
            }),
        });
        let first_window = TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: vec![
                SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: Uuid::from_u128(59),
                    revision: 1,
                    title: "Ink".into(),
                    update_count: 0,
                },
                SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: item,
                    revision: 1,
                    title: "Sketch".into(),
                    update_count: 0,
                },
            ],
            columns: read.clone(),
            status: None,
        };
        let latest_window = TableWindow {
            offset: 1,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: vec![SavedItem {
                group_id: None,
                parent_item_id: None,
                id: item,
                revision: 2,
                title: "Revised Sketch".into(),
                update_count: 0,
            }],
            columns: ColumnTable {
                cells: vec![
                    TypedCell {
                        column_id: audit,
                        item_id: item,
                        revision: 2,
                        value: CellValue::LastUpdated(ItemAuditStamp {
                            actor_id: Some(read.actor_id),
                            actor_name: "Rename actor".into(),
                            at: "2026-12-01T00:19:00Z".into(),
                            local_date: "2026-12-01".into(),
                            local_time: "10:19".into(),
                        }),
                    },
                    TypedCell {
                        column_id: note,
                        item_id: item,
                        revision: 2,
                        value: CellValue::Text(Some("Do not import this note".into())),
                    },
                ],
                ..read.clone()
            },
            status: None,
        };
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.read = structure;
                read.cells.clear();
                table.set_column_structure(read, None, w, cx);
                table.complete_window_in_test(first_window, w, cx);
                table.binding = session::Session::with_item_audit_window_for_tests(latest_window);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(cell_id.clone()).label(),
                Some("Last updated for Sketch: Original actor · 30 November, 2026 at 10:15")
            );
            w.click("add-input-g-a", cx);
            w.input("Retained entry draft", cx);
            w.double_click(format!("item-{item}"), cx);
            w.press("secondary-a", cx);
            w.input("Revised Sketch", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(cell_id).label(),
                Some("Last updated for Revised Sketch: Rename actor · 1 December, 2026 at 10:19")
            );
            assert_eq!(
                w.find("add-input-g-a").value(),
                Some("Retained entry draft")
            );
            let table = table.read(cx);
            assert!(table.read.is_structure());
            assert_eq!(
                table.accepted_value(note, item).unwrap().value,
                CellValue::Text(Some("Keep this accepted note".into()))
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn projected_text_retry_confirms_only_its_row_and_keeps_the_board(cx: &mut TestAppContext) {
        use boardcraft_client::SavedItem;

        let (window, table) = super::super::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let [sibling, item, notes, old_stamp, new_stamp] =
            [59, 61, 501, 4010, 4011].map(Uuid::from_u128);
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":1},
            {"id":"g-b","name":"Later","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":601}
        ]))
        .unwrap();
        let layout = MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
        let rows = [(sibling, "Ink"), (item, "Sketch")].map(|(id, title)| SavedItem {
            group_id: None,
            parent_item_id: None,
            id,
            title: title.into(),
            revision: 1,
            update_count: 0,
        });
        let columns = snapshot(160);
        let initial = TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 1,
            search_revision: Some(old_stamp),
            items: rows.to_vec(),
            columns: columns.clone(),
            status: None,
        };
        let confirmed = TypedCell {
            column_id: notes,
            item_id: item,
            revision: 2,
            value: CellValue::Text(Some("Retained note".into())),
        };
        let recovery = TableWindow {
            offset: 1,
            search_revision: Some(new_stamp),
            items: vec![SavedItem {
                group_id: None,
                parent_item_id: None,
                revision: 2,
                ..rows[1].clone()
            }],
            columns: ColumnTable {
                cells: vec![confirmed.clone()],
                ..columns.clone()
            },
            ..initial.clone()
        };
        let retry = format!("text-retry-{notes}-{item}");
        let failure = format!("text-failure-{notes}-{item}");
        cx.update_window(window, |_, w, cx| {
            w.activate_window();
            table.update(cx, |table, cx| {
                table.result_search = "e".into();
                table.binding = session::Session::unavailable();
                table.read = layout.clone().with_search_revision(Some(old_stamp));
                table.set_column_structure(
                    ColumnTable {
                        cells: Vec::new(),
                        ..columns
                    },
                    None,
                    w,
                    cx,
                );
                table.complete_window_in_test(initial, w, cx);
            });
            w.render_frame(cx);
            w.click(format!("check-{sibling}"), cx);
            w.click("add-input-g-a", cx);
            w.input("Retained entry draft", cx);
            w.click(format!("text-cell-{notes}-{item}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.input("Retained note", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(w.find(failure.clone()).visible());
            assert_eq!(
                board.accepted_value(notes, item).unwrap().value,
                CellValue::Text(None)
            );
            assert_eq!(board.read.search_revision(), Some(old_stamp));
            assert!(!board.reconcile);
            w.click(retry.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("cell-retry-read-error").visible());
            assert!(w.find(failure.clone()).visible());
            table.update(cx, |table, _| {
                table.binding = session::Session::with_search_window_for_tests(
                    "e",
                    layout.with_search_revision(Some(new_stamp)),
                    recovery.columns.clone(),
                    recovery,
                );
            });
            w.click(retry, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(w.try_find(failure).is_none());
            assert_eq!(board.accepted_value(notes, item), Some(&confirmed));
            assert_eq!(board.read.search_revision(), Some(new_stamp));
            assert_eq!(board.loaded_item(0), Some(sibling));
            assert_eq!(board.loaded_item(1), Some(item));
            assert!(board.selection.contains(&sibling));
            assert_eq!(
                w.find("add-input-g-a").value(),
                Some("Retained entry draft")
            );
            assert!(!board.reconcile);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn projected_text_save_updates_its_audit_cell_and_keeps_paging(cx: &mut TestAppContext) {
        use boardcraft_client::{ItemAuditStamp, SavedItem};

        let (window, table) = super::super::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let [other, item, notes, audit] = [59, 61, 501, 502].map(Uuid::from_u128);
        let old_projection = Uuid::from_u128(4000);
        let new_projection = Uuid::from_u128(4001);
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":1},
            {"id":"g-b","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":50}
        ]))
        .unwrap();
        let layout = MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
        let mut columns = snapshot(160);
        columns.columns.push(BoardColumn {
            legacy_field: None,
            is_imported_connection: false,
            id: audit,
            kind: ColumnKind::LastUpdated,
            title: "Last updated".into(),
            position: 2,
            ..columns.columns[1].clone()
        });
        let audit_cell = |revision, actor: &str| TypedCell {
            column_id: audit,
            item_id: item,
            revision,
            value: CellValue::LastUpdated(ItemAuditStamp {
                actor_id: Some(columns.actor_id),
                actor_name: actor.into(),
                at: "2026-12-01T00:19:00Z".into(),
                local_date: "2026-12-01".into(),
                local_time: "10:19".into(),
            }),
        };
        columns.cells.push(audit_cell(1, "Original actor"));
        let sketch = SavedItem {
            group_id: None,
            parent_item_id: None,
            id: item,
            title: "Sketch".into(),
            revision: 1,
            update_count: 0,
        };
        let first = TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 1,
            search_revision: Some(old_projection),
            items: std::iter::once(SavedItem {
                group_id: None,
                parent_item_id: None,
                id: other,
                title: "Paper".into(),
                revision: 1,
                update_count: 0,
            })
            .chain(std::iter::once(sketch.clone()))
            .chain((100..146).map(|id| SavedItem {
                group_id: None,
                parent_item_id: None,
                id: Uuid::from_u128(id),
                title: format!("Existing row {id}"),
                revision: 1,
                update_count: 0,
            }))
            .collect(),
            columns: columns.clone(),
            status: None,
        };
        let saved = TypedCell {
            column_id: notes,
            item_id: item,
            revision: 2,
            value: CellValue::Text(Some("Saved notes".into())),
        };
        let changed = TableWindow {
            offset: 1,
            search_revision: Some(new_projection),
            items: vec![SavedItem {
                group_id: None,
                parent_item_id: None,
                revision: 2,
                ..sketch
            }],
            columns: ColumnTable {
                cells: vec![saved.clone(), audit_cell(2, "Text editor")],
                ..columns.clone()
            },
            ..first.clone()
        };
        let later = TableWindow {
            offset: 48,
            search_revision: Some(new_projection),
            items: (146..149)
                .map(|id| SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: Uuid::from_u128(id),
                    title: format!("Later match {id}"),
                    revision: 1,
                    update_count: 0,
                })
                .collect(),
            columns: ColumnTable {
                cells: Vec::new(),
                ..columns.clone()
            },
            ..first.clone()
        };
        let notes_cell = format!("text-cell-{notes}-{item}");
        let notes_input = format!("text-input-{notes}-{item}");
        let audit_label = format!("text-cell-{audit}-{item}");
        cx.update_window(window, |_, w, cx| {
            w.activate_window();
            table.update(cx, |table, cx| {
                table.result_search = "e".into();
                table.binding = session::Session::with_search_window_and_cell_save_for_tests(
                    "e",
                    layout.clone().with_search_revision(Some(new_projection)),
                    changed,
                    later,
                    saved.clone(),
                );
                table.read = layout.clone().with_search_revision(Some(old_projection));
                columns.cells.clear();
                table.set_column_structure(columns, None, w, cx);
                table.complete_window_in_test(first, w, cx);
            });
            w.render_frame(cx);
            assert!(
                w.find(audit_label.clone())
                    .label()
                    .unwrap()
                    .contains("Original actor")
            );
            w.click("add-input-g-a", cx);
            w.input("Retained entry draft", cx);
            w.click(notes_cell, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(notes_input.clone()).focused(), Some(true));
            w.input("Saved notes", cx);
            assert_eq!(w.find(notes_input).value(), Some("Saved notes"));
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert_eq!(board.accepted_value(notes, item), Some(&saved));
            assert_eq!(board.read.search_revision(), Some(new_projection));
            assert!(w.find(audit_label).label().unwrap().contains("Text editor"));
            assert_eq!(
                w.find("add-input-g-a").value(),
                Some("Retained entry draft")
            );
            assert_eq!(board.loaded_item(1), Some(item));
            assert_eq!(board.loaded_item(48), Some(Uuid::from_u128(146)));
            let extent = table.read(cx).scroll.max_offset().y;
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), -extent)),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let board = table.read(cx);
            assert_eq!(board.loaded_item(48), Some(Uuid::from_u128(146)));
            assert!(!board.row_windows.load_failed());
        });
    }

    fn check_projected_text_automation_removal(cx: &mut TestAppContext, remaining: usize) {
        use boardcraft_client::SavedItem;
        use gpui_kit::{ScrollDelta, point, px};

        let (handle, table) =
            super::super::tests::visit_titles(cx, true, ["Selected sibling", "Edited row"]);
        let [sibling, item, next, notes, old_stamp, new_stamp] =
            [59, 61, 62, 501, 4010, 4011].map(Uuid::from_u128);
        let layout = |count, stamp| {
            let groups = serde_json::from_value(serde_json::json!([
                {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":1},
                {"id":"g-b","name":"Later","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":count}
            ]))
            .unwrap();
            MainTableRead::from_structure_response(groups, 7, 1, true, true)
                .unwrap()
                .with_search_revision(Some(stamp))
        };
        let row = |id, title: &str| SavedItem {
            group_id: None,
            parent_item_id: None,
            id,
            title: title.into(),
            revision: 1,
            update_count: 0,
        };
        let edited = row(item, "Edited row");
        let following: Vec<_> = (remaining > 0)
            .then(|| row(next, "Next row"))
            .into_iter()
            .collect();
        let columns = snapshot(800);
        let before = TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 1,
            search_revision: Some(old_stamp),
            items: [row(sibling, "Selected sibling"), edited.clone()]
                .into_iter()
                .chain(following.clone())
                .collect(),
            columns: columns.clone(),
            status: None,
        };
        let shifted = TableWindow {
            offset: 1,
            search_revision: Some(new_stamp),
            items: following,
            columns: ColumnTable {
                cells: Vec::new(),
                ..columns.clone()
            },
            ..before.clone()
        };
        let absent = TableWindow {
            offset: 0,
            items: Vec::new(),
            ..shifted.clone()
        };
        let saved = TypedCell {
            column_id: notes,
            item_id: item,
            revision: 3,
            value: CellValue::Text(Some("Run automation".into())),
        };
        let filters = ViewFilters {
            status_values: vec!["stuck".into()],
            ..ViewFilters::default()
        };
        let original = cx
            .update_window(handle, |_, w, cx| {
                w.activate_window();
                table.update(cx, |board, cx| {
                    board.read = layout(remaining + 1, old_stamp);
                    board.result_search = "e".into();
                    board.view_filters = filters.clone();
                    board.binding = session::Session::with_projected_text_removal_for_tests(
                        "e",
                        filters,
                        layout(remaining, new_stamp),
                        shifted,
                        absent,
                        SavedItem {
                            group_id: None,
                            parent_item_id: None,
                            revision: saved.revision,
                            ..edited
                        },
                        saved.clone(),
                    );
                    board.set_column_structure(
                        ColumnTable {
                            cells: Vec::new(),
                            ..columns
                        },
                        None,
                        w,
                        cx,
                    );
                    board.complete_window_in_test(before, w, cx);
                });
                w.render_frame(cx);
                w.click(format!("check-{sibling}"), cx);
                w.click("add-input-g-a", cx);
                w.input("Keep this draft", cx);
                w.scroll(
                    "content-scroll",
                    ScrollDelta::Pixels(point(px(-24.), px(-20.))),
                    cx,
                );
                w.render_frame(cx);
                let board = table.read(cx);
                let retained = (board.rows[&sibling].entity_id(), board.scroll.offset());
                // The centre of this wide cell can land on the vertical scrollbar.
                let bounds = w.find(format!("text-cell-{notes}-{item}")).bounds();
                let inside = point(bounds.left() + px(12.), bounds.center().y);
                w.pointer_down(inside, gpui_kit::MouseButton::Left, cx);
                w.pointer_up(inside, gpui_kit::MouseButton::Left, cx);
                retained
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("text-input-{notes}-{item}")).focused(),
                Some(true)
            );
            w.input("Run automation", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert_eq!(board.accepted_value(notes, item), Some(&saved));
            assert_eq!(board.read.search_revision(), Some(new_stamp));
            assert_eq!(board.match_count(cx), remaining + 1);
            assert_eq!(board.loaded_item(0), Some(sibling));
            assert_eq!(board.loaded_item(1), (remaining > 0).then_some(next));
            assert_eq!(board.rows[&sibling].entity_id(), original.0);
            assert_eq!(board.scroll.offset(), original.1);
            assert_eq!(board.selection, [sibling]);
            assert_eq!(w.find("add-input-g-a").value(), Some("Keep this draft"));
            assert!(w.try_find(format!("row-{item}")).is_none());
            assert!(!board.reconcile);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn projected_text_automation_removes_one_row_and_leaves_its_sibling(cx: &mut TestAppContext) {
        check_projected_text_automation_removal(cx, 504);
    }

    #[gpui_kit::test]
    fn projected_text_automation_can_remove_the_last_match(cx: &mut TestAppContext) {
        check_projected_text_automation_removal(cx, 0);
    }

    #[gpui_kit::test]
    fn archived_root_restores_in_its_original_group_with_fresh_audit_and_retained_draft(
        cx: &mut TestAppContext,
    ) {
        use boardcraft_client::ItemAuditStamp;

        let (window, table) = visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let item = Uuid::from_u128(61);
        let audit = Uuid::from_u128(501);
        let cell = format!("text-cell-{audit}-{item}");
        let table_after = |board_revision, restored| {
            let sketches = if restored {
                vec![serde_json::json!({"id":item,"revision":3,"title":"Sketch"})]
            } else {
                Vec::new()
            };
            let groups = serde_json::from_value(serde_json::json!([
                {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[
                    {"id":Uuid::from_u128(59),"revision":1,"title":"Ink"}]},
                {"id":"g-b","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":sketches}
            ])).unwrap();
            MainTableRead::from_response(groups, board_revision, 1, true, true).unwrap()
        };
        let inventory_after = |board_revision, restored| {
            let archived = if restored {
                Vec::new()
            } else {
                vec![
                    serde_json::json!({"id":item,"title":"Sketch","group_name":"Work","revision":2,
                    "state":1,"effective_state":1,"restorable":true,"group_active":true}),
                ]
            };
            serde_json::from_value::<ArchiveRead>(serde_json::json!({
                "board_revision":board_revision,"can_manage":true,"total":archived.len(),
                "has_more":false,"items":archived,"groups":[],"next_group_offset":null
            }))
            .unwrap()
            .checked(false, None)
            .unwrap()
        };
        let mut read = snapshot(160);
        read.columns[1].kind = ColumnKind::LastUpdated;
        read.columns[1].title = "Last updated".into();
        read.cells.remove(0);
        let stamp = |actor: &str, date: &str| {
            CellValue::LastUpdated(ItemAuditStamp {
                actor_id: Some(read.actor_id),
                actor_name: actor.into(),
                at: format!("{date}T00:15:00Z"),
                local_date: date.into(),
                local_time: "10:15".into(),
            })
        };
        read.cells[0].value = stamp("Original actor", "2026-11-30");
        let mut archive_columns = read.clone();
        archive_columns.board_revision = 8;
        archive_columns.cells.clear();
        let mut restored_columns = read.clone();
        restored_columns.board_revision = 9;
        restored_columns.cells[0].value = stamp("Restore actor", "2026-12-01");
        restored_columns.cells[0].revision = 3;

        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(read, w, cx);
                table.binding = session::Session::with_root_audit_for_tests(
                    table_after(8, false),
                    archive_columns,
                    item,
                    true,
                    inventory_after(8, false),
                );
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(cell.clone()).label(),
                Some("Last updated for Sketch: Original actor · 30 November, 2026 at 10:15")
            );
            w.click("add-input-g-a", cx);
            w.input("Retained entry draft", cx);
            table.update(cx, |table, cx| {
                table.open_editor(Kind::ArchiveRoot(item), w, cx)
            });
            w.render_frame(cx);
            w.click("confirm", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find(cell.clone()).is_none());
            assert!(table.read(cx).read.groups()[1].items().is_empty());
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_recovery_restore_for_tests(
                    table_after(9, true),
                    restored_columns,
                    item,
                    inventory_after(8, false),
                    inventory_after(9, true),
                    None,
                );
                table.open_archived_content(w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("recovery-search").focused(), Some(true));
            assert!(w.find("add-input-g-a").visible());
            w.input("  Sketch  ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(250));
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let restore = format!("restore-{item}");
            assert_eq!(w.find(restore.clone()).label(), Some("Restore item"));
            w.click(restore, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let model = table.read(cx);
            assert!(!model.pending && !model.reconcile);
            assert_eq!(model.read.groups()[1].id(), "g-b");
            assert_eq!(model.read.groups()[1].items()[0].id, item);
            w.render_frame(cx);
            assert_eq!(w.find("recovery-search").value(), Some("  Sketch  "));
            assert_eq!(
                w.find("recovery-empty").label(),
                Some("No archived items match this search.")
            );
            // Production mount starts this read; the test mount suppresses automatic I/O.
            table.update(cx, |table, cx| table.load_columns(w, cx));
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(cell).label(),
                Some("Last updated for Sketch: Restore actor · 1 December, 2026 at 10:15")
            );
            assert_eq!(
                w.find("add-input-g-a").value(),
                Some("Retained entry draft")
            );
            assert_eq!(
                table.read(cx).accepted_value(audit, item).unwrap().revision,
                3
            );
            assert!(table.read(cx).recovery.is_none());
            table.update(cx, |table, cx| table.open_archived_content(w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("recovery-search").focused(), Some(true));
            assert_eq!(
                w.find("recovery-empty").label(),
                Some("No archived items on this board.")
            );
            w.click("close", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).recovery.is_none());
            assert!(w.try_find("recovery-search").is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn same_board_moves_refresh_the_visible_audit_value_and_retain_the_entry_draft(
        cx: &mut TestAppContext,
    ) {
        use boardcraft_client::ItemAuditStamp;

        let item = Uuid::from_u128(61);
        let audit = Uuid::from_u128(501);
        let target = "g-a";
        let cell = format!("text-cell-{audit}-{item}");
        let (window, table) = visit(cx);
        let groups = serde_json::from_value(serde_json::json!([
            {"id":target,"name":"Work","colour":"#443322","revision":2,"collapsed":false,"items":[
                {"id":Uuid::from_u128(59),"revision":1,"title":"Ink"},
                {"id":item,"revision":2,"title":"Sketch"}]},
            {"id":"g-b","name":"Work","colour":"#443322","revision":2,"collapsed":false,"items":[]}
        ]))
        .unwrap();
        let moved = MainTableRead::from_response(groups, 8, 1, true, true).unwrap();
        let mut read = snapshot(160);
        read.columns[1].kind = ColumnKind::LastUpdated;
        read.columns[1].title = "Last updated".into();
        read.cells.remove(0);
        let stamp = |actor: &str, date: &str| {
            CellValue::LastUpdated(ItemAuditStamp {
                actor_id: Some(read.actor_id),
                actor_name: actor.into(),
                at: format!("{date}T00:15:00Z"),
                local_date: date.into(),
                local_time: "10:15".into(),
            })
        };
        read.cells[0].value = stamp("Original actor", "2026-11-30");
        let mut latest = read.clone();
        latest.board_revision = 8;
        latest.cells[0].revision = 2;
        latest.cells[0].value = stamp("Move actor", "2026-12-01");
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(read, w, cx);
                table.binding =
                    session::Session::with_same_board_move_for_tests(moved, latest, item, target);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(cell.clone()).label(),
                Some("Last updated for Sketch: Original actor · 30 November, 2026 at 10:15")
            );
            w.click("add-input-g-a", cx);
            w.input("Retained entry draft", cx);
            w.click(format!("check-{item}"), cx);
            w.click("move-selected", cx);
            w.render_frame(cx);
            assert_eq!(w.find("confirm").label(), Some("Confirm"));
            w.click("confirm", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let model = table.read(cx);
            assert!(model.editor.is_none() && !model.pending && !model.reconcile);
            assert_eq!(model.read.groups()[0].id(), target);
            assert_eq!(model.read.groups()[0].items()[1].id, item);
            assert!(model.read.groups()[1].items().is_empty());
            // Production mount starts this read; the test mount suppresses automatic I/O.
            table.update(cx, |table, cx| table.load_columns(w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(cell.clone()).label(),
                Some("Last updated for Sketch: Move actor · 1 December, 2026 at 10:15")
            );
            assert_eq!(
                w.find("add-input-g-a").value(),
                Some("Retained entry draft")
            );
            assert_eq!(
                table.read(cx).accepted_value(audit, item).unwrap().revision,
                2
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn progress_tracking_settings_retain_exact_weights_and_calculated_cells_are_read_only(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        let status = Uuid::from_u128(500);
        let priority = Uuid::from_u128(501);
        let tracker = Uuid::from_u128(502);
        let ink = Uuid::from_u128(59);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            let mut read = snapshot(160);
            read.columns[1].title = "Priority".into();
            read.columns[1].kind = ColumnKind::Status;
            read.cells.clear();
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("progress tracking", cx);
            w.click("choose-progress-tracking-column", cx);
            let first = format!("progress-weight-{status}");
            let second = format!("progress-weight-{priority}");
            assert_eq!(w.find(first.clone()).value(), Some("50"));
            assert_eq!(w.find(second.clone()).value(), Some("50"));
            w.click(first.clone(), cx);
            w.press("secondary-a", cx);
            w.input("62.5", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let first = format!("progress-weight-{status}");
            let second = format!("progress-weight-{priority}");
            assert_eq!(
                w.find("progress-weight-total").label(),
                Some("112.5% of 100%")
            );
            w.click("column-create", cx);
            assert!(
                w.find("column-save-error")
                    .label()
                    .unwrap()
                    .contains("weights totaling 100%")
            );
            assert_eq!(w.find(first).value(), Some("62.5"));
            w.click(second, cx);
            w.press("secondary-a", cx);
            w.input("37.5", cx);
            let editor = table.read(cx).columns.editor.as_ref().unwrap().read(cx);
            let settings = editor
                .progress
                .as_ref()
                .unwrap()
                .settings(&editor.snapshot, cx)
                .unwrap();
            assert_eq!(
                settings
                    .sources
                    .iter()
                    .map(|source| source.basis_points)
                    .collect::<Vec<_>>(),
                [6250, 3750]
            );
            w.click("progress-equal-weights", cx);
            assert_eq!(
                w.find(format!("progress-weight-{status}")).value(),
                Some("50")
            );
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].id = tracker;
            read.columns[1].title = "Progress tracking".into();
            read.columns[1].kind = ColumnKind::ProgressTracking;
            read.columns[1].progress_tracking = Some(settings);
            read.cells[0].column_id = tracker;
            read.cells[0].value = CellValue::ProgressTracking(6250);
            read.cells.truncate(1);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("progress-cell-{tracker}-{ink}")).role(),
                Some(Role::ProgressIndicator)
            );
            assert_eq!(
                w.find(format!("group-progress-g-a-{tracker}")).label(),
                Some("Progress tracking group progress")
            );
            assert_eq!(
                table.read(cx).accepted_value(tracker, ink).unwrap().value,
                CellValue::ProgressTracking(6250)
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn formula_column_settings_keep_scope_and_expression_after_validation(cx: &mut TestAppContext) {
        use boardcraft_client::{FormulaScope, FormulaSettings, FormulaValue};
        use gpui_kit::test::TestQueryExt;

        let (window, table) = visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(1100.), gpui_kit::px(950.)),
        );
        cx.update(|cx| cx.set_reduce_motion(true));
        let formula = Uuid::from_u128(502);
        let number = Uuid::from_u128(501);
        let item = Uuid::from_u128(59);
        let expression = format!("1 + {{{number}}}");
        let focus_expression = |w: &mut Window, cx: &mut App| {
            let point = w.find_by_label("Expression").bounds().center();
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
        };
        let expected = FormulaSettings {
            scope: FormulaScope::ParentItems,
            expression: expression.clone(),
        };
        let mut read = number_snapshot(160);
        let mut definition = read.columns[1].clone();
        definition.id = formula;
        definition.kind = ColumnKind::Formula;
        definition.title = "Formula".into();
        definition.position = 2;
        definition.formula = Some(FormulaSettings {
            scope: FormulaScope::AllItems,
            expression: "1".into(),
        });
        read.columns.push(definition);
        let mut accepted = read.clone();
        accepted.board_revision = 8;
        accepted.columns[2].revision = 2;
        accepted.columns[2].formula = Some(expected.clone());
        accepted.cells.push(TypedCell {
            column_id: formula,
            item_id: item,
            revision: 1,
            value: CellValue::Formula(FormulaValue {
                number_text: Some("2.00".into()),
                error: None,
                applicable: true,
            }),
        });
        let binding =
            session::Session::with_formula_column_for_tests(read.clone(), accepted, expected);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = binding;
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("formula", cx);
            w.click("choose-formula-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Formula"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(w.find("column-formula-scope").value(), Some("All items"));
            w.click("column-create", cx);
            assert_eq!(
                w.find("column-save-error").label(),
                Some("Enter a numeric formula of 1–2,000 characters.")
            );
            w.click("column-cancel", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.double_click(format!("column-title-g-a-{formula}"), cx);
            assert_eq!(
                w.find("column-existing-type").label(),
                Some("Column type: Formula")
            );
            assert!(w.try_find("column-type-Text").is_none());
            assert_eq!(w.find_by_label("Expression").value(), Some("1"));
            w.within("column-formula-scope").click("input", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("column-formula-scope").value(), Some("Parent items"));
            focus_expression(w, cx);
            w.press("secondary-a", cx);
            w.input("1 + wrong", cx);
            w.click("column-create", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("column-save-error").label(),
                Some("Test Formula syntax error.")
            );
            assert_eq!(w.find("column-formula-scope").value(), Some("Parent items"));
            assert_eq!(w.find_by_label("Expression").value(), Some("1 + wrong"));
            focus_expression(w, cx);
            assert_eq!(w.find_by_label("Expression").focused(), Some(true));
            w.press("secondary-a", cx);
            w.press("right", cx);
            for _ in 0..5 {
                w.press("shift-left", cx);
            }
            assert_eq!(
                table
                    .read(cx)
                    .columns
                    .editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .formula
                    .selected_range(cx),
                4..9
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.scroll(
                "column-form-content",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::Pixels::ZERO,
                    -w.viewport_size().height * 4.,
                )),
                cx,
            );
            w.within("column-formula-reference").click("input", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find_by_label("Expression").value(),
                Some(expression.as_str())
            );
            assert_eq!(w.find_by_label("Expression").focused(), Some(true));
            w.click("column-create", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).columns.editor.is_none());
            let result = w.find(format!("formula-cell-{formula}-{item}"));
            assert_eq!(result.label(), Some("Formula: 2.00"));
            assert_eq!(result.role(), Some(Role::Cell));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn formula_result_refreshes_after_number_write_without_clearing_entry_draft(
        cx: &mut TestAppContext,
    ) {
        use boardcraft_client::{FormulaValue, SavedItem};

        let (window, table) = visit(cx);
        let item = Uuid::from_u128(59);
        let number = Uuid::from_u128(501);
        let formula = Uuid::from_u128(502);
        let formula_cell = format!("formula-cell-{formula}-{item}");
        let result = |revision, number_text: Option<&str>, error: Option<&str>| TypedCell {
            column_id: formula,
            item_id: item,
            revision,
            value: CellValue::Formula(FormulaValue {
                applicable: true,
                number_text: number_text.map(str::to_owned),
                error: error.map(str::to_owned),
            }),
        };
        let mut read = number_snapshot(160);
        let mut definition = read.columns[1].clone();
        definition.id = formula;
        definition.kind = ColumnKind::Formula;
        definition.title = "Formula".into();
        definition.position = 2;
        read.columns.push(definition);
        read.cells.push(result(1, None, Some("Date has no value.")));
        let latest_window = TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: vec![SavedItem {
                group_id: None,
                parent_item_id: None,
                id: item,
                revision: 2,
                title: "Ink".into(),
                update_count: 0,
            }],
            columns: ColumnTable {
                cells: vec![result(2, Some("4.40"), None)],
                ..read.clone()
            },
            status: None,
        };
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_item_audit_window_for_tests(latest_window);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(formula_cell.clone()).label(),
                Some("Formula: Date has no value.")
            );
            w.click("add-input-g-a", cx);
            w.input("Retained entry draft", cx);
            table.update(cx, |table, cx| {
                table.accept_cell_save(
                    TypedCell {
                        column_id: number,
                        item_id: item,
                        revision: 2,
                        value: CellValue::Number(Some("4".into())),
                    },
                    w,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(formula_cell).label(), Some("Formula: 4.40"));
            assert_eq!(
                w.find("add-input-g-a").value(),
                Some("Retained entry draft")
            );
            assert_eq!(
                table
                    .read(cx)
                    .accepted_value(formula, item)
                    .unwrap()
                    .revision,
                2
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn auto_number_is_read_only_and_shows_the_rank(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("auto number", cx);
            w.click("choose-auto-number-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Auto number"));
            assert_eq!(
                w.find("column-auto-number-scope").value(),
                Some("Within each group")
            );
            assert_eq!(
                w.find("column-auto-number-order").value(),
                Some("Ascending")
            );
            assert_eq!(w.find("column-auto-number-prefix").value(), Some(""));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::AutoNumber;
            read.columns[1].title = "Auto number".into();
            read.columns[1].auto_number = Some(AutoNumberSettings::default());
            read.cells[0].value = CellValue::AutoNumber("2".into());
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),
                Some("Auto number for Ink: 2")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn auto_number_settings_keep_exact_draft_until_accepted(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(1100.), gpui_kit::px(950.)),
        );
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("auto number", cx);
            w.click("choose-auto-number-column", cx);
            w.within("column-auto-number-scope").click("input", cx);
            assert_eq!(w.find("column-auto-number-scope").expanded(), Some(true));
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("column-auto-number-scope").value(),
                Some("Across the board")
            );
            w.within("column-auto-number-order").click("input", cx);
            assert_eq!(w.find("column-auto-number-order").expanded(), Some(true));
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (column_id, draft) = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert_eq!(
                    w.find("column-auto-number-order").value(),
                    Some("Descending")
                );

                let editor = table.read(cx).columns.editor.clone().unwrap();
                let long = "a".repeat(159);
                editor
                    .read(cx)
                    .auto_number_prefix
                    .clone()
                    .update(cx, |input, cx| input.set_value(long.clone(), w, cx));
                w.render_frame(cx);
                w.click("column-auto-number-prefix", cx);
                w.press("end", cx);
                w.input("😀", cx);
                assert_eq!(
                    w.find("column-auto-number-prefix").value(),
                    Some(long.as_str())
                );
                w.press("secondary-a", cx);
                w.input("  P- ", cx);
                let draft = AutoNumberSettings {
                    across_board: true,
                    descending: true,
                    prefix: "  P- ".into(),
                };
                assert_eq!(editor.read(cx).auto_number_draft(cx), draft);

                let mut accepted = snapshot(160);
                let column = &mut accepted.columns[1];
                column.id = editor.read(cx).id;
                column.kind = ColumnKind::AutoNumber;
                column.title = "Auto number".into();
                column.auto_number = Some(AutoNumberSettings::default());
                accepted.cells.clear();
                editor.update(cx, |editor, cx| {
                    editor.accept_review(accepted.clone(), w, cx)
                });
                w.render_frame(cx);
                assert_eq!(w.find("column-save-error").role(), Some(Role::Alert));
                assert_eq!(editor.read(cx).auto_number_draft(cx), draft);

                accepted.columns[1].auto_number = Some(draft.clone());
                editor.update(cx, |editor, cx| {
                    editor.accept_review(accepted.clone(), w, cx)
                });
                assert!(table.read(cx).columns.editor.is_none());
                (accepted.columns[1].id, draft)
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.open_column_settings(column_id, w, cx));
            w.render_frame(cx);
            let reopened = table.read(cx).columns.editor.clone().unwrap();
            assert_eq!(reopened.read(cx).auto_number_draft(cx), draft);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn button_column_shows_the_action_text(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("button", cx);
            w.click("choose-button-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Button"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Button;
            read.columns[1].title = "Button".into();
            read.cells[0].value = CellValue::Button("Click me".into());
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("cell-button-00000000-0000-0000-0000-00000000003b-00000000-0000-0000-0000-0000000001f5").label(),
                Some("Click me")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn button_column_settings_validate_and_render_accepted_color_contract(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("button", cx);
            w.click("choose-button-column", cx);
            assert_eq!(w.find("column-button-text").value(), Some("Click me"));
            assert!(w.try_find("column-button-color-field").is_some());
            let editor = table.read(cx).columns.editor.clone().unwrap();
            editor.update(cx, |editor, cx| {
                editor
                    .button_text
                    .update(cx, |input, cx| input.set_value("", w, cx));
            });
            w.click("column-create", cx);
            assert_eq!(
                w.find("column-save-error").label(),
                Some("Use a name of 1–160 characters.")
            );
            editor.update(cx, |editor, cx| {
                editor
                    .button_text
                    .update(cx, |input, cx| input.set_value("Run me", w, cx));
                editor.button_color_value = "#12345678".into();
                cx.notify();
            });
            w.click("column-create", cx);
            assert_eq!(
                w.find("column-save-error").label(),
                Some("Choose a six-digit hex colour.")
            );
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Button;
            read.columns[1].title = "Button".into();
            read.columns[1].button = Some(ButtonColumnSettings::new(
                "Run review".into(),
                "#00c875".into(),
            ));
            read.cells[0].value = CellValue::Button("Run review".into());
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("cell-button-00000000-0000-0000-0000-00000000003b-00000000-0000-0000-0000-0000000001f5").label(),
                Some("Run review")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn button_settings_lookup_busy_gates_all_controls(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Button;
            read.columns[1].title = "Button".into();
            read.columns[1].button = Some(ButtonColumnSettings::new(
                "Run review".into(),
                "#00c875".into(),
            ));
            read.cells[0].value = CellValue::Button("Run review".into());
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.double_click("column-title-g-a-00000000-0000-0000-0000-0000000001f5", cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            let button_text = editor.read(cx).button_text.read(cx).value().to_string();
            editor.update(cx, |editor, cx| {
                editor.automation_busy = true;
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find("column-cancel").disabled(), Some(true));
            assert_eq!(w.find("column-create").disabled(), Some(true));
            assert_eq!(w.find("column-button-automation").disabled(), Some(true));
            // The disabled swatch is an erased Button element, so its
            // snapshot does not expose the disabled bit; its presence proves
            // the busy branch selected the non-interactive control.
            assert!(w.try_find("column-button-color-disabled").is_some());
            assert!(editor.read(cx).interaction_busy(cx));
            w.scroll(
                "column-form-content",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::Pixels::ZERO,
                    -w.viewport_size().height * 4.,
                )),
                cx,
            );
            w.click("column-button-text", cx);
            w.press("secondary-a", cx);
            w.input("Changed", cx);
            w.click("column-create", cx);
            assert_eq!(editor.read(cx).button_text.read(cx).value(), button_text);
            assert!(table.read(cx).columns.editor.is_some());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn button_color_escape_dismisses_picker_and_keeps_form_draft(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("button", cx);
            w.click("choose-button-column", cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            let hex_input = editor.read(cx).button_color.read(cx).hex_input().clone();
            editor.update(cx, |editor, cx| {
                editor
                    .button_text
                    .update(cx, |input, cx| input.set_value("Retained draft", w, cx));
                editor
                    .button_color
                    .update(cx, |picker, cx| picker.set_open(true, cx));
            });
            hex_input.update(cx, |input, cx| input.focus(w, cx));
            w.render_frame(cx);
            assert!(editor.read(cx).button_color.read(cx).is_open());
            w.press("escape", cx);
            assert!(table.read(cx).columns.editor.is_some());
            assert!(!editor.read(cx).button_color.read(cx).is_open());
            assert_eq!(
                editor.read(cx).button_text.read(cx).value(),
                "Retained draft"
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn people_column_picker_and_assigned_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("people", cx);
            w.click("choose-people-column", cx);
            assert_eq!(w.find("column-name").value(), Some("People"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::People;
            read.columns[1].title = "People".into();
            read.cells[0].value =
                CellValue::People(Some(boardcraft_client::PeopleValue::new(vec![
                    "00000000-0000-0000-0000-00000000003b".into(),
                ])));
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            // The shared popover trigger routes People through the picker editor;
            // opening it in this harness is covered by the live run instead.
            assert_eq!(
                w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),
                Some("People for Ink: 00000000-0000-0000-0000-00000000003b")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn dropdown_column_picker_and_multi_select_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("dropdown", cx);
            w.click("choose-dropdown-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Dropdown"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Dropdown;
            read.columns[1].title = "Dropdown".into();
            read.columns[1].labels = vec![
                boardcraft_client::DropdownOption::new(
                    "opt-a".into(),
                    "Alpha".into(),
                    "#0073ea".into(),
                    0,
                    false,
                ),
                boardcraft_client::DropdownOption::new(
                    "opt-b".into(),
                    "Beta".into(),
                    "#00c875".into(),
                    1,
                    false,
                ),
            ];
            read.cells[0].value =
                CellValue::Dropdown(Some(boardcraft_client::DropdownValue::new(vec![
                    "opt-a".into(),
                    "opt-b".into(),
                ])));
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),
                Some("Dropdown for Ink: Alpha, Beta")
            );
            let mut archived = snapshot(160);
            archived.columns[1].kind = ColumnKind::Dropdown;
            archived.columns[1].title = "Dropdown".into();
            archived.columns[1].labels = vec![
                boardcraft_client::DropdownOption::new(
                    "opt-a".into(),
                    "Alpha".into(),
                    "#0073ea".into(),
                    0,
                    false,
                ),
                boardcraft_client::DropdownOption::new(
                    "opt-b".into(),
                    "Beta".into(),
                    "#00c875".into(),
                    1,
                    true,
                ),
            ];
            archived.cells[0].value =
                CellValue::Dropdown(Some(boardcraft_client::DropdownValue::new(
                    vec!["opt-a".into(), "opt-b".into()],
                )));
            table.update(cx, |table, cx| table.accept_columns(archived, w, cx));
            w.render_frame(cx);
            assert_eq!(
                w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),
                Some("Dropdown for Ink: Alpha, Beta  (archived)")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn tags_column_both_pickers_and_summary_use_the_shared_cell(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let trigger = w.find("add-column-g-a").bounds();
            let header = w
                .find("column-header-g-a-00000000-0000-0000-0000-0000000001f5")
                .bounds();
            assert!(trigger.size.width >= rems(4.25).to_pixels(w.rem_size()));
            assert!((trigger.size.height - header.size.height).abs() <= gpui_kit::px(1.));
            w.click_at(
                "add-column-g-a",
                gpui_kit::point(gpui_kit::px(2.), gpui_kit::px(2.)),
                cx,
            );
            w.input("tags", cx);
            assert_eq!(w.find("tags-column-section").label(), Some("More columns"));
            w.click("choose-tags-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Tags"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("tags", cx);
            w.click("choose-tags-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Tags"));
            w.click("column-cancel", cx);
            let mut read = snapshot(240);
            read.columns[1].kind = ColumnKind::Tags;
            read.columns[1].title = "Tags".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Tags(None);
            }
            read.cells[0].value = CellValue::Tags(Some(boardcraft_client::TagsValue::new(vec![
                "Alpha".into(),
                "Beta".into(),
            ])));
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(), Some("Tags for Ink: Alpha, Beta"));
        }).unwrap();
    }
    #[gpui_kit::test]
    fn column_menu_lists_hidden_columns_and_shows_them(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                let index = read
                    .columns
                    .iter()
                    .position(|column| column.id == Uuid::from_u128(501))
                    .unwrap();
                let column = read.columns.remove(index);
                read.hidden_columns.push(column);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            w.click("column-menu-g-a-00000000-0000-0000-0000-0000000001f4", cx);
            w.render_frame(cx);
            assert_eq!(
                w.find("column-menu-show-00000000-0000-0000-0000-0000000001f5")
                    .label(),
                Some("Show Notes")
            );
            w.click("column-menu-show-00000000-0000-0000-0000-0000000001f5", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).columns.undo_error);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn column_hide_action_and_hidden_columns_notice_offer_show(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("column-menu-g-a-00000000-0000-0000-0000-0000000001f5", cx);
            w.render_frame(cx);
            w.click("column-menu-hide", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).columns.state_error);
            assert!(table.read(cx).columns.menu.is_none());
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                let index = read
                    .columns
                    .iter()
                    .position(|column| column.id == Uuid::from_u128(501))
                    .unwrap();
                let column = read.columns.remove(index);
                read.hidden_columns.push(column);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert!(w.try_find("column-hidden-notice").is_some());
            assert_eq!(
                w.find("column-show-00000000-0000-0000-0000-0000000001f5")
                    .label(),
                Some("Show Notes")
            );
            w.click("column-show-00000000-0000-0000-0000-0000000001f5", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).columns.undo_error);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn column_delete_confirmation_copy_cancel_and_undo_notice(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("column-menu-g-a-00000000-0000-0000-0000-0000000001f5", cx);
            w.render_frame(cx);
            w.click("column-menu-delete", cx);
            w.render_frame(cx);
            assert_eq!(
                w.find("column-removal-message").label(),
                Some(
                    "Notes will be hidden. Existing values are retained. Restore it from Archived & deleted content."
                )
            );
            assert_eq!(
                w.find("column-delete-confirm").label(),
                Some("Delete column")
            );
            w.click("column-delete-cancel", cx);
            w.render_frame(cx);
            assert!(w.try_find("column-removal-message").is_none());
            table.update(cx, |table, cx| {
                table.columns.undo = Some((Uuid::from_u128(501), "Notes".into()));
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find("column-undo").label(), Some("Notes was removed."));
            w.click("column-undo-dismiss", cx);
            w.render_frame(cx);
            assert!(w.try_find("column-undo").is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn column_menu_move_actions_follow_boundaries_and_surface_a_failed_order(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("column-menu-g-a-00000000-0000-0000-0000-0000000001f5", cx);
            w.render_frame(cx);
            assert_ne!(w.find("column-menu-left").disabled(), Some(true));
            assert_eq!(w.find("column-menu-right").disabled(), Some(true));
            w.click("column-menu-left", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("reload-column-order").is_some());
            assert!(table.read(cx).columns.order_error);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn column_menu_first_move_is_disabled(cx: &mut TestAppContext) {
        let (window, _) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("column-menu-g-a-00000000-0000-0000-0000-0000000001f4", cx);
            w.render_frame(cx);
            assert_eq!(w.find("column-menu-left").disabled(), Some(true));
            assert_ne!(w.find("column-menu-right").disabled(), Some(true));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn column_settings_rename_prefills_type_name_width_and_revision(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        let id = Uuid::from_u128(501);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("column-menu-g-a-00000000-0000-0000-0000-0000000001f5", cx);
            w.render_frame(cx);
            w.click("column-menu-settings", cx);
            w.render_frame(cx);
            let editor = table
                .read(cx)
                .columns
                .editor
                .clone()
                .expect("settings form");
            assert!(editor.read(cx).editing);
            assert_eq!(editor.read(cx).id, id);
            assert_eq!(editor.read(cx).column_revision, 1);
            assert_eq!(w.find("column-name").value(), Some("Notes"));
            assert_eq!(w.find("column-width").value(), Some("240"));
            assert!(w.try_find("column-change-type").is_none());
            assert_eq!(w.find("column-existing-type").label(), Some("Column type"));
            assert_eq!(w.find("column-create").label(), Some("Save column"));
            w.click("column-cancel", cx);
            assert!(table.read(cx).columns.editor.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn status_completion_retains_draft_across_review_and_applies_the_derived_progress(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(390.), gpui_kit::px(844.)),
        );
        cx.update(|cx| cx.set_reduce_motion(true));
        let status = Uuid::from_u128(500);
        let tracker = Uuid::from_u128(501);
        let ink = Uuid::from_u128(59);
        let mut read = snapshot(160);
        read.columns[0].status_completion = [
            ("empty", "", false),
            ("working", "Working on it", false),
            ("done", "Done", true),
        ]
        .into_iter()
        .map(|(key, label, is_done)| StatusCompletionLabel {
            key: key.into(),
            label: label.into(),
            is_done,
            state: 0,
        })
        .collect();
        read.columns[1].kind = ColumnKind::ProgressTracking;
        read.columns[1].title = "Progress tracking".into();
        read.cells[0].value = CellValue::ProgressTracking(0);
        read.cells.truncate(1);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(read.clone(), w, cx);
                table.open_column_settings(status, w, cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        // The settings dialog opens its label read for a Status column.
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            w.scroll(
                "column-form-content",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::Pixels::ZERO,
                    -w.viewport_size().height * 4.,
                )),
                cx,
            );
            assert_eq!(
                w.find("status-completion-labels").label(),
                Some("Labels that count as done")
            );
            assert_eq!(w.find("status-completion-empty").label(), Some("Empty"));
            assert_eq!(w.find("status-completion-done").checked(), Some(true));
            assert_eq!(editor.read(cx).done_status_labels(), None);
            w.click("status-completion-done", cx);
            assert_eq!(editor.read(cx).done_status_labels(), Some(Vec::new()));
            w.click("status-completion-empty", cx);
            assert_eq!(
                editor.read(cx).done_status_labels(),
                Some(vec!["empty".into()])
            );

            let mut latest = read.clone();
            latest.board_revision += 1;
            latest.columns[0].revision += 1;
            latest.columns[0].status_completion[1].is_done = true;
            editor.update(cx, |editor, cx| editor.accept_review(latest.clone(), w, cx));
            w.render_frame(cx);
            assert_eq!(w.find("column-create").disabled(), Some(true));
            w.scroll(
                "column-form-content",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::Pixels::ZERO,
                    -w.viewport_size().height * 4.,
                )),
                cx,
            );
            w.click("column-use-revision", cx);
            assert_eq!(editor.read(cx).column_revision, 2);
            assert_eq!(
                editor.read(cx).done_status_labels(),
                Some(vec!["empty".into(), "working".into()])
            );
            latest.columns[0].status_completion[0].is_done = true;
            latest.columns[0].status_completion[2].is_done = false;
            latest.cells[0].value = CellValue::ProgressTracking(10_000);
            editor.update(cx, |editor, cx| editor.accept_review(latest, w, cx));
            assert!(table.read(cx).columns.editor.is_none());
            assert_eq!(
                table.read(cx).accepted_value(tracker, ink).unwrap().value,
                CellValue::ProgressTracking(10_000)
            );
        })
        .unwrap();
    }
    fn status_labels_session(can_edit: bool) -> session::Session {
        use boardcraft_client::{StatusChoice, StatusLabelRevisions, StatusLabels};
        let labels = StatusLabels {
            actor_id: Uuid::from_u128(700),
            column_id: Uuid::from_u128(500),
            choices: [
                ("working", "Working on it", "#579bfc"),
                ("done", "Done", "#00c875"),
                ("stuck", "Stuck", "#fdab3d"),
                ("empty", "Unassigned", "#a25ddc"),
            ]
            .into_iter()
            .map(|(key, label, color)| StatusChoice {
                key: key.into(),
                label: label.into(),
                color: color.into(),
                state: 0,
            })
            .collect(),
            can_edit,
        };
        session::Session::with_status_labels_for_tests(
            vec![labels],
            StatusLabelRevisions {
                previous_board_revision: 7,
                board_revision: 8,
                previous_column_revision: 1,
                column_revision: 2,
            },
            TableWindow {
                offset: 0,
                board_revision: 7,
                view_revision: 1,
                search_revision: None,
                items: Vec::new(),
                columns: snapshot(160),
                status: None,
            },
        )
    }

    fn visit_status_labels(
        cx: &mut TestAppContext,
        can_edit: bool,
    ) -> (gpui_kit::AnyWindowHandle, Entity<Table>) {
        let (window, table) = super::super::tests::visit_session_titles(
            cx,
            true,
            ["Ink", "Sketch"],
            status_labels_session(can_edit),
        );
        cx.update_window(window, |_, w, cx| {
            let mut read = snapshot(240);
            read.columns[0].status_completion = [
                ("empty", "Unassigned", false),
                ("working", "Working on it", false),
                ("done", "Done", true),
            ]
            .into_iter()
            .map(|(key, label, is_done)| StatusCompletionLabel {
                key: key.into(),
                label: label.into(),
                is_done,
                state: 0,
            })
            .collect();
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        (window, table)
    }

    fn open_status_column_settings(table: &Entity<Table>, w: &mut Window, cx: &mut App) {
        table.update(cx, |table, cx| {
            table.open_column_settings(Uuid::from_u128(500), w, cx)
        });
    }

    fn scroll_to_status_labels(w: &mut Window, cx: &mut App) {
        w.scroll(
            "column-form-content",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                gpui_kit::Pixels::ZERO,
                -w.viewport_size().height * 4.,
            )),
            cx,
        );
    }

    #[gpui_kit::test]
    fn column_settings_status_label_editor_shows_accepted_names(cx: &mut TestAppContext) {
        let (window, table) = visit_status_labels(cx, true);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            open_status_column_settings(&table, w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            scroll_to_status_labels(w, cx);
            w.render_frame(cx);
            assert!(w.find("status-label-editor").visible());
            assert_eq!(w.find("label-name-working").value(), Some("Working on it"));
            assert_eq!(w.find("label-name-empty").value(), Some("Unassigned"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn column_settings_status_label_edit_saves_key_and_name(cx: &mut TestAppContext) {
        let (window, table) = visit_status_labels(cx, true);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            open_status_column_settings(&table, w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            scroll_to_status_labels(w, cx);
            w.render_frame(cx);
            w.click("label-name-working", cx);
            w.press("ctrl-a", cx);
            w.input("In review", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            scroll_to_status_labels(w, cx);
            w.render_frame(cx);
            assert_eq!(w.find("label-name-working").value(), Some("In review"));
            assert!(w.try_find("status-label-error").is_none());
            w.click("column-cancel", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            open_status_column_settings(&table, w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("label-name-working").value(), Some("In review"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn column_settings_status_label_save_updates_revisions_and_settings(cx: &mut TestAppContext) {
        let (window, table) = visit_status_labels(cx, true);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            open_status_column_settings(&table, w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            scroll_to_status_labels(w, cx);
            w.render_frame(cx);
            w.click("label-name-working", cx);
            w.press("ctrl-a", cx);
            w.input("In review", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            scroll_to_status_labels(w, cx);
            w.render_frame(cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            assert_eq!(editor.read(cx).snapshot.board_revision, 8);
            assert_eq!(editor.read(cx).column_revision, 2);
            assert_eq!(
                editor
                    .read(cx)
                    .snapshot
                    .columns
                    .iter()
                    .find(|column| column.id == Uuid::from_u128(500))
                    .unwrap()
                    .revision,
                2
            );
            assert_eq!(
                w.find("status-completion-working").label(),
                Some("In review")
            );
            assert_eq!(w.find("label-name-working").value(), Some("In review"));
            // The accepted patch updates the open table in place: revisions and the
            // visible label change without rebuilding the rows under the dialog.
            assert_eq!(
                table
                    .read(cx)
                    .columns
                    .accepted
                    .as_ref()
                    .unwrap()
                    .board_revision,
                8
            );
            assert_eq!(
                table
                    .read(cx)
                    .status
                    .choices(Uuid::from_u128(500))
                    .and_then(|choices| {
                        choices
                            .iter()
                            .find(|choice| choice.key == "working")
                            .map(|choice| choice.label.as_str())
                    }),
                Some("In review")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn column_settings_pending_status_label_edit_makes_the_dialog_busy(cx: &mut TestAppContext) {
        let (window, table) = visit_status_labels(cx, true);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            open_status_column_settings(&table, w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            scroll_to_status_labels(w, cx);
            w.render_frame(cx);
            w.click("label-name-working", cx);
            assert_eq!(w.find("label-name-working").focused(), Some(true));
            w.press("ctrl-a", cx);
            w.input("Drafting", cx);
        })
        .unwrap();
        // The input's change event settles before the debounce timer runs.
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            assert!(
                editor
                    .read(cx)
                    .labels
                    .as_ref()
                    .unwrap()
                    .editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .has_drafts()
            );
            assert!(editor.read(cx).interaction_busy(cx));
            assert_eq!(w.find("column-cancel").disabled(), Some(true));
            assert_eq!(w.find("column-create").disabled(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn column_settings_status_labels_non_owner_sees_only_the_message(cx: &mut TestAppContext) {
        let (window, table) = visit_status_labels(cx, false);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            open_status_column_settings(&table, w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            scroll_to_status_labels(w, cx);
            w.render_frame(cx);
            assert_eq!(
                w.find("status-label-error").label(),
                Some("Only an Owner can edit labels. Your draft is kept.")
            );
            assert!(w.try_find("label-name-working").is_none());
            assert_ne!(w.find("column-cancel").disabled(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn dropdown_options_editor_lists_and_adds_options(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Dropdown;
            read.columns[1].title = "Dropdown".into();
            read.columns[1].labels = vec![
                boardcraft_client::DropdownOption::new(
                    "alpha".into(),
                    "Alpha".into(),
                    "#0073ea".into(),
                    0,
                    false,
                ),
                boardcraft_client::DropdownOption::new(
                    "beta".into(),
                    "Beta".into(),
                    "#00c875".into(),
                    1,
                    false,
                ),
            ];
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click("column-menu-g-a-00000000-0000-0000-0000-0000000001f5", cx);
            w.render_frame(cx);
            w.click("column-menu-options", cx);
            w.render_frame(cx);
            assert_eq!(w.find("dropdown-option-name-0").value(), Some("Alpha"));
            assert_eq!(
                w.find("dropdown-option-archive-0").label(),
                Some("Archive Alpha")
            );
            assert_eq!(w.find("dropdown-option-up-0").disabled(), Some(true));
            w.click("dropdown-option-add", cx);
            w.render_frame(cx);
            assert_eq!(w.find("dropdown-option-name-2").value(), Some("New label"));
            assert_eq!(
                w.find("dropdown-option-archive-2").label(),
                Some("Archive New label")
            );
            w.click("dropdown-options-cancel", cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_connect_conversion_catalog_name_confirmation_and_review_keep_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let editor = cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.double_click("column-title-g-a-00000000-0000-0000-0000-0000000001f5", cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            for (label, _) in SETTINGS_COLUMN_TYPES {
                let choice = w.find(format!("column-type-{label}"));
                if label != "Connect boards" { assert_eq!(choice.disabled(), Some(true)); }
            }
            assert_eq!(w.find("column-type-Text").checked(), Some(true));
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Contact notes", cx);
            w.click("column-type-Connect boards", cx);
            assert_eq!(editor.read(cx).kind, ColumnKind::ConnectBoards);
            assert_eq!(w.find("column-name").value(), Some("Contact notes"));
            assert_eq!(w.find("column-name").focused(), Some(true));
            assert_eq!(w.find("connection-preserve-text").checked(), Some(false));
            w.scroll("column-form-content", gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::Pixels::ZERO, -w.viewport_size().height * 4.)), cx);
            w.click("connection-preserve-text", cx);
            assert!(editor.read(cx).preserve_text_on_connect);
            editor.update(cx, |editor, cx| editor.fail_save(EditError::ConnectionTextConfirmation, cx));
            w.render_frame(cx);
            assert!(!editor.read(cx).uncertain);
            assert_eq!(w.find("column-save-error").label(), Some("Confirm that the original text should be retained as a source note before configuring connections."));
            let mut latest = snapshot(240);
            latest.board_revision = 9;
            latest.columns[1].revision = 2;
            editor.update(cx, |editor, cx| editor.accept_review(latest, w, cx));
            w.render_frame(cx);
            w.scroll("column-form-content", gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::Pixels::ZERO, -w.viewport_size().height * 4.)), cx);
            w.click("column-use-revision", cx);
            assert_eq!(editor.read(cx).snapshot.board_revision, 9);
            assert_eq!(editor.read(cx).column_revision, 2);
            assert!(!editor.read(cx).uncertain);
            assert!(editor.read(cx).preserve_text_on_connect);
            assert_eq!(editor.read(cx).name.read(cx).value(), "Contact notes");
            editor
        }).unwrap();
        cx.update_window(window, |_, w, cx| {
            let mut accepted = editor.read(cx).snapshot.clone();
            accepted.columns[1].kind = ColumnKind::ConnectBoards;
            accepted.columns[1].title = "Contact notes".into();
            accepted.columns[1].connection_config =
                Some(editor.read(cx).connections.read(cx).config());
            for cell in &mut accepted.cells {
                cell.value = CellValue::ConnectBoards(
                    boardcraft_client::ConnectionCell::new(1, 2, Vec::new(), 0, false)
                        .with_original_text(Some("Ink".into())),
                );
            }
            editor.update(cx, |editor, cx| editor.accept_review(accepted, w, cx));
            assert!(table.read(cx).columns.editor.is_none());
            assert!(
                !table
                    .read(cx)
                    .columns
                    .text
                    .keys()
                    .any(|(column, _)| *column == Uuid::from_u128(501))
            );
            assert!(
                table
                    .read(cx)
                    .columns
                    .connections
                    .contains_key(&(Uuid::from_u128(501), Uuid::from_u128(59)))
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn text_connect_conversion_mobile_grid_and_canonical_name(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(820.)),
        );
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = snapshot(160);
                read.columns[1].title = "Text".into();
                table.accept_columns(read, w, cx);
                table.open_column_settings(Uuid::from_u128(501), w, cx);
            });
            w.render_frame(cx);
            let status = w.find("column-type-Status").bounds();
            let text = w.find("column-type-Text").bounds();
            let people = w.find("column-type-People").bounds();
            assert_eq!(status.top(), text.top());
            assert!(people.top() >= status.bottom());
            assert!(status.size.height >= w.rem_size() * 2.75);
            assert_eq!(w.find("column-name").focused(), Some(true));
            assert_eq!(w.find("column-type-Text").checked(), Some(true));
            w.click("column-type-Connect boards", cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            assert_eq!(editor.read(cx).name.read(cx).value(), "Connect boards");
            assert_eq!(w.find("column-name").focused(), Some(false));
            assert!(editor.read(cx).focus.is_focused(w));
            assert_eq!(w.find("column-type-Text").checked(), Some(false));
            assert_eq!(w.find("column-type-Connect boards").checked(), Some(true));
            assert_eq!(w.find("connection-preserve-text").checked(), Some(false));
            w.click("column-cancel", cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn column_title_double_click_opens_the_settings_form(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        let id = Uuid::from_u128(501);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.double_click("column-title-g-a-00000000-0000-0000-0000-0000000001f5", cx);
            w.render_frame(cx);
            let editor = table
                .read(cx)
                .columns
                .editor
                .clone()
                .expect("settings form");
            assert!(editor.read(cx).editing);
            assert_eq!(editor.read(cx).id, id);
            assert_eq!(w.find("column-name").value(), Some("Notes"));
            w.click("column-cancel", cx);
            assert!(table.read(cx).columns.editor.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn week_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-week-column").is_none());
            w.input("week", cx);
            assert_eq!(w.find("week-column-section").label(), Some("More columns"));
            assert!(w.try_find("choose-hour-column").is_none());
            w.click("choose-week-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Week"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Week · Change type")
            );
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Custom", cx);
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("week", cx);
            assert_eq!(w.find("week-column-section").label(), Some("More columns"));
            w.click("choose-week-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Week"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Week;
            read.columns[1].title = "Week".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Week(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("number-total-g-a-00000000-0000-0000-0000-0000000001f5")
                    .label(),
                Some("–")
            );
            assert_eq!(
                w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b")
                    .label(),
                Some("Week for Ink: Empty")
            );
            assert!(
                w.try_find("week-prev-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b")
                    .is_none()
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn week_column_summary_uses_the_earliest_monday_and_its_sunday(cx: &mut TestAppContext) {
        use boardcraft_client::{UserDateFormat, UserPresentation, UserTimeFormat};
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let groups=serde_json::from_value(serde_json::json!([{"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[{"id":Uuid::from_u128(59),"title":"Ink","revision":1},{"id":Uuid::from_u128(61),"title":"Sketch","revision":1}]}])).unwrap();
                table.read=MainTableRead::from_response(groups,7,1,true,true).unwrap();
                table.mount(w,cx);
                let mut read=snapshot(160);
                read.columns[1].kind=ColumnKind::Week;
                read.columns[1].title="Week".into();
                read.cells[0].value=CellValue::Week(Some("2026-12-07".into()));
                read.cells[1].value=CellValue::Week(Some("2026-11-30".into()));
                table.accept_columns(read,w,cx);
            });
        }).unwrap();
        cx.run_until_parked();
        let summary = format!("number-total-g-a-{}", Uuid::from_u128(501));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(summary.clone()).label(),
                Some("30 Nov, 2026 - 6 Dec, 2026")
            );
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                read.user_presentation = UserPresentation::new(
                    2,
                    UserDateFormat::MonthFirst,
                    UserTimeFormat::TwelveHour,
                );
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(summary.clone()).label(),
                Some("Nov 30, 2026 - Dec 6, 2026")
            );
            table.update(cx, |table, cx| {
                table.result_search = "ink".into();
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(summary.clone()).label(),
                Some("Dec 7, 2026 - Dec 13, 2026")
            );
            table.update(cx, |table, cx| {
                table.result_search.clear();
                let mut read = table.columns.accepted.clone().unwrap();
                for cell in &mut read.cells {
                    cell.value = CellValue::Week(None);
                }
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find(summary).label(), Some("–"));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn link_column_defaults_search_group_change_type_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-link-column").is_none());
            w.input("link", cx);
            assert_eq!(w.find("link-column-section").label(), Some("More columns"));
            w.click("choose-link-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Link"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Link · Change type")
            );
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Custom link", cx);
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("link", cx);
            w.click("choose-link-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Link"));
            w.click("column-cancel", cx);
            let mut read = snapshot(160);
            read.columns[1].kind = ColumnKind::Link;
            read.columns[1].title = "Link".into();
            for cell in &mut read.cells {
                cell.value = CellValue::Link(None);
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{w.render_frame(cx);assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("Edit Link for Ink: Empty"));}).unwrap();
    }
    #[gpui_kit::test]
    fn color_picker_column_defaults_search_group_and_blank_summary(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-color-picker-column").is_none());
            w.input("color", cx);
            assert_eq!(w.find("color-column-section").label(), Some("More columns"));
            w.click("choose-color-picker-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Color picker"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Color picker · Change type")
            );
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Custom", cx);
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("color", cx);
            w.click("choose-color-picker-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Color picker"));
            w.click("column-cancel", cx);
            table.update(cx, |table, cx| {
                let mut read = snapshot(160);
                read.columns[1].kind = ColumnKind::ColorPicker;
                read.columns[1].title = "Color picker".into();
                for cell in &mut read.cells {
                    cell.value = CellValue::ColorPicker(Some("#AaBbCc".into()));
                }
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,w,cx|{
            w.render_frame(cx);
            assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());
            assert_eq!(w.find("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").label(),Some("Color picker for Ink: #AaBbCc"));
        }).unwrap();
    }
    #[gpui_kit::test]
    fn status_column_picker_shows_default_label_rows_archive_and_note(cx: &mut TestAppContext) {
        let (window, _) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("status", cx);
            w.click("choose-status-column", cx);
            assert_eq!(w.find("column-label-name-0").value(), Some("Working on it"));
            assert_eq!(w.find("column-label-name-1").value(), Some("Done"));
            assert_eq!(w.find("column-label-name-2").value(), Some("Stuck"));
            assert_eq!(w.find("column-label-up-0").disabled(), Some(true));
            assert_ne!(w.find("column-label-up-1").disabled(), Some(true));
            w.click("column-label-archive-2", cx);
            assert_eq!(
                w.find("column-label-archive-2").label(),
                Some("Restore Stuck")
            );
            w.click("column-label-add", cx);
            assert_eq!(w.find("column-label-name-3").value(), Some("New label"));
            assert_eq!(
                w.find("column-label-archive-2").label(),
                Some("Restore Stuck")
            );
            w.click("column-label-up-3", cx);
            assert_eq!(w.find("column-label-name-2").value(), Some("New label"));
            assert_eq!(w.find("column-label-name-3").value(), Some("Stuck"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn column_change_type_picker_offers_status(cx: &mut TestAppContext) {
        let (window, _) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("text", cx);
            w.click("choose-text-column", cx);
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Text · Change type")
            );
            w.click("column-change-type", cx);
            assert_eq!(w.find("choose-status-column").label(), Some("Status"));
            w.click("choose-status-column", cx);
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Status · Change type")
            );
            assert_eq!(w.find("column-label-name-0").value(), Some("Working on it"));
            assert_eq!(w.find("column-label-add").label(), Some("Add label"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn status_column_create_form_offers_completion_labels(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("status", cx);
            w.click("choose-status-column", cx);
            assert_eq!(
                w.find("status-completion-labels").label(),
                Some("Labels that count as done")
            );
            assert_eq!(
                w.find("status-completion-draft-0").label(),
                Some("Working on it")
            );
            assert_eq!(w.find("status-completion-draft-1").label(), Some("Done"));
            assert_eq!(w.find("status-completion-draft-2").label(), Some("Stuck"));
            assert_eq!(w.find("status-completion-draft-0").checked(), Some(false));
            assert_eq!(w.find("status-completion-draft-1").checked(), Some(true));
            assert_eq!(w.find("status-completion-draft-2").checked(), Some(false));
            assert!(
                w.find("status-completion-labels").bounds().bottom()
                    <= w.find("column-label-row-0").bounds().top()
            );
            w.click("status-completion-draft-1", cx);
            w.click("status-completion-draft-0", cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            assert!(editor.read(cx).label_drafts[0].is_done);
            assert!(!editor.read(cx).label_drafts[1].is_done);
            assert!(!editor.read(cx).label_drafts[2].is_done);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn touch_column_picker_groups_types_in_two_columns(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.open_column_picker_dialog(w, cx);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("column-type-heading-essentials").label(),
                Some("Essentials")
            );
            assert_eq!(
                w.find("column-type-heading-super-useful").label(),
                Some("Super useful")
            );
            assert_eq!(
                w.find("column-type-heading-more-columns").label(),
                Some("More columns")
            );
            assert_eq!(w.find("choose-status-column").label(), Some("Status"));
            assert_eq!(w.find("choose-text-column").label(), Some("Text"));
            assert_eq!(w.find("choose-people-column").label(), Some("People"));
            assert_eq!(w.find("choose-dropdown-column").label(), Some("Dropdown"));
            assert_eq!(w.find("choose-date-column").label(), Some("Date"));
            assert_eq!(w.find("choose-number-column").label(), Some("Numbers"));
            assert_eq!(w.find("choose-files-column").label(), Some("Files"));
            assert_eq!(w.find("choose-doc-column").label(), Some("monday Doc"));
            assert_eq!(
                w.find("choose-connect-boards-column").label(),
                Some("Connect boards")
            );
            assert_eq!(w.find("choose-timeline-column").label(), Some("Timeline"));
            assert_eq!(w.find("choose-checkbox-column").label(), Some("Checkbox"));
            assert_eq!(w.find("choose-formula-column").label(), Some("Formula"));
            assert_eq!(
                w.find("choose-extract-info-column").label(),
                Some("Extract info")
            );
            assert_eq!(w.find("choose-priority-column").label(), Some("Priority"));
            assert_eq!(
                w.find("choose-dependency-column").label(),
                Some("Dependency")
            );
            assert_eq!(w.find("choose-tags-column").label(), Some("Tags"));
            let status = w.find("choose-status-column").bounds();
            let text = w.find("choose-text-column").bounds();
            assert_eq!(status.top(), text.top());
            assert!(status.left() < text.left());
            let people = w.find("choose-people-column").bounds();
            assert!(people.top() > status.top());
            assert_eq!(
                people.top(),
                w.find("choose-dropdown-column").bounds().top()
            );
            assert!(
                w.find("choose-files-column").bounds().top()
                    > w.find("choose-number-column").bounds().bottom()
            );
            w.input("rating", cx);
            assert!(w.try_find("choose-status-column").is_none());
            assert_eq!(w.find("choose-rating-column").label(), Some("Rating"));
            w.click("choose-rating-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Rating"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Rating · Change type")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn touch_board_add_column_picker_groups_types_in_two_columns(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.click("add-column-g-a", cx);
            assert_eq!(
                w.find("column-type-heading-essentials").label(),
                Some("Essentials")
            );
            assert_eq!(
                w.find("column-type-heading-super-useful").label(),
                Some("Super useful")
            );
            assert_eq!(
                w.find("column-type-heading-more-columns").label(),
                Some("More columns")
            );
            let status = w.find("choose-status-column").bounds();
            assert_eq!(status.top(), w.find("choose-text-column").bounds().top());
            assert!(status.left() < w.find("choose-text-column").bounds().left());
            assert_eq!(w.find("choose-priority-column").label(), Some("Priority"));
            w.click("choose-status-column", cx);
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Status · Change type")
            );
            assert_eq!(
                w.find("status-completion-labels").label(),
                Some("Labels that count as done")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn touch_priority_tile_creates_a_status_column_with_priority_labels(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.click("add-column-g-a", cx);
            w.click("choose-priority-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Priority"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Status · Change type")
            );
            for (index, name) in ["Urgent", "High", "Medium", "Low", "Very Low"]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    w.find(format!("column-label-name-{index}")).value(),
                    Some(name)
                );
                assert_eq!(
                    w.find(format!("status-completion-draft-{index}")).label(),
                    Some(name)
                );
            }
            let editor = table.read(cx).columns.editor.clone().unwrap();
            assert_eq!(editor.read(cx).kind, ColumnKind::Status);
            assert_eq!(editor.read(cx).label_drafts.len(), 5);
            assert!(editor.read(cx).label_drafts.iter().all(|row| !row.is_done));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rating_column_picker_defaults_change_type_and_keep_summary_blank(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert!(w.try_find("choose-rating-column").is_none());
            w.input("rating", cx);
            assert_eq!(
                w.find("rating-column-section").label(),
                Some("More columns")
            );
            assert!(w.try_find("choose-number-column").is_none());
            w.click("choose-rating-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Rating"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Rating · Change type")
            );
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Custom title", cx);
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("rating", cx);
            assert_eq!(
                w.find("rating-column-section").label(),
                Some("More columns")
            );
            w.click("choose-rating-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Rating"));
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.press("backspace", cx);
            assert_eq!(w.find("column-name").value(), Some(""));
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("rating", cx);
            w.click("choose-rating-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Rating"));
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("text", cx);
            w.click("choose-text-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Text"));
            w.click("column-cancel", cx);
            table.update(cx, |table, cx| {
                let mut read = snapshot(160);
                read.columns[1].kind = ColumnKind::Rating;
                read.columns[1].title = "Rating".into();
                for cell in &mut read.cells {
                    cell.value = CellValue::Rating(Some("3.000".into()));
                }
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());
            assert_eq!(w.find("cell-rating-00000000-0000-0000-0000-00000000003b-00000000-0000-0000-0000-0000000001f5-3").label(), Some("Clear rating"));
        }).unwrap();
    }
    #[gpui_kit::test]
    fn long_text_column_picker_defaults_change_type_and_render_without_summary(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("long text", cx);
            assert!(w.try_find("choose-text-column").is_none());
            w.click("choose-long-text-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Long text"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Long text · Change type")
            );
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.press("secondary-a", cx);
            w.input("text", cx);
            w.click("choose-text-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Text"));
            w.click("column-cancel", cx);
            table.update(cx, |table, cx| {
                let mut read = snapshot(160);
                read.columns[1].kind = ColumnKind::LongText;
                read.columns[1].title = "Long text".into();
                for cell in &mut read.cells {
                    cell.value = CellValue::LongText(None);
                }
                table.accept_columns(read, w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("number-total-g-a-00000000-0000-0000-0000-0000000001f5").is_none());
            w.click("text-cell-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b", cx);
            assert_eq!(w.find("long-text-apply-00000000-0000-0000-0000-0000000001f5-00000000-0000-0000-0000-00000000003b").focused(), Some(true));
        }).unwrap();
    }
    #[gpui_kit::test]
    fn date_column_picker_defaults_and_accepted_filtered_range(cx: &mut TestAppContext) {
        use boardcraft_client::DateValue;
        assert_eq!(
            super::super::text_cell::date_caption("0001-01-01", true, UserDateFormat::DayFirst),
            "1 Jan, 1"
        );
        let (window, table) = visit(cx);
        cx.update_window(window,|_,w,cx| {
            w.render_frame(cx);
            w.click("add-column-g-a",cx);
            w.input("date",cx);
            assert!(w.try_find("choose-number-column").is_none());
            w.click("choose-date-column",cx);
            assert_eq!(w.find("column-name").value(),Some("Date"));
            assert_eq!(w.find("column-width").value(),Some("160"));
            assert_eq!(w.find("column-change-type").label(),Some("Date · Change type"));
            w.click("column-cancel",cx);
            table.update(cx,|table,cx| {
                let groups=serde_json::from_value(serde_json::json!([{"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[{"id":Uuid::from_u128(59),"title":"Ink","revision":1},{"id":Uuid::from_u128(61),"title":"Sketch","revision":1}]}])).unwrap();
                table.read=MainTableRead::from_response(groups,7,1,true,true).unwrap();
                table.mount(w,cx);
                let mut read=snapshot(160);
                read.columns[1].kind=ColumnKind::Date;read.columns[1].title="Date".into();
                read.cells[0].value=CellValue::Date(Some(DateValue::new("2026-11-03".into(),Some("14:05:00".into()))));
                read.cells[1].value=CellValue::Date(Some(DateValue::new("2026-11-29".into(),None)));
                table.accept_columns(read,w,cx);
            });
        }).unwrap();
        cx.run_until_parked();
        let column = Uuid::from_u128(501);
        let summary = format!("number-total-g-a-{column}");
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(summary.clone()).label(), Some("3 - 29 Nov, 2026"));
            w.click(format!("text-cell-{column}-{}", Uuid::from_u128(59)), cx);
            w.press("secondary-a", cx);
            w.input("12/31/2027", cx);
            assert_eq!(w.find(summary.clone()).label(), Some("3 - 29 Nov, 2026"));
            w.click(format!("date-cancel-{column}-{}", Uuid::from_u128(59)), cx);
            table.update(cx, |table, cx| {
                table.result_search = "sketch".into();
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(summary.clone()).label(), Some("29 Nov, 2026"));
            table.update(cx, |table, cx| {
                table.result_search.clear();
                let mut read = table.columns.accepted.clone().unwrap();
                read.cells[0].value =
                    CellValue::Date(Some(DateValue::new("2025-12-31".into(), None)));
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(summary.clone()).label(),
                Some("31 Dec, 2025 - 29 Nov, 2026")
            );
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                for cell in &mut read.cells {
                    cell.value = CellValue::Date(None);
                }
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find(summary).label(), Some("–"));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn date_personal_ranges_follow_accepted_order_filtering_and_actor_boundary(
        cx: &mut TestAppContext,
    ) {
        use boardcraft_client::{DateValue, UserPresentation, UserTimeFormat};
        let (window, table) = visit(cx);
        cx.update_window(window,|_,w,cx|table.update(cx,|table,cx| {
            let groups=serde_json::from_value(serde_json::json!([{"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[{"id":Uuid::from_u128(59),"title":"Ink","revision":1},{"id":Uuid::from_u128(61),"title":"Sketch","revision":1}]}])).unwrap();
            table.read=MainTableRead::from_response(groups,7,1,true,true).unwrap();table.mount(w,cx);
            let mut read=snapshot(160);
            read.columns[1].kind=ColumnKind::Date;read.columns[1].title="Date".into();
            read.cells[0].value=CellValue::Date(Some(DateValue::new("2026-11-03".into(),None)));
            read.cells[1].value=CellValue::Date(Some(DateValue::new("2026-11-29".into(),None)));
            read.user_presentation=UserPresentation::new(2,UserDateFormat::MonthFirst,UserTimeFormat::TwelveHour);
            table.accept_columns(read,w,cx);
        })).unwrap();
        cx.run_until_parked();
        let summary = format!("number-total-g-a-{}", Uuid::from_u128(501));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(summary.clone()).label(), Some("Nov 3 - 29, 2026"));
            table.update(cx, |table, cx| {
                let mut read = table.columns.accepted.clone().unwrap();
                read.user_presentation = UserPresentation::default();
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find(summary.clone()).label(), Some("Nov 3 - 29, 2026"));
            for (start, end, expected) in [
                ("2026-11-03", "2026-12-29", "Nov 3 - Dec 29, 2026"),
                ("2025-12-31", "2026-11-29", "Dec 31, 2025 - Nov 29, 2026"),
                ("2026-11-03", "2026-11-29", "Nov 3 - 29, 2026"),
            ] {
                table.update(cx, |table, cx| {
                    let mut read = table.columns.accepted.clone().unwrap();
                    read.cells[0].value = CellValue::Date(Some(DateValue::new(start.into(), None)));
                    read.cells[1].value = CellValue::Date(Some(DateValue::new(end.into(), None)));
                    table.accept_columns(read, w, cx);
                });
                w.render_frame(cx);
                assert_eq!(w.find(summary.clone()).label(), Some(expected));
            }
            table.update(cx, |table, cx| {
                table.result_search = "sketch".into();
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(summary.clone()).label(), Some("Nov 29, 2026"));
            table.update(cx, |table, cx| {
                table.result_search.clear();
                let mut read = table.columns.accepted.clone().unwrap();
                read.actor_id = Uuid::from_u128(701);
                read.user_presentation = UserPresentation::default();
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            assert_eq!(
                table.read(cx).binding.user_presentation(),
                UserPresentation::default()
            );
            assert_eq!(w.find(summary.clone()).label(), Some("3 - 29 Nov, 2026"));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn dependency_column_settings_retain_name_and_width_on_duplicate(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, _| {
                table.binding = session::Session::with_dependency_for_tests(
                    table.board,
                    Uuid::nil(),
                    Uuid::nil(),
                    Vec::new(),
                    Vec::new(),
                    Err(EditError::Transport),
                );
            });
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("dependency", cx);
            w.click("choose-dependency-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Dependency"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-dependency-hint").label(),
                Some("Choose predecessors from this board. Dates are scheduled manually.")
            );
            assert!(w.try_find("connection-settings-form").is_none());
            w.press("secondary-a", cx);
            w.input("Predecessors", cx);
            w.click("column-create", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("column-save-error").label(),
                Some("This board already has an active Dependency column.")
            );
            assert_eq!(w.find("column-name").value(), Some("Predecessors"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_ne!(w.find("column-create").disabled(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn checkbox_column_picker_resets_name_when_the_new_column_type_changes(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("checkbox", cx);
            assert!(w.try_find("choose-number-column").is_none());
            w.click("choose-checkbox-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Checkbox"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Checkbox · Change type")
            );
            assert_eq!(
                table
                    .read(cx)
                    .columns
                    .editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .kind,
                ColumnKind::Checkbox
            );
            w.press("secondary-a", cx);
            w.input("Approved", cx);
            w.click("column-change-type", cx);
            w.click("choose-text-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Text"));
            w.click("column-change-type", cx);
            w.click("choose-checkbox-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Checkbox"));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_column_picker_defaults_and_type_switch_reset_the_name(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("numbers", cx);
            assert!(w.try_find("choose-text-column").is_none());
            w.click("choose-number-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Numbers"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert_eq!(
                table
                    .read(cx)
                    .columns
                    .editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .kind,
                ColumnKind::Number
            );
            w.press("secondary-a", cx);
            w.input("Effort", cx);
            w.click("column-change-type", cx);
            w.click("choose-text-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Text"));
            w.click("column-change-type", cx);
            w.click("choose-number-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Numbers"));
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Numbers · Change type")
            );
            let editor = table.read(cx).columns.editor.clone().unwrap();
            let mut found = snapshot(160);
            found.columns[1].id = editor.read(cx).id;
            for cell in &mut found.cells {
                cell.column_id = editor.read(cx).id;
            }
            editor.update(cx, |editor, cx| editor.accept_review(found, w, cx));
            w.render_frame(cx);
            assert_eq!(w.find("column-use-revision").disabled(), Some(true));
            assert!(
                editor
                    .read(cx)
                    .error
                    .as_ref()
                    .unwrap()
                    .contains("type cannot be changed")
            );
            assert_eq!(w.find("column-name").value(), Some("Numbers"));
            w.click("column-change-type", cx);
            w.click("choose-text-column", cx);
            w.click("column-use-revision", cx);
            assert_eq!(editor.read(cx).column_revision, 1);
            assert!(!editor.read(cx).uncertain);
            assert_eq!(w.find("column-name").value(), Some("Text"));
            w.click("column-cancel", cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_group_totals_use_exact_accepted_matching_values_and_clear_to_zero(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        let number = Uuid::from_u128(501);
        let total = format!("number-total-g-a-{number}");
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let groups = serde_json::from_value(serde_json::json!([{"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[{"id":Uuid::from_u128(59),"title":"Ink","revision":1},{"id":Uuid::from_u128(61),"title":"Sketch","revision":1}]}])).unwrap();
                table.read = MainTableRead::from_response(groups,7,1,true,true).unwrap();
                table.mount(w,cx);
                let mut read = number_snapshot(160);
                read.cells[0].value = CellValue::Number(Some("9007199254740993.2300".into()));
                read.cells[1].value = CellValue::Number(Some("-9007199254740993.0000".into()));
                table.accept_columns(read,w,cx);
                table.status.accept(boardcraft_client::StatusTable { column_id:Uuid::from_u128(500), title:"Status".into(),choices:vec![],cells:vec![boardcraft_client::StatusCell{item_id:Uuid::from_u128(59),revision:1,value:Some("done".into())},boardcraft_client::StatusCell{item_id:Uuid::from_u128(61),revision:1,value:None}]},cx);
            });
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(total.clone()).label(), Some("0.2300"));
            let add = w.find("add-input-g-a").bounds();
            let summary = w.find("column-summary-g-a").bounds();
            assert!(summary.top() >= add.bottom());
            w.click(format!("text-cell-{number}-{}", Uuid::from_u128(59)), cx);
            w.press("secondary-a", cx);
            w.input("999", cx);
            assert_eq!(w.find(total.clone()).label(), Some("0.2300"));
            w.press("escape", cx);
            table.update(cx, |table, cx| {
                table.result_search = "sketch".into();
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(total.clone()).label(),
                Some("-9007199254740993.0000")
            );
            table.update(cx, |table, cx| {
                table.result_search.clear();
                table.view_filters.status_values = vec!["done".into()];
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(total.clone()).label(), Some("9007199254740993.2300"));
            table.update(cx, |table, cx| {
                table.view_filters = ViewFilters::default();
                table.accept_columns(number_snapshot(160), w, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find(total.clone()).label(), Some("0"));
            table.update(cx, |table, cx| {
                table.view_filters.group_ids = vec!["other".into()];
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.try_find(total.clone()).is_none());
        })
        .unwrap();
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(673.), gpui_kit::px(888.)),
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.view_filters = ViewFilters::default();
                cx.notify();
            });
            w.render_frame(cx);
            w.render_frame(cx);
            let name = w
                .find(format!("name-cell-{}", Uuid::from_u128(59)))
                .bounds()
                .left();
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-650.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            assert_eq!(
                w.find(format!("name-cell-{}", Uuid::from_u128(59)))
                    .bounds()
                    .left(),
                name
            );
            assert_eq!(
                w.find(total).bounds().left(),
                w.find(format!("text-cell-{number}-{}", Uuid::from_u128(59)))
                    .bounds()
                    .left()
            );
        })
        .unwrap();
    }
    pub(in crate::groups) fn visit(
        cx: &mut TestAppContext,
    ) -> (gpui_kit::AnyWindowHandle, Entity<Table>) {
        let (window, table) = super::super::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(window, |_, w, cx| {
            w.activate_window();
            table.update(cx, |table, cx| table.accept_columns(snapshot(240), w, cx))
        })
        .unwrap();
        cx.run_until_parked();
        (window, table)
    }
    #[gpui_kit::test]
    fn text_column_picker_and_failed_create_keep_stable_identity_and_form_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            assert_eq!(w.find("column-search").focused(), Some(true));
            w.input("missing", cx);
            assert!(w.try_find("choose-text-column").is_none());
            w.press("secondary-a", cx);
            w.input("text", cx);
            w.click("choose-text-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Text"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            assert!(
                (w.find("column-form-heading").bounds().size.width - gpui_kit::px(560.)).abs()
                    <= gpui_kit::px(2.)
            );
            assert_eq!(
                w.find("column-name").bounds().size.height,
                gpui_kit::px(42.)
            );
            assert!(
                w.find("column-change-type").bounds().size.width
                    < w.find("column-name").bounds().size.width
            );
            w.press("secondary-a", cx);
            w.input("  Details  ", cx);
            w.click("column-width", cx);
            w.press("secondary-a", cx);
            w.input("240", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            let id = editor.read(cx).id;
            assert_eq!(w.find("column-name").value(), Some("  Details  "));
            assert_eq!(w.find("column-width").value(), Some("240"));
            assert_eq!(w.find("column-create").disabled(), Some(true));
            assert!(w.find("column-review").visible());
            editor.update(cx, |editor, cx| {
                let mut latest = snapshot(240);
                latest.board_revision = 8;
                editor.latest = Some(latest);
                cx.notify();
            });
            w.render_frame(cx);
            w.click("column-use-revision", cx);
            assert_eq!(editor.read(cx).id, id);
            assert_eq!(editor.read(cx).snapshot.board_revision, 8);
            assert!(!editor.read(cx).busy);
            assert!(!editor.read(cx).uncertain);
            assert_eq!(w.find("column-name").value(), Some("  Details  "));
            w.click("column-change-type", cx);
            assert!(w.find("choose-text-column").visible());
            w.click("choose-text-column", cx);
            assert_eq!(w.find("column-width").value(), Some("240"));
            w.click("column-cancel", cx);
            assert!(table.read(cx).columns.editor.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_column_saved_width_is_shared_by_desktop_and_mobile(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        let cell = format!("text-cell-{}-{}", Uuid::from_u128(501), Uuid::from_u128(59));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(cell.clone()).bounds().size.width, gpui_kit::px(239.));
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find(cell.clone()).bounds().size.width, gpui_kit::px(240.));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn narrow_status_tile_and_header_stay_inside_their_column(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            let status = Uuid::from_u128(500);
            let mut read = snapshot(110);
            read.columns[0].width = 110;
            read.columns[0].title = "A very long status column title".into();
            for item in [59, 61] {
                read.cells.push(boardcraft_client::TypedCell {
                    column_id: status,
                    item_id: Uuid::from_u128(item),
                    revision: 1,
                    value: CellValue::Status(Some("Working on it".into())),
                });
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            let header = w.find(format!("column-header-g-a-{status}")).bounds();
            let title = w.find(format!("column-title-g-a-{status}")).bounds();
            let menu = w.find(format!("column-menu-g-a-{status}")).bounds();
            assert!(title.left() >= header.left());
            assert!(title.right() <= header.right());
            assert!(menu.right() <= header.right());
            let tile = w
                .find(format!("status-{status}-{}", Uuid::from_u128(59)))
                .bounds();
            assert!((tile.size.width - header.size.width).abs() <= gpui_kit::px(1.));
            assert!((tile.left() - header.left()).abs() <= gpui_kit::px(1.));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn a_dialog_over_a_group_heading_does_not_start_a_heading_drag(cx: &mut TestAppContext) {
        use gpui_kit::InputEvent as _;
        use gpui_kit::component::WindowExt as _;
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let press = |position, w: &mut Window, cx: &mut gpui_kit::App| {
                w.dispatch_event(
                    gpui_kit::MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers: w.modifiers(),
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                w.draw(cx).clear(cx);
            };
            let release = |position, w: &mut Window, cx: &mut gpui_kit::App| {
                w.dispatch_event(
                    gpui_kit::MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers: w.modifiers(),
                        click_count: 1,
                    }
                    .to_platform_input(),
                    cx,
                );
                w.draw(cx).clear(cx);
            };
            let heading = w.find("heading-g-a").bounds().center();
            press(heading, w, cx);
            assert_eq!(table.read(cx).drag.borrow().source_id(), Some("g-a"));
            release(heading, w, cx);
            assert!(table.read(cx).drag.borrow().source_id().is_none());

            w.click("add-column-g-a", cx);
            w.render_frame(cx);
            table.update(cx, |table, cx| {
                table.open_column_settings(Uuid::from_u128(501), w, cx)
            });
            w.render_frame(cx);
            assert!(w.has_active_dialog(cx));
            press(heading, w, cx);
            assert!(
                table.read(cx).drag.borrow().source_id().is_none(),
                "a dialog press must not start a heading drag"
            );
            release(heading, w, cx);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn header_divider_drag_previews_the_saved_width_and_escape_cancels(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        let cell = format!("text-cell-{}-{}", Uuid::from_u128(501), Uuid::from_u128(59));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let handle = w
                .find(format!("column-resize-g-a-{}", Uuid::from_u128(501)))
                .bounds();
            assert_eq!(w.find(cell.clone()).bounds().size.width, gpui_kit::px(239.));
            table.update(cx, |table, cx| {
                table.begin_column_resize(Uuid::from_u128(501), handle.right(), cx);
                table.move_column_resize(handle.right() + gpui_kit::px(40.), w.rem_size(), cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find(cell.clone()).bounds().size.width, gpui_kit::px(279.));
            table.update(cx, |table, cx| {
                assert!(table.cancel_column_resize(cx));
            });
            w.render_frame(cx);
            assert_eq!(w.find(cell).bounds().size.width, gpui_kit::px(239.));
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_column_uncertain_create_keeps_newer_settings_and_adopts_the_found_revision(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.click("choose-text-column", cx);
            let editor = table.read(cx).columns.editor.clone().unwrap();
            let id = editor.read(cx).id;
            w.click("column-name", cx);
            w.press("secondary-a", cx);
            w.input("Newest details", cx);
            w.click("column-width", cx);
            w.press("secondary-a", cx);
            w.input("240", cx);
            let mut found = snapshot(160);
            found.board_revision = 8;
            let column = found
                .columns
                .iter_mut()
                .find(|column| column.kind == ColumnKind::Text)
                .unwrap();
            column.id = id;
            column.title = "Earlier details".into();
            column.revision = 4;
            column.position = 3;
            found.cells.iter_mut().for_each(|cell| cell.column_id = id);
            found.columns.push(BoardColumn {
                legacy_field: None,
                is_imported_connection: false,
                id: Uuid::from_u128(502),
                title: "Later column".into(),
                kind: ColumnKind::Text,
                position: 9,
                width: 160,
                revision: 1,
                labels: Vec::new(),
                connection_config: None,
                connected_boards: Vec::new(),
                button: None,
                auto_number: None,
                extraction: None,
                progress_tracking: None,
                formula: None,
                mirror: None,
                status_completion: Vec::new(),
            });
            editor.update(cx, |editor, cx| {
                editor.uncertain = true;
                editor.accept_review(found, w, cx);
            });
            w.render_frame(cx);
            assert!(table.read(cx).columns.editor.is_some());
            assert_eq!(w.find("column-name").value(), Some("Newest details"));
            assert_eq!(w.find("column-width").value(), Some("240"));
            assert_eq!(w.find("column-create").disabled(), Some(true));
            w.click("column-use-revision", cx);
            assert_eq!(editor.read(cx).id, id);
            assert_eq!(editor.read(cx).column_revision, 4);
            assert_eq!(editor.read(cx).snapshot.board_revision, 8);
            assert_eq!(
                editor
                    .read(cx)
                    .snapshot
                    .columns
                    .iter()
                    .find(|column| column.id == id)
                    .unwrap()
                    .position,
                3
            );
            assert_eq!(w.find("column-name").value(), Some("Newest details"));
            assert_eq!(w.find("column-width").value(), Some("240"));
            let mut confirmed = editor.read(cx).snapshot.clone();
            let column = confirmed
                .columns
                .iter_mut()
                .find(|column| column.id == id)
                .unwrap();
            column.title = "Newest details".into();
            column.width = 240;
            column.revision = 5;
            editor.update(cx, |editor, cx| editor.accept_review(confirmed, w, cx));
            assert!(table.read(cx).columns.editor.is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn narrow_mobile_pan_contracts_name_and_opens_the_saved_width_text_editor(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(820.)),
        );
        let item = Uuid::from_u128(59);
        let column = Uuid::from_u128(501);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(snapshot(160), w, cx);
            });
            w.render_frame(cx);
            let name = w.find(format!("name-cell-{item}")).bounds();
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-244.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            let frozen = w.find(format!("name-cell-{item}")).bounds();
            assert!(
                frozen.size.width < name.size.width,
                "name {name:?}, frozen {frozen:?}, offset {:?}",
                table.read(cx).scroll.offset()
            );
            let text = w.find(format!("text-cell-{column}-{item}")).bounds();
            assert_eq!(text.size.width, gpui_kit::px(160.));
            let header = w.find(format!("column-header-g-a-{column}")).bounds();
            assert_eq!(header.left(), text.left());
            assert_eq!(header.size.width, text.size.width);
            let left = text.left().max(frozen.right());
            let right = text.right().min(gpui_kit::px(360.));
            assert!(
                right - left >= gpui_kit::px(100.),
                "text {text:?}, frozen {frozen:?}"
            );
            let point = gpui_kit::point((left + right) / 2., text.center().y);
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
            assert_eq!(
                w.find(format!("text-input-{column}-{item}")).focused(),
                Some(true)
            );
            w.input("Mobile text", cx);
            assert_eq!(
                w.find(format!("text-input-{column}-{item}")).value(),
                Some("Mobile text")
            );
            w.press("escape", cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-10_000.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            let frozen = w.find(format!("name-cell-{item}")).bounds();
            let title = w.find(format!("item-{item}")).bounds();
            let viewport = w.find("content-scroll").bounds();
            let add = w.find("add-column-g-a").bounds();
            assert_eq!(frozen.left(), name.left());
            assert!((frozen.size.width - gpui_kit::px(160.)).abs() <= gpui_kit::px(1.));
            assert!(title.left() >= frozen.left());
            assert!(title.right() <= frozen.right());
            assert!(add.left() >= frozen.right());
            assert!(add.right() <= viewport.right());
            assert!(add.size.width >= gpui_kit::px(44.));
            assert!(add.size.height >= gpui_kit::px(44.));
            w.click("add-column-g-a", cx);
            assert!(w.find("choose-text-column").visible());
            w.press("escape", cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn number_values_and_total_are_readable_at_mobile_and_narrow_desktop_pan_positions(
        cx: &mut TestAppContext,
    ) {
        for (width, presentation, left_inset) in [
            (360., UiPresentation::Mobile, 16.),
            (673., UiPresentation::Desktop, 40.),
        ] {
            let (window, table) = visit(cx);
            cx.simulate_window_resize(
                window,
                gpui_kit::size(gpui_kit::px(width), gpui_kit::px(888.)),
            );
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    let groups = serde_json::from_value(serde_json::json!([{"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[{"id":Uuid::from_u128(59),"title":"Ink","revision":1},{"id":Uuid::from_u128(61),"title":"Sketch","revision":1}]}])).unwrap();
                    table.read = MainTableRead::from_response(groups,7,1,true,true).unwrap();
                    table.set_presentation(presentation,cx);
                    table.mount(w,cx);
                    let mut read = number_snapshot(160);
                    read.cells[0].value = CellValue::Number(Some("12.50".into()));
                    read.cells[1].value = CellValue::Number(Some("-2.25".into()));
                    table.accept_columns(read,w,cx);
                });
            }).unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.render_frame(cx);
                let column = Uuid::from_u128(501);
                let name = w
                    .find(format!("name-cell-{}", Uuid::from_u128(59)))
                    .bounds();
                assert_eq!(name.left(), gpui_kit::px(left_inset + 44.));
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(if presentation.is_touch() {
                            -244.
                        } else {
                            -650.
                        }),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                let viewport = w.find("content-scroll").bounds();
                let frozen = w
                    .find(format!("name-cell-{}", Uuid::from_u128(59)))
                    .bounds();
                let header = w.find(format!("column-header-g-a-{column}")).bounds();
                let total = w.find(format!("number-total-g-a-{column}"));
                assert_eq!(total.label(), Some("10.25"));
                assert_eq!(frozen.left(), name.left());
                assert_eq!(header.left(), total.bounds().left());
                assert_eq!(w.find("add-input-g-a").bounds().left(), frozen.left());
                // Shape the actual accepted strings at the root font size,
                // which is at least the cell's compact text size, to check
                // that the whole short value fits in the exposed part.
                let style = w.text_style();
                let font_size = style.font_size.to_pixels(w.rem_size());
                for (item, value) in [
                    (Uuid::from_u128(59), "12.50"),
                    (Uuid::from_u128(61), "-2.25"),
                ] {
                    let cell = w.find(format!("text-cell-{column}-{item}")).bounds();
                    assert_eq!(cell.left(), header.left());
                    assert_eq!(cell.size.width, gpui_kit::px(160.));
                    let text_width = w
                        .text_system()
                        .shape_line(
                            value.to_owned().into(),
                            font_size,
                            &[style.to_run(value.len())],
                            None,
                        )
                        .width;
                    let left = cell.left() + gpui_kit::px(12.);
                    assert!(left >= frozen.right());
                    assert!(left + text_width <= viewport.right());
                    let point = gpui_kit::point(left, cell.center().y);
                    w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
                    w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
                    assert_eq!(
                        w.find(format!("text-input-{column}-{item}")).value(),
                        Some(value)
                    );
                    w.press("escape", cx);
                }
                let total_width = w
                    .text_system()
                    .shape_line("10.25".into(), font_size, &[style.to_run(5)], None)
                    .width;
                assert!(total.bounds().center().x - total_width / 2. >= frozen.right());
                assert!(total.bounds().center().x + total_width / 2. <= viewport.right());
                // The source keeps its 68px tail, so the absolute end is a
                // separate usable position for Add column.
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-10_000.),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                let add = w.find("add-column-g-a").bounds();
                assert!(
                    add.left()
                        >= w.find(format!("name-cell-{}", Uuid::from_u128(59)))
                            .bounds()
                            .right()
                );
                assert!(add.right() <= viewport.right());
                w.click("add-column-g-a", cx);
                assert!(w.find("choose-number-column").visible());
                w.press("escape", cx);
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn narrow_desktop_pan_keeps_names_beside_navigation_and_text_reachable(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::InputEvent as _;
        struct Board {
            navigation: Entity<crate::navigation::Navigation>,
            table: Entity<Table>,
        }
        impl Render for Board {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .flex()
                    .size_full()
                    .child(self.navigation.clone())
                    .child(div().flex_1().min_w_0().h_full().child(self.table.clone()))
            }
        }
        let (_, original) = visit(cx);
        let read = cx.update(|cx| original.read(cx).read.clone());
        let (window, board) = cx.update(|cx| {
            gpui_kit::open_window(
                gpui_kit::WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                        Default::default(),
                        gpui_kit::size(gpui_kit::px(673.), gpui_kit::px(888.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |w, cx| {
                    w.activate_window();
                    let navigation = cx.new(|cx| crate::navigation::Navigation::new(w, cx));
                    let table = cx.new(|cx| {
                        Table::new(
                            session::Session::unavailable(),
                            Uuid::from_u128(201),
                            "Review".into(),
                            read,
                            gpui_kit::ScrollHandle::new(),
                            w,
                            cx,
                        )
                    });
                    table.update(cx, |table, cx| table.accept_columns(snapshot(160), w, cx));
                    cx.new(|_| Board { navigation, table })
                },
            )
            .unwrap()
        });
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let table = board.read(cx).table.clone();
            let item = Uuid::from_u128(61);
            let column = Uuid::from_u128(501);
            let viewport = w.find("content-scroll").bounds();
            let name = w.find(format!("name-cell-{item}")).bounds();
            let selection = w.find("check-group-g-b").bounds();
            assert_eq!(table.read(cx).board_viewport, Some(viewport.size.width));
            assert!(viewport.left() >= gpui_kit::px(72.));
            // Desktop gutter (40), group rail (6) and compact selection lane (38).
            assert_eq!(name.left(), viewport.left() + gpui_kit::px(84.));
            assert!((name.size.width - gpui_kit::px(360.)).abs() <= gpui_kit::px(1.));
            assert!(name.right() < viewport.right());
            // Exercise the normal retained frame path. Kit's scroll helper
            // refreshes the whole window and would hide stale child output.
            w.dispatch_event(
                gpui_kit::ScrollEvent {
                    position: viewport.center(),
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-600.),
                        gpui_kit::px(0.),
                    )),
                    modifiers: w.modifiers(),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
            let frozen = w.find(format!("name-cell-{item}")).bounds();
            let title = w.find(format!("item-{item}")).bounds();
            let text = w.find(format!("text-cell-{column}-{item}")).bounds();
            assert_eq!(frozen.left(), name.left());
            assert_eq!(w.find("check-group-g-b").bounds().left(), selection.left());
            assert!((frozen.size.width - gpui_kit::px(160.)).abs() <= gpui_kit::px(1.));
            assert!(title.left() >= frozen.left());
            assert!(title.right() <= frozen.right());
            assert!(w.find(format!("item-{item}")).visible());
            let checkbox = w.find(format!("check-{item}"));
            assert!(checkbox.visible());
            assert!(checkbox.bounds().left() >= viewport.left());
            assert_eq!(text.size.width, gpui_kit::px(160.));
            assert!(text.left() >= frozen.right());
            assert!(text.right() <= viewport.right());
            assert!(w.find("add-column-g-b").bounds().right() <= viewport.right());
            let click = |position, click_count, w: &mut Window, cx: &mut gpui_kit::App| {
                w.dispatch_event(
                    gpui_kit::MouseDownEvent {
                        button: gpui_kit::MouseButton::Left,
                        position,
                        modifiers: w.modifiers(),
                        click_count,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                w.draw(cx).clear(cx);
                w.dispatch_event(
                    gpui_kit::MouseUpEvent {
                        button: gpui_kit::MouseButton::Left,
                        position,
                        modifiers: w.modifiers(),
                        click_count,
                    }
                    .to_platform_input(),
                    cx,
                );
                w.draw(cx).clear(cx);
            };
            click(text.center(), 1, w, cx);
            assert_eq!(
                w.find(format!("text-input-{column}-{item}")).focused(),
                Some(true)
            );
            let select_all =
                gpui_kit::Keystroke::parse_with_os("secondary-a", cx.platform_info().os).unwrap();
            w.dispatch_event(
                gpui_kit::KeyDownEvent {
                    keystroke: select_all.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
            w.dispatch_event(
                gpui_kit::KeyUpEvent {
                    keystroke: select_all,
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
            assert_eq!(w.find(format!("name-cell-{item}")).bounds(), frozen);
            assert!(w.find(format!("item-{item}")).visible());
            assert!(w.find(format!("check-{item}")).visible());
            click(w.find(format!("check-{item}")).bounds().center(), 1, w, cx);
            assert!(table.read(cx).selection.contains(&item));
            click(w.find(format!("item-{item}")).bounds().center(), 2, w, cx);
            assert!(
                table
                    .read(cx)
                    .rows
                    .get(&item)
                    .unwrap()
                    .read(cx)
                    .is_editing()
            );
            w.press("escape", cx);
            w.click(format!("text-cell-{column}-{item}"), cx);
            assert_eq!(
                w.find(format!("text-input-{column}-{item}")).focused(),
                Some(true)
            );
            w.input("Narrow desktop text", cx);
            assert_eq!(
                w.find(format!("text-input-{column}-{item}")).value(),
                Some("Narrow desktop text")
            );
            w.press("escape", cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn narrow_width_shrink_at_scroll_limit_keeps_frozen_name(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(820.)),
        );
        let original = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(UiPresentation::Mobile, cx);
                    table.accept_columns(snapshot(480), w, cx);
                });
                w.render_frame(cx);
                w.render_frame(cx);
                let item = Uuid::from_u128(59);
                let original = w.find(format!("name-cell-{item}")).bounds().left();
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-10_000.),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                assert_eq!(
                    w.find(format!("name-cell-{item}")).bounds().left(),
                    original
                );
                let previous_max = table.read(cx).scroll.max_offset().x;
                table.update(cx, |table, cx| table.accept_columns(snapshot(160), w, cx));
                w.render_frame(cx);
                assert!(table.read(cx).scroll.max_offset().x < previous_max);
                original
            })
            .unwrap();
        cx.update_window(window, |_, w, cx| {
            assert!(w.simulate_next_frame(cx) > 0);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(
                w.find(format!("name-cell-{}", Uuid::from_u128(59)))
                    .bounds()
                    .left(),
                original
            );
            assert_eq!(w.simulate_next_frame(cx), 0);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn narrow_resize_at_scroll_limit_keeps_frozen_name(cx: &mut TestAppContext) {
        let (window, table) = visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(820.)),
        );
        let original = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(UiPresentation::Mobile, cx)
                });
                w.render_frame(cx);
                w.render_frame(cx);
                let name = w
                    .find(format!("name-cell-{}", Uuid::from_u128(59)))
                    .bounds()
                    .left();
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-10_000.),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                assert_eq!(
                    w.find(format!("name-cell-{}", Uuid::from_u128(59)))
                        .bounds()
                        .left(),
                    name
                );
                name
            })
            .unwrap();
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(673.), gpui_kit::px(820.)),
        );
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert!(w.simulate_next_frame(cx) > 0);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(
                w.find(format!("name-cell-{}", Uuid::from_u128(59)))
                    .bounds()
                    .left(),
                original
            );
            assert_eq!(w.simulate_next_frame(cx), 0);
        })
        .unwrap();
    }
}
