//! A selected-board visit: drafts and gestures here, accepted records at the host.
use crate::{BoardFindDock, BoardSelectionBar, BoardToolbar, HeadingDrag, UiPresentation};
use crate::{
    automation::{
        AutomationButtonLookupFailed, AutomationButtonLookupReady, AutomationClosed,
        AutomationItemOpened, AutomationPanel, AutomationSessionRejected,
    },
    board_view::{NameRow, OpenItemRequest, Rename},
    session,
};
use boardcraft_client::{
    ArchiveRead, ChangeEvent, ChangeKind, ColumnTable, EditError, GroupSelection, ItemReorder,
    MainTableRead, RootAction, SavedItem, SelectionAction, StatusTable, TableCommand, TableWindow,
    UserDateFormat, ViewFilters,
};
use gpui_kit::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Task, TestSupportExt, WeakEntity, Window,
    assets::IconName,
    base::{Disableable, ElementExt},
    component::{
        ActiveTheme, Sizable, WindowExt,
        button::Button,
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::{Scrollbar, ScrollbarMode},
    },
    div,
    prelude::FluentBuilder,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    time::Duration,
};
use uuid::Uuid;
mod columns;
pub(crate) use columns::extraction::MAX_TEXT as MAX_EXTRACTION_TEXT;
mod connections;
mod editor;
pub(crate) mod files;
mod gestures;
mod labels;
mod map;
mod progress_tracking;
mod recovery;
mod rename;
mod row_windows;
mod status_column;
#[cfg(all(test, not(target_family = "wasm")))]
mod tests;
mod text_cell;
mod views;
pub(crate) use columns::time_tracking::timer_tick;
use editor::{Editor, Kind, Phase};
use rename::FailedRename;
use status_column::StatusColumn;
pub(crate) use text_cell::{hour_caption, open_document_column};
pub use views::new_visual_settings;

/// Field-display date caption shared with [`crate::item_value`].
pub(crate) fn date_caption(value: &str, year: bool, format: UserDateFormat) -> String {
    text_cell::date_caption(value, year, format)
}

pub struct AccessLost(pub EditError);
impl EventEmitter<AccessLost> for Table {}
#[non_exhaustive]
pub struct OpenActivity {
    pub board: Uuid,
    /// `None` opens the board-wide activity log.
    pub item: Option<Uuid>,
    pub title: String,
}
impl EventEmitter<OpenActivity> for Table {}
pub(crate) struct AutomationVisibilityChanged;
impl EventEmitter<AutomationVisibilityChanged> for Table {}
/// A board destination requested by a linked-item preview, not an item-details route.
pub struct OpenBoard(pub Uuid);
impl EventEmitter<OpenBoard> for Table {}
/// The mobile item screen requested by a row or its Updates command.
pub struct OpenItem {
    pub board: Uuid,
    pub item: Uuid,
    pub title: String,
}
impl EventEmitter<OpenItem> for Table {}
/// Open the shared item screen with its Updates tab selected.
pub struct OpenUpdates {
    pub board: Uuid,
    pub item: Uuid,
    pub title: String,
}
impl EventEmitter<OpenUpdates> for Table {}
pub struct OpenLinkedItem {
    pub board: Uuid,
    pub item: Uuid,
    pub title: String,
}
impl EventEmitter<OpenLinkedItem> for Table {}
pub(crate) struct OpenLinkedItemExternally {
    pub board: Uuid,
    pub item: Uuid,
}
impl EventEmitter<OpenLinkedItemExternally> for Table {}
/// The saved view the user chose; the workspace carries it in the destination.
pub struct OpenView(pub Uuid);
impl EventEmitter<OpenView> for Table {}
pub struct TableHome;
impl EventEmitter<TableHome> for Table {}
pub(crate) struct OpenItemImport;
impl EventEmitter<OpenItemImport> for Table {}
struct Entry {
    input: Entity<InputState>,
    proposed: Uuid,
    saving: bool,
    notice: &'static str,
    uncertain: bool,
    retry: bool,
    _events: Subscription,
}

/// A just-archived or just-deleted selection, offered through the existing
/// lifecycle restore endpoints. Revisions are the post-transition values.
#[derive(Clone)]
struct SelectionUndo {
    deleted: bool,
    items: Vec<(Uuid, i64)>,
    board_revision: i64,
}

/// One reverse lifecycle command per restored root, each advancing the board
/// revision the same way the archive/delete did.
fn selection_undo_commands(undo: &SelectionUndo) -> Vec<TableCommand> {
    let action = if undo.deleted {
        RootAction::RestoreDeleted
    } else {
        RootAction::Restore
    };
    undo.items
        .iter()
        .enumerate()
        .map(|(index, (id, revision))| TableCommand::Root {
            id: *id,
            operation: Uuid::new_v4(),
            board_revision: undo.board_revision + index as i64,
            revision: *revision,
            action: action.clone(),
        })
        .collect()
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ItemEntryDraft {
    id: Uuid,
    title: String,
}

struct ItemEntryDrafts {
    key: String,
    raw: Option<String>,
    stored: BTreeMap<String, ItemEntryDraft>,
    changed: BTreeMap<String, Option<ItemEntryDraft>>,
    queued_create: Option<String>,
    pending: bool,
    unavailable: bool,
}

type StoredItemEntries = BTreeMap<String, ItemEntryDraft>;

async fn read_item_entry_drafts(
    binding: &session::Session,
    key: String,
) -> Result<(Option<String>, StoredItemEntries), ()> {
    let raw = binding.read_label_draft(key).await?;
    let drafts: StoredItemEntries = raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| ())?
        .unwrap_or_default();
    if drafts.iter().any(|(group, draft)| {
        draft.id.is_nil() || (draft.title.is_empty() && !group.starts_with("kanban:"))
    }) {
        return Err(());
    }
    Ok((raw, drafts))
}

async fn write_item_entry_drafts(
    binding: &session::Session,
    key: &str,
    mut raw: Option<String>,
    before: StoredItemEntries,
    changed: &BTreeMap<String, Option<ItemEntryDraft>>,
) -> Result<(Option<String>, StoredItemEntries), ()> {
    let mut stored = before.clone();
    for _ in 0..3 {
        let mut wanted = stored.clone();
        for (group, replacement) in changed {
            let current = stored.get(group);
            if current != before.get(group) && current != replacement.as_ref() {
                return Err(());
            }
            if let Some(draft) = replacement {
                wanted.insert(group.clone(), draft.clone());
            } else {
                wanted.remove(group);
            }
        }
        if wanted == stored {
            return Ok((raw, stored));
        }
        let encoded = (!wanted.is_empty())
            .then(|| serde_json::to_string(&wanted))
            .transpose()
            .map_err(|_| ())?;
        if binding
            .update_label_draft(key.into(), raw, encoded.clone())
            .await?
        {
            return Ok((encoded, wanted));
        }
        (raw, stored) = read_item_entry_drafts(binding, key.into()).await?;
    }
    Err(())
}

pub struct Table {
    binding: session::Session,
    presentation: crate::UiPresentation,
    safe_bottom: gpui_kit::Pixels,
    dock_visible: bool,
    host_busy: bool,
    board: Uuid,
    board_name: String,
    view_name: Option<String>,
    map_view: Option<Entity<map::ViewScreen>>,
    pub(crate) automation_panel: Option<Entity<AutomationPanel>>,
    _automation_subscription: Option<Subscription>,
    automation_events: Vec<Subscription>,
    automation_focus: FocusHandle,
    read: MainTableRead,
    presented_groups: Option<Vec<boardcraft_client::MainTableGroup>>,
    accepted_table_query: Option<boardcraft_client::TableViewQuery>,
    row_windows: row_windows::RowWindows,
    status: StatusColumn,
    columns: columns::Columns,
    view_filters: ViewFilters,
    saved_views: Option<Entity<views::ViewsDialog>>,
    views_open: bool,
    views_focus: FocusHandle,
    rows: HashMap<Uuid, Entity<NameRow>>,
    entries: HashMap<String, Entry>,
    entry_drafts: Option<ItemEntryDrafts>,
    selection: Vec<Uuid>,
    selection_records: HashMap<Uuid, SavedItem>,
    selection_groups: HashMap<String, HashSet<Uuid>>,
    selection_resolved: bool,
    selection_boards: Vec<(Uuid, String)>,
    exporting_selection: bool,
    selection_export_error: Option<String>,
    anchor: Option<Uuid>,
    folds: HashMap<String, bool>,
    /// Parent rows whose subitem block is open in this visit.
    subitem_open: HashSet<Uuid>,
    subitem_entries: HashMap<Uuid, Entry>,
    pending: bool,
    reconcile: bool,
    message: &'static str,
    editor: Option<Entity<Editor>>,
    recovery: Option<Entity<recovery::RecoveryDialog>>,
    undo_group: Option<(String, String, i64)>,
    undo_selection: Option<SelectionUndo>,
    drag: Rc<RefCell<HeadingDrag>>,
    row_drags: HashMap<String, Rc<RefCell<HeadingDrag>>>,
    focus: FocusHandle,
    archive_focus: FocusHandle,
    duplicate_focus: FocusHandle,
    delete_focus: FocusHandle,
    convert_focus: FocusHandle,
    move_focus: FocusHandle,
    scroll: gpui_kit::ScrollHandle,
    board_viewport: Option<gpui_kit::Pixels>,
    request: Option<Task<()>>,
    saves: Vec<Task<()>>,
    /// The newest peer refresh; an older in-flight read must not apply over it.
    external_generation: u64,
    /// Coalesce a burst of peer events into one authorized board read.
    external_in_flight: bool,
    failed_renames: Vec<FailedRename>,
    subscriptions: Vec<Subscription>,
    search: Entity<InputState>,
    result_search: String,
    search_invalid: bool,
    search_failed: bool,
    search_task: Option<Task<()>>,
    projection_dirty: bool,
    chrome_revision: u64,
    last_append: Option<Uuid>,
    queued_entries: HashSet<String>,
    changing_items: HashSet<Uuid>,
    _search_events: Subscription,
    dock_focus: FocusHandle,
    _dock_focus_events: Subscription,
}
impl Table {
    pub fn new(
        binding: session::Session,
        board: Uuid,
        board_name: String,
        read: MainTableRead,
        scroll: gpui_kit::ScrollHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search"));
        let search_events = cx.subscribe_in(&search, w, |t, _, event, w, cx| {
            if matches!(event, InputEvent::Change) {
                t.search_changed(w, cx);
            } else if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                cx.notify();
            }
        });
        let dock_focus = cx.focus_handle();
        let owner = cx.weak_entity();
        let dock_focus_events = w.on_focus_out(&dock_focus, cx, move |_, _, cx| {
            let _ = owner.update(cx, |_: &mut Table, cx| cx.notify());
        });
        let columns = columns::Columns::new(w, cx);
        let mut table = Self {
            binding,
            presentation: crate::UiPresentation::default(),
            safe_bottom: gpui_kit::px(0.),
            dock_visible: crate::UiPresentation::default() == UiPresentation::Mobile,
            host_busy: false,
            board,
            board_name,
            view_name: None,
            map_view: None,
            automation_panel: None,
            _automation_subscription: None,
            automation_events: Vec::new(),
            automation_focus: cx.focus_handle().tab_stop(true),
            read,
            presented_groups: None,
            accepted_table_query: None,
            row_windows: row_windows::RowWindows::default(),
            status: StatusColumn::new(cx),
            columns,
            view_filters: ViewFilters::default(),
            saved_views: None,
            views_open: false,
            views_focus: cx.focus_handle().tab_stop(true),
            rows: HashMap::new(),
            entries: HashMap::new(),
            entry_drafts: None,
            selection: Vec::new(),
            selection_records: HashMap::new(),
            selection_groups: HashMap::new(),
            selection_resolved: false,
            selection_boards: Vec::new(),
            exporting_selection: false,
            selection_export_error: None,
            anchor: None,
            folds: HashMap::new(),
            subitem_open: HashSet::new(),
            subitem_entries: HashMap::new(),
            pending: false,
            reconcile: false,
            message: "",
            editor: None,
            recovery: None,
            undo_group: None,
            undo_selection: None,
            drag: Rc::new(RefCell::new(HeadingDrag::default())),
            row_drags: HashMap::new(),
            focus: cx.focus_handle(),
            archive_focus: cx.focus_handle().tab_stop(true),
            duplicate_focus: cx.focus_handle().tab_stop(true),
            delete_focus: cx.focus_handle().tab_stop(true),
            convert_focus: cx.focus_handle().tab_stop(true),
            move_focus: cx.focus_handle().tab_stop(true),
            scroll,
            board_viewport: None,
            request: None,
            saves: Vec::new(),
            external_generation: 0,
            external_in_flight: false,
            failed_renames: Vec::new(),
            subscriptions: Vec::new(),
            search,
            result_search: String::new(),
            search_invalid: false,
            search_failed: false,
            search_task: None,
            projection_dirty: false,
            chrome_revision: 0,
            last_append: None,
            queued_entries: HashSet::new(),
            changing_items: HashSet::new(),
            _search_events: search_events,
            dock_focus,
            _dock_focus_events: dock_focus_events,
        };
        table.mount(w, cx);
        #[cfg(not(test))]
        if !table.read.is_name_only() {
            table.load_saved_views(w, cx);
        }
        table
    }

    pub fn set_presentation(&mut self, presentation: UiPresentation, cx: &mut Context<Self>) {
        self.presentation = presentation;
        self.dock_visible = presentation == UiPresentation::Mobile;
        if let Some(map) = &self.map_view {
            map.update(cx, |map, cx| map.set_presentation(presentation, cx));
        }
        for row in self.rows.values() {
            row.update(cx, |row, cx| row.set_presentation(presentation, cx));
        }
        self.configure_text_cells(cx);
        cx.notify();
    }

    pub(crate) fn set_safe_bottom(&mut self, bottom: gpui_kit::Pixels, cx: &mut Context<Self>) {
        let bottom = bottom.max(gpui_kit::px(0.));
        if self.safe_bottom != bottom {
            self.safe_bottom = bottom;
            if let Some(dialog) = &self.recovery {
                dialog.update(cx, |_, cx| cx.notify());
            }
            cx.notify();
        }
    }

    pub(crate) fn cancel_row_windows(&mut self) {
        self.row_windows.invalidate();
    }

    pub(crate) fn is_name_only(&self) -> bool {
        self.read.is_name_only()
    }

    pub(crate) fn is_editable(&self) -> bool {
        self.read.is_editable()
    }

    pub(crate) fn item_import_source(
        &self,
    ) -> Option<(&MainTableRead, &boardcraft_client::ColumnTable)> {
        let columns = self.columns.accepted.as_ref()?;
        (self.read.is_manageable() && columns.can_manage).then_some((&self.read, columns))
    }

    /// The active groups and columns the Integrate editor offers as
    /// destinations. Read from the accepted table snapshot so the dialog never
    /// presents a group or column the board no longer has.
    #[expect(
        clippy::type_complexity,
        reason = "The Integrate editor consumes the two accepted destination lists directly"
    )]
    pub(crate) fn integration_destinations(
        &self,
    ) -> (
        Vec<(String, String)>,
        Vec<(uuid::Uuid, String, boardcraft_client::ColumnKind)>,
    ) {
        let groups = self
            .read
            .groups()
            .iter()
            .map(|group| (group.id().to_owned(), group.name().to_owned()))
            .collect();
        let columns = self
            .columns
            .accepted
            .as_ref()
            .map(|table| {
                table
                    .columns
                    .iter()
                    .map(|column| (column.id, column.title.clone(), column.kind))
                    .collect()
            })
            .unwrap_or_default();
        (groups, columns)
    }

    fn has_unloaded_rows(&self) -> bool {
        self.presented_groups()
            .iter()
            .any(|group| group.items().len() < group.item_count())
    }

    #[cfg(test)]
    pub(crate) fn set_column_structure(
        &mut self,
        columns: boardcraft_client::ColumnTable,
        first_window: Option<row_windows::InitialRows>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_entry_drafts(columns.actor_id, w, cx);
        self.binding
            .accept_user_presentation(columns.actor_id, columns.user_presentation.clone());
        self.columns.accepted = Some(columns);
        self.begin_row_windows(first_window, None, w, cx);
    }

    pub(crate) async fn saved_view_snapshot(
        binding: &session::Session,
        board: Uuid,
        view: &boardcraft_client::SavedView,
    ) -> Result<
        (
            MainTableRead,
            Option<ColumnTable>,
            Option<boardcraft_client::TableWindow>,
        ),
        EditError,
    > {
        let query = boardcraft_client::TableViewQuery::saved(Some(view.id));
        let (read, columns) = session::read_table_structure(binding, board, &query).await?;
        let first = if let Some(columns) = columns
            .as_ref()
            .filter(|_| read.is_structure() && view.kind == boardcraft_client::ViewKind::Table)
        {
            row_windows::first_table_view_window(binding, board, &query, &read, columns).await?
        } else {
            None
        };
        Ok((read, columns, first))
    }

    pub(crate) fn replace_view_read(&mut self, read: MainTableRead) {
        self.read = read;
    }

    /// The saved view shown on this board, or the unfiltered table.
    pub(crate) fn view_label(&self) -> &str {
        self.view_name.as_deref().unwrap_or("Main table")
    }

    /// Only these table properties are rendered outside the table itself.
    pub(crate) fn workspace_controls(&self, cx: &App) -> impl PartialEq + use<> {
        (
            self.chrome_revision,
            self.is_name_only(),
            self.is_editable(),
            self.read.is_manageable(),
            self.item_import_source().is_some(),
            self.busy(),
            self.is_busy(cx),
            self.views_open,
            self.view_name.clone(),
            self.map_view.as_ref().map(|view| view.entity_id()),
            self.automation_panel
                .as_ref()
                .map(|panel| panel.entity_id()),
        )
    }

    fn notify_chrome(&mut self, cx: &mut Context<Self>) {
        self.chrome_revision = self.chrome_revision.wrapping_add(1);
        cx.notify();
    }

    pub(crate) fn set_search_placeholder(
        &mut self,
        placeholder: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search
            .update(cx, |input, cx| input.set_placeholder(placeholder, w, cx));
    }

    pub(crate) fn set_host_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.host_busy = busy;
        for row in self.rows.values() {
            row.update(cx, |row, cx| row.set_blocked(busy, cx));
        }
        self.configure_text_cells(cx);
        cx.notify();
    }

    /// This shared dock is available on every host, independently of the layout.
    pub fn set_dock_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.dock_visible = visible;
        cx.notify();
    }

    /// The accepted title for a mounted row, used when a notification opens
    /// the phone item screen before that row has been tapped.
    pub(crate) fn item_title(&self, item: Uuid, cx: &App) -> Option<String> {
        self.rows
            .get(&item)
            .map(|row| row.read(cx).accepted_title().to_owned())
    }

    pub(crate) fn focus_item(&mut self, item: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.automation_panel.take().is_some() {
            cx.emit(AutomationVisibilityChanged);
        }
        self._automation_subscription = None;
        self.automation_events.clear();
        if !self.rows.contains_key(&item) {
            self.message = "This item is no longer on the active board.";
            cx.notify();
            return;
        }
        if !self.matches_search(item, cx) {
            self.search_task = None;
            self.search
                .update(cx, |input, cx| input.set_value("", w, cx));
            self.apply_view_filters(ViewFilters::default(), w, cx);
        }
        if let Some(group) = self
            .presented_groups()
            .iter()
            .find(|group| group.items().iter().any(|row| row.id == item))
        {
            self.folds.insert(group.id().to_owned(), false);
        }
        self.clear_selection();
        self.selection.push(item);
        if let Some(row) = self.rows.get(&item) {
            row.update(cx, |row, cx| row.focus(w, cx));
        }
        cx.notify();
    }

    pub(crate) fn external_change(
        &mut self,
        event: ChangeEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.board_id != self.board {
            return;
        }
        // The create acknowledgement already refreshes this visit. Its feed
        // echo can arrive either before or after the HTTP response.
        if event.kind == ChangeKind::ItemCreated && self.last_append == Some(event.item_id) {
            self.last_append = None;
            return;
        }
        if event.kind == ChangeKind::CellChanged
            && event
                .cell
                .as_ref()
                .is_some_and(|cell| self.status.expects_cell(cell))
        {
            // The authoritative read follows the write, including automation.
            return;
        }
        if event.kind == ChangeKind::CellChanged
            && self
                .map_view
                .as_ref()
                .is_none_or(|view| view.read(cx).is_table())
            && let Some(cell) = event.cell
            && cell.item_id == event.item_id
            && let Ok(cell) = cell.checked()
            && self.apply_live_cell(cell, w, cx)
        {
            return;
        }
        if matches!(
            event.kind,
            ChangeKind::CellChanged | ChangeKind::ItemRenamed
        ) && self.accepted_table_query.is_some()
        {
            self.refresh_item_derived(event.item_id, 1, None, w, cx);
            return;
        }
        if let Some(view) = &self.map_view
            && !view.read(cx).is_table()
            && matches!(
                event.kind,
                ChangeKind::CellChanged | ChangeKind::ItemRenamed | ChangeKind::ItemCreated
            )
        {
            view.update(cx, |view, cx| view.refresh_items(w, cx));
            return;
        }
        if self.accepted_table_query.is_some() {
            if event.kind == ChangeKind::BoardChanged {
                self.load_saved_views(w, cx);
            }
            self.refresh_projection(w, cx);
            return;
        }
        if self.map_view.is_some() {
            self.reload(w, cx);
            return;
        }
        match event.kind {
            ChangeKind::ItemRenamed => self.external_name_change(event.item_id, w, cx),
            // A value edit changes one item's cells; do not remount the board.
            ChangeKind::CellChanged => {
                self.refresh_group_summaries(w, cx);
                self.external_cell_change(event.item_id, w, cx);
            }
            // A structural write is a freshness hint: re-read the board and
            // columns. This is the SignalR equivalent — no board data is in
            // the event.
            ChangeKind::BoardChanged | ChangeKind::ItemCreated => self.external_board_change(w, cx),
            ChangeKind::ProfileTitleChanged
            | ChangeKind::MyWorkPreferences
            | ChangeKind::NotificationsChanged
            | ChangeKind::NotificationDelivered(_) => {}
        }
    }

    fn external_name_change(&mut self, item: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let (binding, board) = (self.binding.clone(), self.board);
        let executor = cx.background_executor().clone();
        self.saves.retain(|request| !request.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            // Read through the ordinary authorization route, including viewers.
            let read = session::table(&binding, board, &executor).await;
            let _ = table.update(cx, |table, cx| table.finish_external_change(item, read, cx));
        }));
    }

    /// A peer's accepted value edit. Read that row and the message's cell
    /// snapshot, then update only this item's cells; rows, scroll, folds and
    /// every other item stay untouched.
    fn external_cell_change(&mut self, item: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.saves.retain(|request| !request.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            let (saved, columns) = futures::join!(
                session::table_item(&binding, board, item),
                session::read_columns(&binding, board, &executor),
            );
            let status = match &columns {
                Ok(columns)
                    if columns
                        .columns
                        .iter()
                        .any(|column| column.kind == boardcraft_client::ColumnKind::Status) =>
                {
                    session::read_status(&binding, board, &executor).await.ok()
                }
                _ => None,
            };
            let _ = table.update_in(cx, |table, w, cx| match (saved, columns) {
                (Ok(saved), Ok(columns)) => {
                    table.finish_external_cell(item, saved, columns, status, w, cx)
                }
                (Err(error), _) | (_, Err(error)) => {
                    table.report(&error, cx);
                    if matches!(error, EditError::PermissionDenied | EditError::Missing) {
                        cx.emit(AccessLost(error));
                    }
                }
            });
        }));
    }

    fn finish_external_cell(
        &mut self,
        item: Uuid,
        saved: SavedItem,
        columns: ColumnTable,
        status: Option<StatusTable>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if columns.board_revision != self.read.revision() {
            // A structural write slipped in between the row and cell reads;
            // fall back to the in-place structural refresh.
            self.external_board_change(w, cx);
            return;
        }
        let changed_columns: Vec<Uuid> = columns
            .cells
            .iter()
            .filter(|cell| cell.item_id == item)
            .map(|cell| cell.column_id)
            .collect();
        self.apply_external_row(item, &saved, cx);
        self.merge_external_item(item, columns, w, cx);
        if let Some(status) = status {
            // Status cells render from this snapshot, not from the column
            // cells; merge only its newer accepted values.
            self.status.accept(status, cx);
        }
        // Mirrors on other rows read this item's cells, so an item-only merge
        // must refresh them or they keep a stale rollup until a reload.
        self.refresh_mirror_dependents_for_columns(self.board, item, &changed_columns, w, cx);
        cx.notify();
    }

    /// Adopt a peer's newer title/revision for one row, without disturbing a
    /// row that is being edited locally.
    fn apply_external_row(&mut self, item: Uuid, saved: &SavedItem, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(&item) else {
            return;
        };
        if self.pending
            || self.host_busy
            || row.read(cx).is_editing()
            || row.read(cx).has_request()
            || self
                .failed_renames
                .iter()
                .any(|failure| failure.item() == item)
        {
            return;
        }
        if self.read.accept_item_name(saved) {
            row.update(cx, |row, cx| row.sync(saved, self.read.is_editable(), cx));
        }
    }

    /// Re-read the whole visible board after a peer's accepted write. The read
    /// is the same authorized snapshot the board opened with, so filtered and
    /// windowed visits keep their shape. Only the newest request applies.
    fn external_board_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.accepted_table_query.is_some() {
            self.project_table_view(w, cx);
            return;
        }
        self.external_generation = self.external_generation.wrapping_add(1);
        if self.external_in_flight {
            // The running read will notice the newer generation and repeat.
            return;
        }
        self.external_in_flight = true;
        let generation = self.external_generation;
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        let windowed = self.read.is_structure();
        let projected = self.read.search_revision().is_some();
        let stage_values = self.read.is_structure() || self.row_windows.used();
        let name_only = self.read.is_name_only();
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        self.saves.retain(|request| !request.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            let mut attempts = 0;
            let result = loop {
                let result = if name_only {
                    session::table(&binding, board, &executor)
                        .await
                        .map(|read| (read, None, None))
                } else if windowed && projected {
                    row_windows::filtered_snapshot(&binding, board, &search, &filters)
                        .await
                        .map(|(read, columns, first)| (read, Some((columns, None)), first))
                } else if windowed {
                    row_windows::refresh_structure(&binding, board, &search)
                        .await
                        .map(|(read, columns)| (read, columns.map(|columns| (columns, None)), None))
                } else if stage_values {
                    row_windows::refresh_snapshot(&binding, board, &executor)
                        .await
                        .map(|(read, columns, status)| (read, Some((columns, status)), None))
                } else {
                    session::table(&binding, board, &executor)
                        .await
                        .map(|read| (read, None, None))
                };
                // A write between the snapshot and its columns is retried, not
                // surfaced as a reload message.
                if matches!(result, Err(EditError::Conflict)) && attempts < 3 {
                    attempts += 1;
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    continue;
                }
                break result;
            };
            let _ = table.update_in(cx, |table, w, cx| {
                table.external_in_flight = false;
                if table.external_generation != generation {
                    // A newer accepted change arrived while this read ran.
                    table.external_board_change(w, cx);
                    return;
                }
                match result {
                    Ok((read, staged, first)) => {
                        table.finish_external_board(read, staged, first, w, cx)
                    }
                    Err(error) => {
                        table.report(&error, cx);
                        if matches!(error, EditError::PermissionDenied | EditError::Missing) {
                            cx.emit(AccessLost(error));
                        }
                    }
                }
            });
        }));
    }

    fn finish_external_board(
        &mut self,
        mut read: MainTableRead,
        staged: Option<(ColumnTable, Option<StatusTable>)>,
        first: Option<TableWindow>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A local row may already carry a newer accepted title than this
        // snapshot; keep it. Drafts stay in their own editors.
        for accepted in self
            .presented_groups()
            .iter()
            .flat_map(|group| group.items())
        {
            read.accept_item_name(accepted);
        }
        self.read = read;
        let folds = self.folds.clone();
        self.mount_snapshot(staged, first, w, cx);
        // Folding is this visit's own state; a peer's write must not unfold it.
        self.folds = folds;
        self.message = "";
        cx.notify();
    }

    fn finish_external_change(
        &mut self,
        item: Uuid,
        read: Result<MainTableRead, EditError>,
        cx: &mut Context<Self>,
    ) {
        let read = match read {
            Ok(read) => read,
            Err(error) => {
                self.report(&error, cx);
                if matches!(error, EditError::PermissionDenied | EditError::Missing) {
                    cx.emit(AccessLost(error));
                }
                return;
            }
        };
        let Some(row) = self.rows.get(&item) else {
            return;
        };
        if self.pending
            || self.host_busy
            || row.read(cx).is_editing()
            || row.read(cx).has_request()
            || self
                .failed_renames
                .iter()
                .any(|failure| failure.item() == item)
        {
            return;
        }
        let Some(saved) = read
            .groups()
            .iter()
            .flat_map(|group| group.items())
            .find(|saved| saved.id == item)
        else {
            return;
        };
        if self.read.accept_item_name(saved) {
            row.update(cx, |row, cx| row.sync(saved, self.read.is_editable(), cx));
            cx.notify();
        }
    }

    pub(crate) fn dismiss_map_overlay(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.map_view
            .as_ref()
            .is_some_and(|map| map.update(cx, |map, cx| map.dismiss_overlay(w, cx)))
    }

    pub(crate) fn prepare_map_navigation_back(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.views_open || w.has_active_sheet(cx) || w.has_active_dialog(cx) {
            return false;
        }
        self.map_view
            .as_ref()
            .is_some_and(|map| map.update(cx, |map, cx| map.prepare_navigation_back(cx)))
    }

    pub(crate) fn dismiss_top(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.recovery.take().is_some() {
            w.close_dialog(cx);
            cx.notify();
            return true;
        }
        if self.dismiss_mirror(w, cx) {
            return true;
        }
        if self.dismiss_time_history(w, cx) {
            return true;
        }
        if self.dismiss_extraction(w, cx) {
            return true;
        }
        if self.dismiss_connections(w, cx) {
            return true;
        }
        if self.dismiss_files(w, cx) {
            return true;
        }
        if self.dismiss_views(w, cx) || self.dismiss_map_overlay(w, cx) {
            return true;
        }
        if self.host_busy
            || self.pending
            || self.status.is_saving()
            || self.text_pending(cx)
            || self.rows.values().any(|row| row.read(cx).has_request())
        {
            return true;
        }
        let dragging = self.drag.borrow().is_held()
            || self.row_drags.values().any(|drag| drag.borrow().is_held());
        if dragging {
            self.drag.borrow_mut().cancel();
            for drag in self.row_drags.values() {
                drag.borrow_mut().cancel();
            }
            cx.notify();
            return true;
        }
        if let Some(panel) = &self.automation_panel {
            panel.update(cx, |panel, cx| {
                panel.dismiss(cx);
                panel.focus_first(w, cx);
            });
            return true;
        }
        if self.status.labels_active() {
            self.leave_status_labels(w, cx);
            return true;
        }
        if self.columns.editor.is_some() {
            return self.close_column_form(w, cx);
        }
        if self.editor.is_some() {
            if !self.pending {
                self.close_editor(w, cx);
            }
            return true;
        }
        for row in self.rows.values() {
            if row.update(cx, |row, cx| row.dismiss(w, cx)) {
                return true;
            }
        }
        for cell in self.columns.text.values() {
            if cell.update(cx, |cell, cx| cell.cancel(w, cx)) {
                return true;
            }
        }
        if self.columns.picker.is_some() || self.status.picker_open() {
            w.dispatch_action(Box::new(gpui_kit::base::actions::Cancel), cx);
            return true;
        }
        false
    }

    fn find_dock(&self, w: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.dock_focus.contains_focused(w, cx)
            || self.search.read(cx).focus_handle(cx).is_focused(w);
        BoardFindDock::new(&self.search)
            .track_focus(&self.dock_focus)
            .busy(self.search_task.is_some())
            .disabled(
                self.busy()
                    || self.read.saved_view().is_some_and(|view| {
                        view.kind == boardcraft_client::ViewKind::Table && view.settings.is_none()
                    }),
            )
            .focused(focused)
            .clear(
                Button::new("mobile-find-clear").on_click(cx.listener(|t, _, w, cx| {
                    t.search.update(cx, |input, cx| {
                        input.set_value("", w, cx);
                        input.focus(w, cx);
                    });
                    t.search_changed(w, cx);
                })),
            )
            .cancel(
                Button::new("mobile-find-cancel").on_click(cx.listener(|t, _, w, cx| {
                    t.search.update(cx, |input, cx| input.set_value("", w, cx));
                    t.search_changed(w, cx);
                    t.focus.focus(w, cx);
                })),
            )
            .home(
                Button::new("mobile-find-home")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(TableHome))),
            )
            .when(!self.read.is_name_only(), |dock| {
                dock.filters(
                    Button::new("mobile-board-filters")
                        .on_click(cx.listener(|t, _, w, cx| t.open_filters(w, cx))),
                )
            })
    }
    fn search_changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.read.saved_view().is_some_and(|view| {
            view.kind == boardcraft_client::ViewKind::Table && view.settings.is_none()
        }) {
            return;
        }
        let filters = self.view_filters.clone();
        self.project_view(filters, Duration::from_millis(250), w, cx);
    }

    fn apply_view_filters(&mut self, filters: ViewFilters, w: &mut Window, cx: &mut Context<Self>) {
        self.project_view(filters, Duration::ZERO, w, cx);
    }

    fn project_view(
        &mut self,
        filters: ViewFilters,
        delay: Duration,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.search.read(cx).value().to_string();
        let invalid = query.encode_utf16().count() > 240;
        if let Some(map) = &self.map_view {
            self.search_task = None;
            self.search_invalid = invalid;
            if !invalid {
                self.result_search = query.trim().to_owned();
                self.view_filters = filters.clone();
                map.update(cx, |map, cx| {
                    map.set_query(query.trim().to_owned(), filters, delay, w, cx)
                });
            }
            cx.notify();
            return;
        }
        let windowed = self.read.is_structure();
        let query = if windowed {
            query.trim().to_owned()
        } else {
            query.trim().to_lowercase()
        };
        let project =
            !invalid && windowed && (query != self.window_search() || filters != self.view_filters);
        self.search_task = None;
        self.search_failed = false;
        if delay.is_zero() && !project {
            self.search_invalid = invalid;
            if !windowed {
                self.view_filters = filters;
                if !invalid {
                    self.result_search = query;
                }
                self.cancel_result_drag();
            }
            cx.notify();
            return;
        }
        let (binding, board) = (self.binding.clone(), self.board);
        self.search_task = Some(cx.spawn_in(w, async move |table, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let snapshot = if project {
                Some(row_windows::filtered_snapshot(&binding, board, &query, &filters).await)
            } else {
                None
            };
            let _ = table.update_in(cx, |table, w, cx| {
                table.search_task = None;
                table.search_invalid = invalid;
                match snapshot {
                    Some(Ok((read, columns, first)))
                        if table.read.is_structure()
                            && !table.busy_except_filter()
                            && !table.status.is_saving()
                            && !table.text_pending(cx)
                            && !table.rows.values().any(|row| row.read(cx).has_request())
                            && table.search_is_current(&read, first.as_ref()) =>
                    {
                        let selection = std::mem::take(&mut table.selection);
                        let selection_records = std::mem::take(&mut table.selection_records);
                        let anchor = table.anchor.take();
                        let search_changed = table.result_search != query;
                        table.result_search = query;
                        table.view_filters = filters;
                        table.read = read;
                        table.mount_snapshot(Some((columns, None)), first, w, cx);
                        table.selection = selection;
                        table.selection_records = selection_records;
                        table.anchor = anchor;
                        if search_changed {
                            table.scroll.set_offset(gpui_kit::point(
                                table.scroll.offset().x,
                                gpui_kit::px(0.),
                            ));
                        }
                    }
                    Some(Err(
                        error @ (EditError::PermissionDenied
                        | EditError::SessionRejected
                        | EditError::Missing),
                    )) => {
                        cx.emit(AccessLost(error));
                    }
                    Some(_) => table.search_failed = true,
                    None if !invalid => table.result_search = query,
                    None => {}
                }
                if !invalid && !table.search_failed {
                    table.cancel_result_drag();
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn cancel_result_drag(&self) {
        self.drag.borrow_mut().cancel();
        for drag in self.row_drags.values() {
            drag.borrow_mut().cancel();
        }
    }

    fn window_search(&self) -> &str {
        if self.read.search_revision().is_some() {
            &self.result_search
        } else {
            ""
        }
    }

    fn search_is_current(
        &self,
        read: &MainTableRead,
        first: Option<&boardcraft_client::TableWindow>,
    ) -> bool {
        read.revision() >= self.read.revision()
            && read.view_revision() >= self.read.view_revision()
            && first.is_none_or(|first| {
                first.items.iter().all(|result| {
                    !self
                        .presented_groups()
                        .iter()
                        .flat_map(|g| g.items())
                        .any(|old| old.id == result.id && old.revision > result.revision)
                })
            })
    }

    fn matches_search(&self, id: Uuid, cx: &App) -> bool {
        if self.read.is_structure() {
            return self.row_windows.item_ordinal(id).is_some();
        }
        self.matches_view_filters(id)
            && (self.result_search.is_empty()
                || self.rows.get(&id).is_some_and(|row| {
                    row.read(cx)
                        .accepted_title()
                        .to_lowercase()
                        .contains(&self.result_search.to_lowercase())
                }))
    }

    fn matching_order(&self, cx: &App) -> Vec<Uuid> {
        let order = self.order();
        if self.read.is_structure() {
            return order;
        }
        order
            .into_iter()
            .filter(|id| self.matches_search(*id, cx))
            .collect()
    }

    fn match_count(&self, cx: &App) -> usize {
        if self.read.is_structure() {
            self.presented_groups()
                .iter()
                .map(|group| group.item_count())
                .sum()
        } else {
            self.matching_order(cx).len()
        }
    }

    fn new_item_available(&self, cx: &App) -> bool {
        !self.busy()
            && self.read.is_editable()
            && ((self.result_search.is_empty() && self.view_filters == ViewFilters::default())
                || self.match_count(cx) > 0)
            && self.presented_groups().iter().any(|group| {
                !self.folded(group.id(), group.is_collapsed())
                    && (self.view_filters.group_ids.is_empty()
                        || self
                            .view_filters
                            .group_ids
                            .iter()
                            .any(|id| id == group.id()))
                    && self
                        .table_entry_group(group.id())
                        .is_some_and(|id| self.entries.contains_key(&id))
            })
    }

    fn focus_new_item(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.new_item_available(cx) {
            return;
        }
        if let Some(group) = self.presented_groups().iter().find(|group| {
            !self.folded(group.id(), group.is_collapsed())
                && (self.view_filters.group_ids.is_empty()
                    || self
                        .view_filters
                        .group_ids
                        .iter()
                        .any(|id| id == group.id()))
        }) && let Some(entry) = self
            .table_entry_group(group.id())
            .and_then(|id| self.entries.get(&id))
        {
            entry.input.update(cx, |input, cx| input.focus(w, cx));
        }
    }

    pub(crate) fn automation_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("board-automate")
            .icon(IconName::Zap)
            .label("Automate")
            .track_focus(&self.automation_focus)
            .disabled(self.busy())
            .on_click(cx.listener(|table, _, w, cx| table.open_automation(w, cx)))
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let group = cx.weak_entity();
        let tools = cx.weak_entity();
        let manageable = self.read.is_manageable();
        let can_import = self.item_import_source().is_some();
        let busy = self.busy();
        let search_readonly = self.read.saved_view().is_some_and(|view| {
            view.kind == boardcraft_client::ViewKind::Table && view.settings.is_none()
        });
        let view_blocked = self.view_actions_blocked(cx);
        let reload_blocked =
            self.pending || self.rows.values().any(|row| row.read(cx).has_request());
        if self.read.is_name_only() {
            return BoardToolbar::new()
                .presentation(self.presentation)
                .search_disabled(busy)
                .when(!self.dock_visible, |toolbar| {
                    toolbar.search(&self.search, "board-search-input")
                });
        }
        BoardToolbar::new()
            .presentation(self.presentation)
            .search_disabled(busy || search_readonly)
            .new_item(
                Button::new("new-item")
                    .disabled(busy || !self.read.is_editable())
                    .on_click(cx.listener(|t, _, w, cx| t.focus_new_item(w, cx))),
            )
            .new_item_options(
                BoardToolbar::new_item_options_trigger("new-item-options")
                    .disabled(busy)
                    .dropdown_menu(move |menu, _, _| {
                        let group = group.clone();
                        let import = group.clone();
                        menu.item(
                            PopupMenuItem::new("New group of items")
                                .disabled(!manageable)
                                .on_click(move |_, w, cx| {
                                    let _ = group.update(cx, |t, cx| t.open_add_group(w, cx));
                                }),
                        )
                        .item(
                            PopupMenuItem::new("Import items")
                                .disabled(!can_import)
                                .on_click(move |_, _, cx| {
                                    let _ = import.update(cx, |_, cx| cx.emit(OpenItemImport));
                                }),
                        )
                    }),
            )
            .when(!self.dock_visible, |toolbar| {
                toolbar.search(&self.search, "board-search-input")
            })
            .filters(self.filter_trigger(view_blocked, cx))
            .tools(
                BoardToolbar::tools_trigger("board-tools-menu")
                    .disabled(self.pending || self.editor.is_some())
                    .dropdown_menu(move |menu, _, _| {
                        let add = tools.clone();
                        let reload = tools.clone();
                        let recovery = tools.clone();
                        let column = tools.clone();
                        let activity = tools.clone();
                        menu.item(
                            PopupMenuItem::new("Add group")
                                .disabled(busy || !manageable)
                                .on_click(move |_, w, cx| {
                                    let _ = add.update(cx, |t, cx| t.open_add_group(w, cx));
                                }),
                        )
                        .item(
                            PopupMenuItem::new("Add column")
                                .disabled(busy || !manageable)
                                .on_click(move |_, w, cx| {
                                    let _ = column.update(cx, |table, cx| {
                                        table.open_column_picker_dialog(w, cx)
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new("Reload board")
                                .disabled(reload_blocked)
                                .on_click(move |_, w, cx| {
                                    let _ = reload.update(cx, |t, cx| t.reload(w, cx));
                                }),
                        )
                        .item(PopupMenuItem::new("Activity log").disabled(busy).on_click(
                            move |_, _, cx| {
                                let _ = activity.update(cx, |t, cx| {
                                    cx.emit(OpenActivity {
                                        board: t.board,
                                        item: None,
                                        title: "Activity Log".into(),
                                    });
                                });
                            },
                        ))
                        .item(
                            PopupMenuItem::new("Archived & deleted content")
                                .disabled(busy)
                                .on_click(move |_, w, cx| {
                                    let _ =
                                        recovery.update(cx, |t, cx| t.open_archived_content(w, cx));
                                }),
                        )
                    }),
            )
    }

    pub(crate) fn set_selection_boards(&mut self, boards: Vec<(Uuid, String)>) {
        self.selection_boards = boards;
    }

    fn selection_bar(&self, cx: &mut Context<Self>) -> BoardSelectionBar {
        let editing_blocked = self.exact_commands_blocked(cx) || !self.read.is_editable();
        BoardSelectionBar::new(self.selection.len())
            .compact(self.presentation.is_touch())
            .status_controls(self.bulk_status_controls(cx))
            .duplicate(
                Button::new("duplicate-selected")
                    .track_focus(&self.duplicate_focus)
                    .disabled(editing_blocked)
                    .on_click(cx.listener(|t, _, w, cx| {
                        t.duplicate_focus.focus(w, cx);
                        t.open_editor(Kind::DuplicateSelection, w, cx);
                    })),
            )
            .export(
                Button::new("export-selected")
                    .disabled(self.exporting_selection)
                    .on_click(cx.listener(|t, _, w, cx| t.export_selection(w, cx))),
                self.exporting_selection,
                self.selection_export_error.as_deref(),
            )
            .archive(
                Button::new("archive-selected")
                    .track_focus(&self.archive_focus)
                    .disabled(self.exact_commands_blocked(cx) || !self.read.is_manageable())
                    .on_click(cx.listener(|t, _, w, cx| {
                        t.archive_focus.focus(w, cx);
                        t.open_editor(Kind::ArchiveSelection, w, cx)
                    })),
            )
            .delete(
                Button::new("delete-selected")
                    .track_focus(&self.delete_focus)
                    .disabled(self.exact_commands_blocked(cx) || !self.read.is_manageable())
                    .on_click(cx.listener(|t, _, w, cx| {
                        t.delete_focus.focus(w, cx);
                        t.open_editor(Kind::DeleteSelection, w, cx)
                    })),
            )
            .convert(
                Button::new("convert-selected")
                    .track_focus(&self.convert_focus)
                    .disabled(editing_blocked)
                    .on_click(cx.listener(|t, _, w, cx| {
                        t.convert_focus.focus(w, cx);
                        t.open_editor(Kind::ConvertSelection, w, cx);
                    })),
            )
            .move_to(
                Button::new("move-selected")
                    .track_focus(&self.move_focus)
                    .disabled(editing_blocked)
                    .on_click(cx.listener(|t, _, w, cx| {
                        t.move_focus.focus(w, cx);
                        t.open_editor(Kind::MoveSelection, w, cx)
                    })),
            )
            .clear(
                Button::new("clear-selected")
                    .disabled(self.pending || self.status.bulk_labels_active())
                    .on_click(cx.listener(|t, _, w, cx| {
                        t.clear_selection();
                        t.reset_bulk_status_choice();
                        t.search.update(cx, |input, cx| input.focus(w, cx));
                        cx.notify();
                    })),
            )
    }

    fn export_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.exporting_selection || self.selection.is_empty() {
            return;
        }
        self.exporting_selection = true;
        self.selection_export_error = None;
        let binding = self.binding.clone();
        let ids = self.selection.clone();
        let board = self.board;
        let filename = format!("{}.csv", self.board_name);
        cx.spawn_in(w, async move |table, cx| {
            let result = match binding.export_selection(board, ids.clone()).await {
                Ok(bytes) => {
                    let download = session::FileDownload::new(filename, "text/csv".into(), bytes);
                    let Ok(save) = table
                        .update_in(cx, |table, _, cx| table.binding.save_download(cx, download))
                    else {
                        return;
                    };
                    save.await
                }
                Err(error) => Err(error),
            };
            let _ = table.update_in(cx, |table, _, cx| {
                table.exporting_selection = false;
                if table.selection == ids {
                    table.selection_export_error = result.err();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn order(&self) -> Vec<Uuid> {
        self.presented_groups()
            .iter()
            .flat_map(|g| g.items().iter().map(|r| r.id))
            .collect()
    }
    fn local_folds(&mut self, ids: &[String], collapsed: bool) {
        for id in ids {
            self.folds.insert(id.clone(), collapsed);
        }
    }
    fn folded(&self, id: &str, accepted: bool) -> bool {
        self.folds.get(id).copied().unwrap_or(accepted)
    }
    fn mount_rows(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.selection_resolved = false;
        self.selection_groups.clear();
        if self.read.is_editable() && !self.table_is_derived(cx) {
            self.folds.clear();
        }
        let available = self.order();
        self.selection.retain(|id| available.contains(id));
        self.selection_records.clear();
        if self.anchor.is_some_and(|id| !available.contains(&id)) {
            self.anchor = None;
        }
        let windowed = self.read.is_structure();
        self.rows.retain(|id, row| {
            let row = row.read(cx);
            available.contains(id) || row.has_request() || (windowed && row.is_editing())
        });
        let physical_groups = self
            .read
            .groups()
            .iter()
            .map(|group| group.id().to_owned())
            .collect::<Vec<_>>();
        self.entries.retain(|id, _| physical_groups.contains(id));
        self.subscriptions.clear();
        self.row_drags.clear();
        self.drag = Rc::new(RefCell::new(HeadingDrag::new(
            self.presented_groups()
                .iter()
                .map(|g| g.id().to_owned().into()),
        )));
        for group in self.presented_groups().to_vec() {
            self.row_drags.insert(
                group.id().into(),
                Rc::new(RefCell::new(HeadingDrag::new(
                    group.items().iter().map(|r| r.id.to_string().into()),
                ))),
            );
            let entry_group = self.table_entry_group(group.id());
            if let Some(entry_group) =
                entry_group.filter(|id| !self.entries.contains_key(id) && !self.read.is_name_only())
            {
                let draft = self
                    .entry_drafts
                    .as_ref()
                    .and_then(|drafts| drafts.stored.get(&entry_group));
                let input = cx.new(|cx| {
                    let input = InputState::new(w, cx).placeholder("+ Add item");
                    match draft {
                        Some(draft) => input.default_value(draft.title.clone()),
                        None => input,
                    }
                });
                let proposed = draft.map_or_else(Uuid::new_v4, |draft| draft.id);
                let id = entry_group.clone();
                let events = cx.subscribe_in(&input, w, move |t, _, event, w, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        t.create(&id, w, cx);
                    } else if matches!(event, InputEvent::Change) {
                        if let Some(entry) = t.entries.get_mut(&id) {
                            entry.notice = "";
                            entry.retry = false;
                        }
                        t.record_entry_draft(&id, w, cx);
                        cx.notify();
                    } else if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                        cx.notify();
                    }
                });
                self.entries.insert(
                    entry_group,
                    Entry {
                        input,
                        proposed,
                        saving: false,
                        notice: "",
                        uncertain: false,
                        retry: false,
                        _events: events,
                    },
                );
            }
            for saved in group.items() {
                self.retain_name_row(saved, w, cx);
            }
        }
        cx.notify();
    }
    fn mount(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.mount_rows(w, cx);
        #[cfg(not(test))]
        if !self.read.is_name_only() && !self.read.is_structure() {
            self.load_status(w, cx);
            self.load_columns(w, cx);
        }
        cx.notify();
    }

    fn load_entry_drafts(&mut self, actor: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if actor.is_nil() || !self.read.is_editable() {
            return;
        }
        let key = format!("item-entry:{actor}:{}", self.board);
        if self
            .entry_drafts
            .as_ref()
            .is_some_and(|drafts| drafts.key == key)
        {
            return;
        }
        if self.entry_drafts.is_some() {
            for entry in self.entries.values_mut() {
                entry
                    .input
                    .update(cx, |input, cx| input.set_value("", w, cx));
                entry.proposed = Uuid::new_v4();
                entry.notice = "";
                entry.uncertain = false;
                entry.retry = false;
            }
        }
        self.entry_drafts = Some(ItemEntryDrafts {
            key: key.clone(),
            raw: None,
            stored: BTreeMap::new(),
            changed: self
                .entries
                .iter()
                .filter_map(|(group, entry)| {
                    let title = entry.input.read(cx).value();
                    (!title.is_empty()).then(|| {
                        (
                            group.clone(),
                            Some(ItemEntryDraft {
                                id: entry.proposed,
                                title: title.to_string(),
                            }),
                        )
                    })
                })
                .collect(),
            queued_create: None,
            pending: true,
            unavailable: false,
        });
        let binding = self.binding.clone();
        cx.spawn_in(w, async move |table, cx| {
            let loaded = read_item_entry_drafts(&binding, key.clone()).await;
            let _ = table.update_in(cx, |table, w, cx| {
                let Some(drafts) = table
                    .entry_drafts
                    .as_mut()
                    .filter(|drafts| drafts.key == key)
                else {
                    return;
                };
                drafts.pending = false;
                match loaded {
                    Ok((raw, stored)) => {
                        for (group, draft) in &stored {
                            if !drafts.changed.contains_key(group)
                                && let Some(entry) = table.entries.get_mut(group)
                                && entry.input.read(cx).value().is_empty()
                                && !entry.uncertain
                            {
                                entry.input.update(cx, |input, cx| {
                                    input.set_value(draft.title.clone(), w, cx)
                                });
                                entry.proposed = draft.id;
                            }
                        }
                        drafts.raw = raw;
                        drafts.stored = stored;
                    }
                    Err(()) => drafts.unavailable = true,
                }
                table.persist_entry_drafts(w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn record_entry_draft(&mut self, group: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(drafts) = &mut self.entry_drafts
            && let Some(entry) = self.entries.get(group)
        {
            let title = entry.input.read(cx).value();
            drafts.changed.insert(
                group.to_owned(),
                (!title.is_empty()).then(|| ItemEntryDraft {
                    id: entry.proposed,
                    title: title.to_string(),
                }),
            );
        }
        self.persist_entry_drafts(w, cx);
    }

    fn persist_entry_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(drafts) = self.entry_drafts.as_mut().filter(|drafts| !drafts.pending) else {
            return;
        };
        if drafts.unavailable {
            for group in drafts.changed.keys() {
                if let Some(entry) = self.entries.get_mut(group)
                    && entry.notice.is_empty()
                    && !entry.input.read(cx).value().is_empty()
                {
                    entry.notice = "The item draft could not be retained. Keep this editor open until it is saved.";
                }
            }
            self.queued_entries.clear();
            return;
        }
        if drafts.changed.is_empty() {
            for group in std::mem::take(&mut self.queued_entries) {
                self.retry_create(&group, w, cx);
            }
            return;
        }
        let (key, expected) = (drafts.key.clone(), drafts.raw.clone());
        let stored = drafts.stored.clone();
        let changed = drafts.changed.clone();
        let binding = self.binding.clone();
        drafts.pending = true;
        cx.spawn_in(w, async move |table, cx| {
            let written = write_item_entry_drafts(&binding, &key, expected, stored, &changed).await;
            let _ = table.update_in(cx, |table, w, cx| {
                let Some(drafts) = table
                    .entry_drafts
                    .as_mut()
                    .filter(|drafts| drafts.key == key)
                else {
                    return;
                };
                drafts.pending = false;
                if let Ok((raw, wanted)) = written {
                    drafts.raw = raw;
                    drafts.stored = wanted;
                    drafts
                        .changed
                        .retain(|group, draft| changed.get(group) != Some(draft));
                } else {
                    drafts.unavailable = true;
                }
                table.persist_entry_drafts(w, cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn mount_snapshot(
        &mut self,
        values: Option<(ColumnTable, Option<StatusTable>)>,
        first: Option<boardcraft_client::TableWindow>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((columns, status)) = values {
            self.mount_rows(w, cx);
            self.accept_columns(columns, w, cx);
            self.status.replace_snapshot(status, &mut self.pending, cx);
            self.begin_row_windows(None, first, w, cx);
        } else {
            self.mount(w, cx);
        }
    }
    fn retain_name_row(
        &mut self,
        saved: &boardcraft_client::SavedItem,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self
            .rows
            .entry(saved.id)
            .or_insert_with(|| {
                cx.new(|cx| NameRow::new(saved.clone(), self.read.is_editable(), w, cx))
            })
            .clone();
        row.update(cx, |r, cx| r.sync(saved, self.read.is_editable(), cx));
        row.update(cx, |r, cx| {
            r.set_presentation(self.presentation, cx);
            r.set_blocked(self.host_busy, cx);
        });
        self.subscriptions
            .push(cx.subscribe_in(&row, w, |t, _, intent: &Rename, w, cx| {
                t.rename(intent.clone(), w, cx)
            }));
        self.subscriptions.push(cx.subscribe_in(
            &row,
            w,
            |t, _, request: &OpenItemRequest, _, cx| {
                let title = t
                    .rows
                    .get(&request.item)
                    .map_or_else(String::new, |row| row.read(cx).accepted_title().to_owned());
                cx.emit(OpenItem {
                    board: t.board,
                    item: request.item,
                    title,
                });
            },
        ));
        self.subscriptions
            .push(cx.observe(&row, |_, _, cx| cx.notify()));
    }
    fn busy(&self) -> bool {
        self.busy_except_filter()
    }

    fn busy_except_filter(&self) -> bool {
        self.host_busy
            || self.pending
            || (self.accepted_table_query.is_none() && !self.queued_entries.is_empty())
            || self.reconcile
            || self.editor.is_some()
            || self.views_open
            || self.status.labels_active()
            || self.columns.editor.is_some()
            || self.columns.files_open
            || self.columns.connections_open
            || self.extraction_open()
    }
    fn has_name_work(&self, cx: &App) -> bool {
        self.rows.values().any(|row| {
            let row = row.read(cx);
            row.is_editing() || row.has_request()
        })
    }
    fn has_entry_draft(&self, cx: &App) -> bool {
        self.entries
            .values()
            .any(|entry| !entry.input.read(cx).value().is_empty() || entry.uncertain)
    }
    fn view_actions_blocked(&self, cx: &App) -> bool {
        self.busy()
            || self.status.blocks_view_changes()
            || self.has_name_work(cx)
            || self.text_work(cx)
            || self.mirror_write_active(cx)
            || self.time_write_active()
    }
    pub(crate) fn is_busy(&self, cx: &App) -> bool {
        self.view_switch_blocked(cx) || self.has_entry_draft(cx)
    }

    pub(crate) fn view_switch_blocked(&self, cx: &App) -> bool {
        self.view_actions_blocked(cx) || self.automation_panel.is_some()
    }
    fn report(&mut self, error: &EditError, cx: &mut Context<Self>) {
        self.message = match error {
            EditError::Conflict => "Board changed elsewhere. Reload before choosing again.",
            EditError::InvalidDraft => "Change rejected. Correct the draft.",
            EditError::PermissionDenied => "Change denied. Reload to check current access.",
            EditError::Missing => "Record unavailable. Reload the board.",
            EditError::SessionRejected => "Session ended",
            EditError::HostFault | EditError::AccessUnavailable => {
                "Change refused. Try again or reload the board."
            }
            _ => "Result unconfirmed. Reload before choosing again.",
        };
        if error == &EditError::SessionRejected {
            cx.emit(AccessLost(*error));
        }
        cx.notify();
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn item_options(
        &self,
        menu: PopupMenu,
        weak: WeakEntity<Table>,
        item_id: Uuid,
        title: String,
        subitem: bool,
        editable: bool,
        manageable: bool,
        visual_view: Option<Uuid>,
    ) -> PopupMenu {
        let activity = weak.clone();
        let activity_title = title.clone();
        let updates = PopupMenuItem::new("Open updates").on_click(move |_, _, cx| {
            let _ = activity.update(cx, |t, cx| {
                cx.emit(OpenUpdates {
                    board: t.board,
                    item: item_id,
                    title: activity_title.clone(),
                });
            });
        });
        let copy = weak.clone();
        let copy_link = PopupMenuItem::new(if visual_view.is_some() {
            "Copy item link"
        } else {
            "Copy link to item"
        })
        .on_click(move |_, _, cx| {
            let _ = copy.update(cx, |t, cx| {
                let text = if visual_view.is_some() {
                    t.binding.item_link(t.board, visual_view, item_id)
                } else {
                    format!("/web/boards/{}/pulses/{}", t.board, item_id)
                };
                t.binding.write_text_to_clipboard(text, cx);
            });
        });
        let open = weak.clone();
        let open_title = title.clone();
        let open_item = PopupMenuItem::new(if visual_view.is_some() {
            "Open item"
        } else {
            "Open item in new tab"
        })
        .on_click(move |_, _, cx| {
            let _ = open.update(cx, |t, cx| {
                if visual_view.is_some() {
                    if t.presentation.is_touch() {
                        cx.emit(OpenItem {
                            board: t.board,
                            item: item_id,
                            title: open_title.clone(),
                        });
                    } else {
                        cx.emit(OpenLinkedItem {
                            board: t.board,
                            item: item_id,
                            title: open_title.clone(),
                        });
                    }
                } else {
                    t.binding.open_external_url(
                        &format!("/web/boards/{}/pulses/{}", t.board, item_id),
                        session::ExternalUrlTarget::NewWindow,
                        cx,
                    );
                }
            });
        });
        let add = weak.clone();
        let add_subitem = PopupMenuItem::new("Add subitem")
            .disabled(subitem || !editable)
            .on_click(move |_, w, cx| {
                let _ = add.update(cx, |t, cx| t.open_subitem_entry(item_id, w, cx));
            });
        let duplicate = weak.clone();
        let duplicate_item = PopupMenuItem::new("Duplicate")
            .disabled(!editable)
            .on_click(move |_, w, cx| {
                let _ = duplicate.update(cx, |t, cx| {
                    t.edit_item_selection(item_id, Kind::DuplicateSelection, w, cx)
                });
            });
        let moving = weak.clone();
        let move_item =
            PopupMenuItem::new("Move to")
                .disabled(!editable)
                .on_click(move |_, w, cx| {
                    let _ = moving.update(cx, |t, cx| {
                        t.edit_item_selection(item_id, Kind::MoveSelection, w, cx)
                    });
                });
        let convert = weak.clone();
        let convert_item = PopupMenuItem::new(if subitem {
            "Convert to item"
        } else {
            "Convert to subitem"
        })
        .disabled(!editable)
        .on_click(move |_, w, cx| {
            let _ = convert.update(cx, |t, cx| {
                t.edit_item_selection(item_id, Kind::ConvertSelection, w, cx)
            });
        });
        let export = weak.clone();
        let export_item = PopupMenuItem::new("Export").on_click(move |_, w, cx| {
            let _ = export.update(cx, |t, cx| t.export_item(item_id, w, cx));
        });
        let archive = weak.clone();
        let archive_item = PopupMenuItem::new("Archive")
            .disabled(!manageable)
            .on_click(move |_, w, cx| {
                let _ =
                    archive.update(cx, |t, cx| t.open_editor(Kind::ArchiveRoot(item_id), w, cx));
            });
        let delete = weak.clone();
        let delete_item = PopupMenuItem::element(move |_, cx| {
            div()
                .id(key(format!("item-delete-{item_id}")))
                .role(Role::MenuItem)
                .aria_label("Delete")
                .test_support()
                .text_color(cx.theme().danger)
                .child("Delete")
        })
        .disabled(!manageable)
        .on_click(move |_, w, cx| {
            let _ = delete.update(cx, |t, cx| {
                t.edit_item_selection(item_id, Kind::DeleteSelection, w, cx)
            });
        });
        if visual_view.is_some() {
            let id_copy = weak.clone();
            let id_item =
                PopupMenuItem::new(format!("Item ID: {item_id}")).on_click(move |_, _, cx| {
                    let _ = id_copy.update(cx, |t, cx| {
                        t.binding.write_text_to_clipboard(item_id.to_string(), cx);
                    });
                });
            let name_copy = weak;
            let name_item = PopupMenuItem::new("Copy name").on_click(move |_, _, cx| {
                let _ = name_copy.update(cx, |t, cx| {
                    t.binding.write_text_to_clipboard(title.clone(), cx);
                });
            });
            menu.item(id_item)
                .item(open_item)
                .item(move_item)
                .item(duplicate_item)
                .item(name_item)
                .item(copy_link)
                .item(add_subitem)
                .item(archive_item)
                .item(delete_item)
        } else {
            menu.item(updates)
                .item(copy_link)
                .item(open_item)
                .item(add_subitem)
                .item(duplicate_item)
                .item(move_item)
                .item(convert_item)
                .item(export_item)
                .item(archive_item)
                .item(delete_item)
        }
    }

    pub(super) fn accept_kanban_report(&mut self, report: &boardcraft_client::VisualReport) {
        if report.board_id != self.board {
            return;
        }
        self.read
            .accept_visual_report_revision(report.board_revision);
        for card in &report.cards {
            self.selection_records.insert(
                card.id,
                SavedItem {
                    id: card.id,
                    group_id: Some(card.group_id.clone()),
                    title: card.name.clone(),
                    revision: card.revision,
                    parent_item_id: None,
                    update_count: 0,
                },
            );
            self.selection_groups
                .entry(card.group_id.clone())
                .or_default()
                .insert(card.id);
        }
    }

    pub(super) fn kanban_item_menu(
        &mut self,
        menu: PopupMenu,
        card: &boardcraft_client::VisualItem,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        self.selection_records.insert(
            card.id,
            SavedItem {
                id: card.id,
                group_id: Some(card.group_id.clone()),
                title: card.name.clone(),
                revision: card.revision,
                parent_item_id: None,
                update_count: 0,
            },
        );
        self.selection_groups
            .entry(card.group_id.clone())
            .or_default()
            .insert(card.id);
        self.item_options(
            menu,
            cx.weak_entity(),
            card.id,
            card.name.clone(),
            false,
            self.read.is_editable(),
            self.read.is_manageable(),
            self.map_view
                .as_ref()
                .map(|screen| screen.read(cx).view_id()),
        )
    }

    pub(super) fn kanban_change_status(
        &mut self,
        card: &boardcraft_client::VisualItem,
        column: Uuid,
        label: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || !self.read.is_editable()
            || card.status_label_id == label
            || !self.status.begin_card_write(card, column, label.clone())
        {
            return;
        }
        let (binding, board, item, revision) =
            (self.binding.clone(), self.board, card.id, card.revision);
        cx.spawn_in(w, async move |table, cx| {
            let result = session::save_cell(
                &binding,
                board,
                column,
                item,
                &boardcraft_client::CellEdit {
                    revision,
                    value: boardcraft_client::CellValue::Status(label),
                },
                cx.background_executor(),
            )
            .await;
            let _ = table.update_in(cx, |table, w, cx| {
                table.status.finish_card_write(item);
                if let Err(error) = result {
                    table.report(&error, cx);
                    table.message =
                        "Status not confirmed. Review the current value before choosing again.";
                }
                if let Some(screen) = &table.map_view {
                    screen.update(cx, |screen, cx| screen.refresh_items(w, cx));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.load_saved_views(w, cx);
        if self.table_view_query(cx).is_some()
            && self
                .map_view
                .as_ref()
                .is_none_or(|screen| screen.read(cx).is_table())
        {
            self.project_table_view(w, cx);
            return;
        }
        if let Some(map) = &self.map_view {
            map.update(cx, |map, cx| map.reload(w, cx));
            return;
        }
        if self.pending || self.rows.values().any(|row| row.read(cx).has_request()) {
            return;
        }
        self.row_windows.invalidate();
        self.pending = true;
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        let windowed = self.read.is_structure();
        let uncertain: Vec<_> = self
            .entries
            .iter()
            .filter(|&(_group, entry)| entry.uncertain)
            .map(|(group, entry)| (group.clone(), entry.proposed))
            .collect();
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        let projected = self.read.search_revision().is_some();
        let stage_values = self.read.is_structure() || self.row_windows.used();
        self.request = Some(cx.spawn_in(w, async move |t, cx| {
            let result = if windowed && projected {
                row_windows::filtered_snapshot(&binding, board, &search, &filters).await
                    .map(|(read, columns, first)| (read, Some((columns, None)), first))
            } else if windowed {
                row_windows::refresh_structure(&binding, board, &search).await
                    .map(|(read, columns)| (read, columns.map(|columns| (columns, None)), None))
            } else if stage_values {
                row_windows::refresh_snapshot(&binding, board, &executor).await
                    .map(|(read, columns, status)| (read, Some((columns, status)), None))
            } else {
                session::table(&binding, board, &executor).await.map(|read| (read, None, None))
            };
            let mut outcomes = Vec::new();
            if result.is_ok() {
                for (group, id) in uncertain {
                    outcomes.push((group, session::table_item(&binding, board, id).await));
                }
            }
            let _ = t.update_in(cx, |t, w, cx| {
                t.pending = false;
                match result {
                    Ok((read, _, first)) if projected && !t.search_is_current(&read, first.as_ref()) => {
                        t.report(&EditError::Conflict, cx);
                    }
                    Ok((mut read, staged_values, first)) => {
                        for accepted in t.presented_groups().iter().flat_map(|group| group.items()) {
                            read.accept_item_name(accepted);
                        }
                        t.undo_group = None;
                        t.undo_selection = None;
                        for (group, outcome) in outcomes {
                            if let Some(entry) = t.entries.get_mut(&group) {
                                match outcome {
                                    Ok(_) => {
                                        entry.uncertain = false;
                                        t.discard_create(&group, w, cx);
                                    }
                                    Err(EditError::Missing) => {
                                        entry.uncertain = false;
                                        entry.retry = true;
                                        entry.notice = "No saved item was found. Check the draft before retrying.";
                                    }
                                    Err(error @ (EditError::SessionRejected | EditError::PermissionDenied)) => {
                                        cx.emit(AccessLost(error));
                                    }
                                    Err(_) => (),
                                }
                            }
                        }
                        t.read = read;
                        t.reconcile = t.entries.values().any(|entry| entry.uncertain);
                        t.message = "";
                        t.mount_snapshot(staged_values, first, w, cx);
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::Missing)) => cx.emit(AccessLost(error)),
                    Err(e) => t.report(&e, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn create(&mut self, group: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.read.is_editable() {
            return;
        }
        let Some(entry) = self.entries.get_mut(group) else {
            return;
        };
        if entry.saving {
            return;
        }
        let title = entry.input.read(cx).value().to_string();
        if title.trim().is_empty() {
            return;
        }
        if title.trim().encode_utf16().nth(255).is_some() {
            entry.notice = "An item needs a name of 1–255 characters.";
            entry.retry = true;
            cx.notify();
            return;
        }
        entry.notice = "";
        entry.retry = false;
        if let Some(drafts) = &mut self.entry_drafts
            && drafts.pending
            && !drafts.unavailable
        {
            self.queued_entries.insert(group.into());
            cx.notify();
            return;
        }
        let id = entry.proposed;
        if self.accepted_table_query.is_none() {
            self.row_windows.invalidate();
            self.pending = true;
        } else {
            entry.saving = true;
        }
        self.message = "";
        self.last_append = Some(id);
        self.submit_item_append(id, group.into(), title, w, cx);
        cx.notify();
    }

    fn discard_create(&mut self, group: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.get_mut(group) {
            if entry.saving {
                return;
            }
            entry
                .input
                .update(cx, |input, cx| input.set_value("", w, cx));
            entry.proposed = Uuid::new_v4();
            entry.notice = "";
            entry.retry = false;
            self.record_entry_draft(group, w, cx);
        }
        cx.notify();
    }

    fn retry_create(&mut self, group: &str, w: &mut Window, cx: &mut Context<Self>) {
        let was_uncertain =
            self.reconcile && self.entries.get(group).is_some_and(|entry| entry.uncertain);
        if was_uncertain {
            self.reconcile = false;
        }
        self.create(group, w, cx);
        self.reconcile |= was_uncertain
            && !self.pending
            && !self.entries.get(group).is_some_and(|entry| entry.saving);
        cx.notify();
    }

    fn toggle_subitems(&mut self, parent: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.subitem_open.remove(&parent) {
            cx.notify();
            return;
        }
        self.ensure_subitem_entry(parent, w, cx);
        self.subitem_open.insert(parent);
        cx.notify();
    }

    fn ensure_subitem_entry(&mut self, parent: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.subitem_entries.contains_key(&parent) {
            return;
        }
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("+ Add subitem"));
        let events = cx.subscribe_in(&input, w, move |t, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                t.create_subitem(parent, w, cx);
            } else if matches!(event, InputEvent::Change) {
                if let Some(entry) = t.subitem_entries.get_mut(&parent) {
                    entry.notice = "";
                    entry.retry = false;
                }
                cx.notify();
            } else if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                cx.notify();
            }
        });
        self.subitem_entries.insert(
            parent,
            Entry {
                input,
                proposed: Uuid::new_v4(),
                saving: false,
                notice: "",
                uncertain: false,
                retry: false,
                _events: events,
            },
        );
    }

    fn create_subitem(&mut self, parent: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.read.is_editable() {
            return;
        }
        let (id, title) = match self.subitem_entries.get(&parent) {
            Some(entry) if !entry.saving => {
                (entry.proposed, entry.input.read(cx).value().to_string())
            }
            _ => return,
        };
        if title.trim().is_empty() {
            return;
        }
        if title.trim().encode_utf16().nth(255).is_some() {
            if let Some(entry) = self.subitem_entries.get_mut(&parent) {
                entry.notice = "A subitem needs a name of 1–255 characters.";
                entry.retry = true;
            }
            cx.notify();
            return;
        }
        let Some(group) = self
            .presented_groups()
            .iter()
            .find_map(|group| {
                group
                    .items()
                    .iter()
                    .find(|item| item.id == parent)
                    .map(|item| {
                        item.group_id
                            .clone()
                            .unwrap_or_else(|| group.id().to_owned())
                    })
            })
            .or_else(|| {
                self.selection_records
                    .get(&parent)
                    .and_then(|item| item.group_id.clone())
            })
            .or_else(|| {
                if self.accepted_table_query.is_some() {
                    return None;
                }
                self.selection_groups
                    .iter()
                    .find(|(_, items)| items.contains(&parent))
                    .map(|(group, _)| group.clone())
            })
        else {
            self.reload(w, cx);
            return;
        };
        if let Some(entry) = self.subitem_entries.get_mut(&parent) {
            entry.saving = true;
            entry.notice = "";
            entry.retry = false;
        }
        let command = TableCommand::Create {
            id,
            group,
            title,
            parent: Some(parent),
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.last_append = Some(id);
        self.message = "";
        cx.spawn_in(w, async move |table, cx| {
            let saved = session::command(&binding, board, &command, &executor).await;
            let _ = table.update_in(cx, |table, w, cx| {
                if let Some(entry) = table.subitem_entries.get_mut(&parent) {
                    entry.saving = false;
                }
                match saved {
                    Ok(()) => {
                        if let Some(entry) = table.subitem_entries.get_mut(&parent) {
                            entry
                                .input
                                .update(cx, |input, cx| input.set_value("", w, cx));
                            entry.proposed = Uuid::new_v4();
                            entry.notice = "";
                            entry.retry = false;
                        }
                        if table.accepted_table_query.is_some() {
                            table.refresh_projection(w, cx);
                        } else {
                            table.reload(w, cx);
                        }
                    }
                    Err(error) => {
                        table.report(&error, cx);
                        if let Some(entry) = table.subitem_entries.get_mut(&parent) {
                            entry.notice = match error {
                                EditError::InvalidDraft => {
                                    "A subitem needs a name of 1–255 characters."
                                }
                                EditError::Transport => {
                                    "Subitem save unconfirmed. Retry or reload the board."
                                }
                                _ => table.message,
                            };
                            entry.uncertain = error == EditError::Transport;
                            entry.retry = true;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit_item_append(
        &mut self,
        id: Uuid,
        group: String,
        title: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = TableCommand::Create {
            id,
            group: group.clone(),
            title,
            parent: None,
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        let query = self.accepted_table_query.clone();
        let counts: HashMap<_, _> = self
            .presented_groups()
            .iter()
            .map(|group| (group.id().to_owned(), group.item_count()))
            .collect();
        cx.spawn_in(w, async move |table, cx| {
            let saved = session::command(&binding, board, &command, &executor).await;
            let append = if saved.is_ok() && query.is_none() {
                Some(
                    row_windows::read_item_append(&binding, board, id, &search, &filters, &counts)
                        .await,
                )
            } else {
                None
            };
            let _ = table.update_in(cx, |table, w, cx| {
                if query.is_none() {
                    table.pending = false;
                } else if let Some(entry) = table.entries.get_mut(&group) {
                    if entry.proposed != id {
                        table.refresh_projection(w, cx);
                        return;
                    }
                    entry.saving = false;
                }
                match saved {
                    Ok(()) => {
                        table.undo_group = None;
                        table.undo_selection = None;
                        if let Some(entry) = table.entries.get_mut(&group) {
                            entry.uncertain = false;
                        }
                        table.discard_create(&group, w, cx);
                        if query.is_some() {
                            table.refresh_projection(w, cx);
                            cx.notify();
                            return;
                        }
                        match append {
                            Some(Ok((next, row)))
                                if table.window_search() == search
                                    && table.view_filters == filters =>
                            {
                                table.reconcile = !table.apply_item_append(next, row, w, cx);
                            }
                            Some(Err(
                                error @ (EditError::SessionRejected | EditError::PermissionDenied),
                            )) => {
                                table.reconcile = true;
                                cx.emit(AccessLost(error));
                            }
                            _ => table.reconcile = true,
                        }
                        if table.reconcile {
                            table.message =
                                "Item saved. Reload the board to see the latest changes.";
                        }
                    }
                    Err(error) => {
                        table.last_append = None;
                        let uncertain = error == EditError::Transport;
                        table.reconcile = (uncertain && query.is_none())
                            || matches!(error, EditError::Missing | EditError::PermissionDenied);
                        table.report(&error, cx);
                        if let Some(entry) = table.entries.get_mut(&group) {
                            entry.notice = match error {
                                EditError::InvalidDraft => {
                                    "An item needs a name of 1–255 characters."
                                }
                                EditError::Transport => {
                                    "Item save unconfirmed. Retry or reload the board."
                                }
                                _ => table.message,
                            };
                            entry.uncertain = uncertain;
                            entry.retry = !matches!(
                                error,
                                EditError::Missing
                                    | EditError::PermissionDenied
                                    | EditError::SessionRejected
                            );
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn submit(
        &mut self,
        command: TableCommand,
        editor: Option<WeakEntity<Editor>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending || self.reconcile {
            return;
        }
        if self.accepted_table_query.is_none()
            && let TableCommand::Reorder {
                id,
                command: placement,
            } = &command
        {
            let (group, anchor, after) = placement.placement();
            if let Some(order) = self.reordered_rows(group, *id, anchor, after) {
                self.submit_reorder(command, order, w, cx);
            }
            return;
        }
        let query = self.accepted_table_query.clone();
        let targets = match &command {
            TableCommand::Root { id, .. }
            | TableCommand::Move { id, .. }
            | TableCommand::Reorder { id, .. } => vec![*id],
            TableCommand::Selection { items, .. } => items.iter().map(|(id, _)| *id).collect(),
            _ => Vec::new(),
        };
        if targets
            .iter()
            .any(|item| self.changing_items.contains(item))
        {
            return;
        }
        self.changing_items.extend(&targets);
        if query.is_none() {
            self.row_windows.invalidate();
            self.pending = true;
        }
        self.message = "";
        let windowed = self.read.is_structure()
            && matches!(
                command,
                TableCommand::Root {
                    action: RootAction::Archive,
                    ..
                } | TableCommand::Move { .. }
                    | TableCommand::Selection { .. }
                    | TableCommand::Group { .. }
                    | TableCommand::GroupFields { .. }
                    | TableCommand::Fold { .. }
                    | TableCommand::GroupOrder { .. }
            );
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        // A batch archive/delete moves each selected root one revision forward
        // and the board one revision, so the reverse command is known exactly.
        let selection_undo = if let TableCommand::Selection {
            action,
            board_revision,
            items,
            ..
        } = &command
            && matches!(action, SelectionAction::Archive | SelectionAction::Delete)
        {
            Some(SelectionUndo {
                deleted: matches!(action, SelectionAction::Delete),
                items: items
                    .iter()
                    .map(|(id, revision)| (*id, revision + 1))
                    .collect(),
                board_revision: board_revision + 1,
            })
        } else {
            None
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        cx.spawn_in(w, async move |t, cx| {
            let saved = session::command(&binding, board, &command, &executor).await;
            let read = if (saved.is_ok() && query.is_none())
                || saved == Err(EditError::PermissionDenied)
            {
                Some(if let Some(query) = &query {
                    session::read_table_structure(&binding, board, query)
                        .await
                        .map(|(read, columns)| (read, columns.map(|columns| (columns, None))))
                } else if windowed {
                    row_windows::refresh_filtered_structure(&binding, board, &search, &filters)
                        .await
                        .map(|(read, columns)| (read, columns.map(|columns| (columns, None))))
                } else {
                    session::table(&binding, board, &executor)
                        .await
                        .map(|read| (read, None))
                })
            } else {
                None
            };
            let _ = t.update_in(cx, |t, w, cx| {
                for item in targets {
                    t.changing_items.remove(&item);
                }
                if query.is_none() {
                    t.pending = false;
                }
                match saved {
                    Ok(()) => {
                        t.undo_group = None;
                        t.undo_selection = selection_undo;
                        if matches!(command, TableCommand::Selection { .. }) {
                            t.clear_selection();
                        }
                        if query.is_some() {
                            if let TableCommand::Group {
                                id,
                                restore: false,
                                delete: false,
                                board_revision,
                                ..
                            } = &command
                                && let Some(group) =
                                    t.presented_groups().iter().find(|g| g.id() == id)
                                && let Some(revision) = board_revision.checked_add(1)
                            {
                                t.undo_group =
                                    Some((id.clone(), group.name().to_owned(), revision));
                            }
                            // Keep the current rows mounted until the new viewport
                            // is ready, even if another write changed the layout.
                            t.refresh_projection(w, cx);
                            if editor.is_some() {
                                t.close_editor(w, cx);
                            }
                            cx.notify();
                            return;
                        }
                        if let Some(Ok((read, staged_values))) = read {
                            if let TableCommand::Group {
                                id,
                                restore: false,
                                delete: false,
                                board_revision,
                                ..
                            } = &command
                                && board_revision.checked_add(1) == Some(read.revision())
                                && let Some(group) =
                                    t.presented_groups().iter().find(|g| g.id() == id)
                            {
                                t.undo_group =
                                    Some((id.clone(), group.name().to_owned(), read.revision()));
                            }
                            // These writes preserve item membership when no other revision intervenes.
                            let retained_selection = (matches!(
                                command,
                                TableCommand::Fold { .. }
                                    | TableCommand::GroupOrder { .. }
                                    | TableCommand::GroupFields {
                                        revision: Some(_),
                                        ..
                                    }
                            ) && read.is_structure()
                                && read.is_editable()
                                && t.read.revision().checked_add(1) == Some(read.revision()))
                            .then(|| {
                                (
                                    std::mem::take(&mut t.selection),
                                    std::mem::take(&mut t.selection_records),
                                    std::mem::take(&mut t.selection_groups),
                                    t.anchor.take(),
                                )
                            });
                            t.read = read;
                            t.mount_snapshot(staged_values, None, w, cx);
                            if let Some((selection, records, groups, anchor)) = retained_selection {
                                t.selection = selection;
                                t.selection_records = records;
                                t.selection_groups = groups;
                                t.anchor = anchor;
                            }
                            t.reconcile = false;
                        } else {
                            t.reconcile = true;
                            t.message = "Saved, but the board could not be read. Reload board.";
                            if let Some(Err(
                                error @ (EditError::SessionRejected | EditError::PermissionDenied),
                            )) = read
                            {
                                cx.emit(AccessLost(error));
                            }
                        }
                        if editor.is_some() {
                            t.close_editor(w, cx);
                        }
                        if t.map_view.is_some() {
                            t.reload(w, cx);
                        }
                    }
                    Err(error) => {
                        if error == EditError::PermissionDenied {
                            if let Some(query) = &query {
                                if let Some(Ok((read, Some((columns, _))))) = read {
                                    t.accept_table_view(read, columns, None, query, w, cx);
                                } else {
                                    cx.emit(AccessLost(error));
                                }
                                if editor.is_some() {
                                    t.close_editor(w, cx);
                                }
                                cx.notify();
                                return;
                            }
                            if editor.is_some() {
                                t.close_editor(w, cx);
                            }
                            t.undo_group = None;
                            t.undo_selection = None;
                            if let Some(Ok((read, staged_values))) = read {
                                t.read = read;
                                t.mount_snapshot(staged_values, None, w, cx);
                                t.reconcile = false;
                                t.message = "Change denied. Current permissions are shown.";
                            } else {
                                let access = match read {
                                    Some(Err(error)) => error,
                                    _ => EditError::PermissionDenied,
                                };
                                cx.emit(AccessLost(access));
                            }
                            cx.notify();
                            return;
                        }
                        let uncertain = matches!(error, EditError::Transport);
                        t.reconcile = uncertain
                            || matches!(error, EditError::PermissionDenied | EditError::Missing);
                        t.report(&error, cx);
                        if let Some(e) = editor {
                            let _ = e.update(cx, |e, cx| {
                                e.message = error.selection_message().unwrap_or(t.message).into();
                                e.phase = if matches!(
                                    error,
                                    EditError::InvalidDraft
                                        | EditError::HostFault
                                        | EditError::AccessUnavailable
                                ) || error.selection_message().is_some()
                                {
                                    Phase::Ready
                                } else if uncertain {
                                    Phase::Uncertain
                                } else {
                                    Phase::Conflict
                                };
                                cx.notify();
                            });
                        }
                        // A failed non-editor command has no replay action. A fresh read precedes any new intent.
                        if t.editor.is_none() && error == EditError::Conflict {
                            t.reconcile = true;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn submit_reorder(
        &mut self,
        command: TableCommand,
        order: row_windows::ReorderedRows,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.row_windows.invalidate();
        self.pending = true;
        self.message = "";
        let start_revision = self.read.revision();
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |table, cx| {
            let saved = session::command(&binding, board, &command, &executor).await;
            let read = if saved.is_ok() {
                Some(order.read(&binding, board).await)
            } else {
                None
            };
            let _ = table.update_in(cx, |table, w, cx| {
                table.pending = false;
                match saved {
                    Ok(()) => {
                        table.undo_group = None;
                        table.undo_selection = None;
                        table.reconcile = match read {
                            Some(Err(
                                error @ (EditError::SessionRejected | EditError::PermissionDenied),
                            )) => {
                                cx.emit(AccessLost(error));
                                true
                            }
                            _ if table.read.is_structure()
                                && table.read.revision() > start_revision =>
                            {
                                // A live refresh can install the accepted order before this read completes.
                                false
                            }
                            Some(Ok((next, windows)))
                                if table.read.revision() == start_revision =>
                            {
                                !table.apply_item_reorder(order, next, windows, w, cx)
                            }
                            _ => true,
                        };
                        if table.reconcile {
                            table.message =
                                "Order saved. Reload the board to see the latest changes.";
                        }
                    }
                    Err(error) => {
                        table.reconcile = matches!(
                            error,
                            EditError::Conflict
                                | EditError::Missing
                                | EditError::PermissionDenied
                                | EditError::Transport
                        );
                        table.report(&error, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn fold(&mut self, ids: Vec<String>, collapsed: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if let Some(mut settings) = self.table_settings(cx) {
            if self.table_is_derived(cx) || !self.read.is_editable() {
                self.local_folds(&ids, collapsed);
                cx.notify();
            } else {
                settings.collapsed_group_ids.retain(|id| !ids.contains(id));
                if collapsed {
                    settings.collapsed_group_ids.extend(ids);
                }
                self.change_table_settings(settings, map::Section::Groups, true, w, cx);
            }
            return;
        }
        if !self.read.is_editable() {
            // Viewer overrides are visit-local; they never masquerade as saved presentation.
            self.local_folds(&ids, collapsed);
            cx.notify();
            return;
        }
        self.submit(
            TableCommand::Fold {
                view_revision: self.read.view_revision(),
                ids,
                collapsed,
            },
            None,
            w,
            cx,
        );
    }

    fn select_group(
        &mut self,
        group: &str,
        ids: Vec<Uuid>,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read.is_structure() {
            if self.accepted_table_query.is_some() || self.view_filters == ViewFilters::default() {
                self.select_windowed_group(group, checked, w, cx);
            } else if self
                .presented_groups()
                .iter()
                .any(|read| read.id() == group && read.item_count() == ids.len())
            {
                self.select(ids, checked, w, cx);
            } else {
                self.message = "Scroll to load the matching items before selecting them together.";
                cx.notify();
            }
            return;
        }
        if !self.has_unloaded_rows() {
            self.select(ids, checked, w, cx);
            return;
        }

        let group = group.to_owned();
        self.select_from_unresolved(checked, w, cx, move |read| {
            read.groups()
                .iter()
                .find(|g| g.id() == group)
                .map(|g| g.items().iter().map(|item| item.id).collect())
                .unwrap_or_default()
        });
    }

    fn select_windowed_group(
        &mut self,
        group: &str,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        self.pending = true;
        self.message = "";
        let (binding, board) = (self.binding.clone(), self.board);
        let group = group.to_owned();
        let search = self.window_search().to_owned();
        let query = self.accepted_table_query.clone();
        self.request = Some(cx.spawn_in(w, async move |table, cx| {
            let result = if let Some(query) = &query { session::read_table_group_selection(&binding, board, query, &group).await } else { session::group_selection(&binding, board, &group, &search).await };
            let _ = table.update_in(cx, |table, _, cx| {
                table.pending = false;
                match result {
                    Ok(result)
                        if table.read.is_structure()
                            && ((query.is_some() && table.accepted_table_query == query) || (query.is_none() && table.view_filters == ViewFilters::default()))
                            && table.window_search() == search
                            && result.board_revision == table.read.revision()
                            && result.view_revision == table.read.view_revision()
                            && result.search_revision == table.read.search_revision() =>
                    {
                        let members = result.items.iter().map(|item| item.id).collect();
                        if table.apply_selection_records(result.items, checked) {
                            table.selection_groups.insert(group, members);
                        }
                    }
                    Ok(_) | Err(EditError::Conflict) => {
                        table.message = "Items changed. Reload the board and select again.";
                    }
                    Err(EditError::InvalidDraft) => {
                        table.message = "This group has more than 10,000 matching items. Narrow the view before selecting the group.";
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                        cx.emit(AccessLost(error));
                    }
                    Err(_) => {
                        table.message = "Could not select items in this group. Try again.";
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_windowed_range(
        &mut self,
        anchor: Uuid,
        target: Uuid,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending = true;
        self.message = "";
        let (binding, board) = (self.binding.clone(), self.board);
        let search = self.window_search().to_owned();
        let query = self.accepted_table_query.clone();
        self.request = Some(cx.spawn_in(w, async move |table, cx| {
            let result = if let Some(query) = &query { session::read_table_range_selection(&binding, board, query, anchor, target).await } else { session::range_selection(&binding, board, anchor, target, &search).await };
            let _ = table.update_in(cx, |table, _, cx| {
                table.pending = false;
                match result {
                    Ok(result)
                        if table.read.is_structure()
                            && ((query.is_some() && table.accepted_table_query == query) || (query.is_none() && table.view_filters == ViewFilters::default()))
                            && table.anchor == Some(anchor)
                            && table.window_search() == search
                            && result.board_revision == table.read.revision()
                            && result.view_revision == table.read.view_revision()
                            && result.search_revision == table.read.search_revision() =>
                    {
                        if table.apply_selection_records(result.items, checked) {
                            table.selection_groups.extend(
                                result.groups.into_iter().map(|group| {
                                    (group.group_id, group.item_ids.into_iter().collect())
                                }),
                            );
                        }
                    }
                    Ok(_) | Err(EditError::Conflict) => {
                        table.message = "Items changed. Reload the board and select the range again.";
                    }
                    Err(EditError::Missing) => {
                        table.message =
                            "An item left this view. Reload the board and select the range again.";
                    }
                    Err(EditError::SelectionParent) => {
                        table.message =
                            "Shift-select between parent items, or between subitems of the same parent.";
                    }
                    Err(EditError::InvalidDraft) => {
                        table.message = "Select up to 10,000 items at a time.";
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                        cx.emit(AccessLost(error));
                    }
                    Err(_) => {
                        table.message = "Could not select this range. Try again.";
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_from_unresolved(
        &mut self,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
        resolve: impl FnOnce(&MainTableRead) -> Vec<Uuid> + 'static,
    ) {
        if self.busy() {
            return;
        }
        if self.read.search_revision().is_some() {
            self.message = "Scroll to load the matching items before selecting them together.";
            cx.notify();
            return;
        }
        self.row_windows.invalidate();
        self.pending = true;
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |table, cx| {
            let read = session::table(&binding, board, &executor).await;
            let _ = table.update_in(cx, |table, w, cx| {
                table.pending = false;
                match read {
                    Ok(read) => {
                        let same = table.read.revision() == read.revision()
                            && table.read.view_revision() == read.view_revision();
                        let ids = resolve(&read);
                        table.read = read;
                        table.mount(w, cx);
                        if !same {
                            table.message = "Items changed. Review the board and select again.";
                        } else if table.apply_selection(ids, checked) {
                            table.selection_resolved = true;
                        }
                    }
                    Err(
                        error @ (EditError::PermissionDenied
                        | EditError::Missing
                        | EditError::SessionRejected),
                    ) => {
                        cx.emit(AccessLost(error));
                    }
                    Err(error) => table.report(&error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn select(&mut self, ids: Vec<Uuid>, checked: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if self.selection_resolved || self.read.search_revision().is_some() {
            self.apply_selection(ids, checked);
            cx.notify();
            return;
        }
        // Resolve the whole gesture or none of it: stale membership could silently
        // change the meaning of an interval even if its two endpoints still exist.
        self.pending = true;
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |t, cx| {
            let result = session::table(&binding, board, &executor).await;
            let _ = t.update_in(cx, |t, w, cx| {
                t.pending = false;
                match result {
                    Ok(read) => {
                        let same = read.groups().len() == t.presented_groups().len()
                            && read
                                .groups()
                                .iter()
                                .zip(t.presented_groups())
                                .all(|(a, b)| {
                                    a.id() == b.id()
                                        && a.items()
                                            .iter()
                                            .map(|i| i.id)
                                            .eq(b.items().iter().map(|i| i.id))
                                });
                        t.read = read;
                        t.mount(w, cx);
                        if !same {
                            t.message = "Items changed. Review the board and select again.";
                        } else if t.apply_selection(ids, checked) {
                            t.selection_resolved = true;
                            t.message = "";
                        }
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::Missing)) => {
                        cx.emit(AccessLost(error))
                    }
                    Err(e) => t.report(&e, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn clear_selection(&mut self) {
        self.selection.clear();
        self.selection_records.clear();
        self.selection_groups.clear();
        self.selection_export_error = None;
    }

    /// Undo a batch archive/delete through the ordinary per-item lifecycle
    /// endpoint. Each restore advances the board revision, so they run in order.
    fn undo_selected_items(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.reconcile || self.text_pending(cx) {
            return;
        }
        let Some(undo) = self.undo_selection.take() else {
            return;
        };
        if undo.items.is_empty() {
            cx.notify();
            return;
        }
        self.row_windows.invalidate();
        self.pending = true;
        self.message = "";
        let windowed = self.read.is_structure();
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        let query = self.accepted_table_query.clone();
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |t, cx| {
            let mut failure = None;
            for command in selection_undo_commands(&undo) {
                if let Err(error) = session::command(&binding, board, &command, &executor).await {
                    failure = Some(error);
                    break;
                }
            }
            let read = if failure == Some(EditError::SessionRejected) {
                None
            } else if let Some(query) = &query {
                Some(session::read_table_structure(&binding, board, query).await.map(|(read,columns)|(read,columns.map(|columns|(columns,None)))))
            } else if windowed {
                Some(
                    row_windows::refresh_filtered_structure(&binding, board, &search, &filters)
                        .await
                        .map(|(read, columns)| (read, columns.map(|columns| (columns, None)))),
                )
            } else {
                Some(
                    session::table(&binding, board, &executor)
                        .await
                        .map(|read| (read, None)),
                )
            };
            let _ = t.update_in(cx, |t, w, cx| {
                t.pending = false;
                match failure {
                    None => {
                        t.message = "";
                    }
                    Some(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                        cx.emit(AccessLost(error));
                    }
                    Some(error) => {
                        t.report(&error, cx);
                        t.message =
                            "Some items could not be restored. Use Archived & deleted content for the rest.";
                    }
                }
                if let Some(query) = &query {
                    if let Some(Ok((read, Some((columns, _))))) = read { t.accept_table_view(read, columns, None, query, w, cx); }
                    else { t.reload(w, cx); }
                    cx.notify();
                    return;
                }
                if let Some(Ok((read, staged_values))) = read {
                    t.read = read;
                    t.mount_snapshot(staged_values, None, w, cx);
                    t.reconcile = false;
                } else if failure.is_some() {
                    t.reload(w, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn apply_selection(&mut self, ids: Vec<Uuid>, checked: bool) -> bool {
        let affected: HashSet<_> = ids.iter().copied().collect();
        if checked
            && self
                .selection
                .iter()
                .filter(|id| !affected.contains(id))
                .count()
                + ids.len()
                > GroupSelection::MAX_ITEMS
        {
            self.message = "Select up to 10,000 items at a time.";
            return false;
        }
        self.selection.retain(|id| !affected.contains(id));
        if checked {
            self.selection.extend(ids);
        } else {
            self.selection_records
                .retain(|id, _| !affected.contains(id));
        }
        true
    }

    fn apply_selection_records(&mut self, items: Vec<SavedItem>, checked: bool) -> bool {
        let ids = items.iter().map(|item| item.id).collect();
        if !self.apply_selection(ids, checked) {
            return false;
        }
        if checked {
            self.selection_records
                .extend(items.into_iter().map(|item| (item.id, item)));
        }
        true
    }

    fn select_row(
        &mut self,
        id: Uuid,
        checked: bool,
        shift: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        if shift && let Some(anchor) = self.anchor {
            if self.read.is_structure() && self.view_filters == ViewFilters::default() {
                self.select_windowed_range(anchor, id, checked, w, cx);
                return;
            }
            if self.read.is_structure() {
                match self.loaded_range(anchor, id) {
                    Some(items) => self.select(items, checked, w, cx),
                    None => {
                        self.message =
                            "Scroll to load the matching items before selecting them together.";
                        cx.notify();
                    }
                }
                return;
            }
            if self.has_unloaded_rows() {
                self.select_from_unresolved(checked, w, cx, move |read| {
                    let order: Vec<_> = read
                        .groups()
                        .iter()
                        .flat_map(|group| group.items())
                        .map(|item| item.id)
                        .collect();
                    let a = order.iter().position(|item| *item == anchor);
                    let b = order.iter().position(|item| *item == id);
                    a.zip(b)
                        .map_or_else(Vec::new, |(a, b)| order[a.min(b)..=a.max(b)].to_vec())
                });
                return;
            }
            let order = self.matching_order(cx);
            if let (Some(a), Some(b)) = (
                order.iter().position(|r| *r == anchor),
                order.iter().position(|r| *r == id),
            ) {
                self.select(order[a.min(b)..=a.max(b)].to_vec(), checked, w, cx);
            } else {
                self.message =
                    "An item left this view. Reload the board and select the range again.";
                cx.notify();
            }
        } else {
            if self.apply_selection(vec![id], checked) {
                self.anchor = Some(id);
            }
            cx.notify();
        }
    }
    fn group_order(&mut self, id: &str, delta: isize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !self.read.is_manageable()
            || self.table_is_derived(cx)
            || self.table_is_flat(cx)
        {
            return;
        }
        let mut ids: Vec<_> = self
            .read
            .groups()
            .iter()
            .map(|g| g.id().to_owned())
            .collect();
        if let Some(ix) = ids.iter().position(|g| g == id)
            && let Some(to) = ix.checked_add_signed(delta)
            && to < ids.len()
        {
            ids.swap(ix, to);
            self.submit(
                TableCommand::GroupOrder {
                    board_revision: self.read.revision(),
                    ids,
                },
                None,
                w,
                cx,
            );
        }
    }
}
fn key(value: impl std::fmt::Display) -> SharedString {
    value.to_string().into()
}
fn status(text: impl Into<SharedString>) -> impl IntoElement {
    let text = text.into();
    div()
        .id("table-status")
        .role(Role::Status)
        .aria_label(text.clone())
        .child(text)
}

impl Table {
    pub(crate) fn open_automation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_automation_for(None, w, cx);
    }

    pub(crate) fn open_automation_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_automation(w, cx);
        if let Some(panel) = &self.automation_panel {
            panel.update(cx, |panel, cx| panel.open_history(None, w, cx));
        }
    }

    pub(super) fn open_automation_for_button(
        &mut self,
        column: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_automation_for(Some(column), w, cx);
    }

    fn open_automation_for(
        &mut self,
        button_column: Option<Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read.is_name_only() {
            return;
        }
        let panel = cx.new(|cx| {
            let mut panel = AutomationPanel::new(
                Rc::new(self.binding.clone()),
                self.board,
                self.board_name.clone(),
                self.read.is_manageable(),
                self.presentation,
                w,
                cx,
            );
            if let Some(columns) = &self.columns.accepted {
                panel.recover_drafts(self.binding.clone(), columns.actor_id, w, cx);
            }
            panel
        });
        let close = cx.subscribe_in(&panel, w, |table, _, _: &AutomationClosed, w, cx| {
            if let Some(editor) = &table.columns.editor {
                editor.update(cx, |editor, cx| {
                    editor.finish_button_automation_lookup(cx);
                });
            }
            table.automation_panel = None;
            cx.emit(AutomationVisibilityChanged);
            table._automation_subscription = None;
            table.automation_events.clear();
            table.automation_focus.focus(w, cx);
            cx.notify();
        });
        self.automation_events.clear();
        self.automation_events.push(cx.subscribe_in(
            &panel,
            w,
            |table, _, item: &AutomationItemOpened, w, cx| {
                if let Ok(item) = Uuid::parse_str(&item.0) {
                    let title = table.item_title(item, cx).unwrap_or_default();
                    table.focus_item(item, w, cx);
                    cx.emit(OpenLinkedItem {
                        board: table.board,
                        item,
                        title,
                    });
                }
            },
        ));
        self.automation_events.push(cx.subscribe(
            &panel,
            |_, _, _: &AutomationSessionRejected, cx| {
                cx.emit(AccessLost(EditError::SessionRejected));
            },
        ));
        if button_column.is_some() {
            self.automation_events.push(cx.subscribe_in(
                &panel,
                w,
                |table, _, _: &AutomationButtonLookupReady, w, cx| {
                    if let Some(editor) = &table.columns.editor {
                        editor.update(cx, |editor, cx| {
                            editor.finish_button_automation_lookup(cx);
                        });
                    }
                    table.close_column_form(w, cx);
                },
            ));
            self.automation_events.push(cx.subscribe_in(
                &panel,
                w,
                |table, _, error: &AutomationButtonLookupFailed, _w, cx| {
                    let message = error.0.clone();
                    table.automation_panel = None;
                    cx.emit(AutomationVisibilityChanged);
                    table._automation_subscription = None;
                    if let Some(editor) = &table.columns.editor {
                        editor.update(cx, |editor, cx| {
                            editor.fail_button_automation_lookup(message, cx);
                        });
                    }
                    table.automation_events.clear();
                    cx.notify();
                },
            ));
        }
        self.automation_panel = Some(panel.clone());
        cx.emit(AutomationVisibilityChanged);
        self._automation_subscription = Some(close);
        panel.update(cx, |panel, cx| {
            if let Some(column) = button_column {
                panel.open_button_draft(column, w, cx);
            } else {
                panel.focus_first(w, cx);
            }
        });
        cx.notify();
    }
}

impl Render for Table {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(map) = self.map_view.clone().filter(|map| !map.read(cx).is_table()) {
            return self.render_map(map, w, cx).into_any_element();
        }
        let (left_inset, right_inset) =
            crate::board_chrome::board_content_insets(self.presentation);
        let show_dock = self.dock_visible
            && !self.table_settings_open(cx)
            && self.editor.is_none()
            && !self.views_open
            && !self.status.labels_active()
            && self.columns.editor.is_none()
            && !self.columns.connections_open
            && !self
                .columns
                .text
                .values()
                .any(|cell| cell.read(cx).is_editing())
            && self.automation_panel.is_none()
            && !self.rows.values().any(|row| row.read(cx).is_editing())
            && !(self.presentation.is_touch()
                && self
                    .entries
                    .values()
                    .any(|entry| entry.input.read(cx).focus_handle(cx).is_focused(w)));
        let mut body = div()
            .id("main-table")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3()
            .capture_key_down(cx.listener(|t, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    let was_resizing = t.cancel_column_resize(cx);
                    let was_dragging = t.drag.borrow().is_held()
                        || t.row_drags.values().any(|drag| drag.borrow().is_held());
                    t.drag.borrow_mut().cancel();
                    for drag in t.row_drags.values() {
                        drag.borrow_mut().cancel();
                    }
                    if was_resizing || was_dragging {
                        cx.stop_propagation();
                    }
                    cx.notify();
                }
            }));
        body = body.children(self.table_draft_notice(cx));
        for (index, issue) in self.read.issues().iter().enumerate() {
            body = body.child(
                div()
                    .id(format!("table-view-issue-{index}"))
                    .role(Role::Status)
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(issue.clone()),
            );
        }
        if self.search_invalid {
            body = body.child(
                div()
                    .id("board-search-error")
                    .role(Role::Status)
                    .text_color(cx.theme().danger)
                    .child("Search is limited to 240 characters."),
            );
        }
        if self.search_failed {
            body = body.child(
                div()
                    .id("board-search-rejected")
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Filter not applied.")
                    .child(
                        Button::new("retry-board-search")
                            .label("Retry")
                            .small()
                            .on_click(cx.listener(|t, _, w, cx| {
                                if t.table_view_query(cx).is_some() {
                                    t.project_table_view(w, cx);
                                } else {
                                    t.search_changed(w, cx);
                                }
                            })),
                    ),
            );
        }
        if !self.presentation.is_touch() && self.is_filtering() {
            body = body.child(
                div()
                    .id("board-match-summary")
                    .role(Role::Status)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{} matching items", self.match_count(cx))),
            );
        }
        if let Some((id, name, revision)) = self.undo_group.clone() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(format!("{name} was archived"))
                    .child(
                        Button::new("undo-group")
                            .label("Undo")
                            .disabled(self.busy() || !self.read.is_manageable())
                            .on_click(cx.listener(move |t, _, w, cx| {
                                t.submit(
                                    TableCommand::Group {
                                        id: id.clone(),
                                        board_revision: revision,
                                        restore: true,
                                        delete: false,
                                        move_items_to_group_id: None,
                                    },
                                    None,
                                    w,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("dismiss-undo")
                            .label("Dismiss")
                            .on_click(cx.listener(|t, _, _, cx| {
                                t.undo_group = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(undo) = self.undo_selection.clone() {
            let count = undo.items.len();
            let subject = if undo.deleted { "deleted" } else { "archived" };
            let message = format!(
                "{count} item{} {subject}",
                if count == 1 { " was" } else { "s were" }
            );
            body = body.child(
                div()
                    .id("undo-selection-notice")
                    .role(Role::Status)
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("undo-selection-message")
                            .role(Role::Status)
                            .aria_label(message.clone())
                            .test_support()
                            .child(message),
                    )
                    .child(
                        Button::new("undo-selection")
                            .label("Undo")
                            .disabled(self.busy() || !self.read.is_manageable())
                            .on_click(cx.listener(|t, _, w, cx| t.undo_selected_items(w, cx))),
                    )
                    .child(
                        Button::new("dismiss-undo-selection")
                            .label("Dismiss")
                            .on_click(cx.listener(|t, _, _, cx| {
                                t.undo_selection = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        for failure in &self.failed_renames {
            body = body.child(self.rename_notice(failure, cx));
        }
        let mut status_notice = self.status_notice(cx);
        if !self.read.is_structure() {
            body = body.children(status_notice.take());
        }
        body = body.children(self.column_notices(w, cx));
        if self.is_filtering() && !self.has_unloaded_rows() && self.match_count(cx) == 0 {
            body = body.child(
                div()
                    .id("board-no-results")
                    .role(Role::Status)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .py_6()
                    .child(IconName::Search)
                    .child(div().text_lg().child("No results were found"))
                    .child("Try another search or review this view’s filters.")
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("clear-board-search")
                                    .label(if self.view_filters == ViewFilters::default() {
                                        "Clear search"
                                    } else {
                                        "Clear filters"
                                    })
                                    .on_click(cx.listener(|t, _, w, cx| {
                                        if t.view_filters == ViewFilters::default() {
                                            t.search.update(cx, |input, cx| {
                                                input.set_value("", w, cx);
                                                input.focus(w, cx);
                                            });
                                            t.search_changed(w, cx);
                                        } else {
                                            t.apply_view_filters(ViewFilters::default(), w, cx);
                                        }
                                    })),
                            )
                            .children((!self.read.is_name_only()).then(|| {
                                Button::new("review-board-search-filters")
                                    .label("Review filters")
                                    .on_click(cx.listener(|t, _, w, cx| t.open_filters(w, cx)))
                            })),
                    ),
            );
        } else {
            body = body.child(self.render_groups(w, cx));
        }
        // Only an error or recovery message is shown; routine writes have no
        // status copy.
        body = body.child(status(self.message));
        div()
            .id("main-table-viewport")
            .on_prepaint({
                let screen = self.map_view.clone();
                move |bounds, _, cx| {
                    if let Some(screen) = &screen {
                        screen.update(cx, |screen, cx| {
                            screen.set_table_bounds(bounds, cx);
                        });
                    }
                }
            })
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .when(self.presentation.is_touch() && show_dock, |body| {
                body.pb(self.safe_bottom)
            })
            // Keep commands in the available workspace width. The grid can
            // pan independently without carrying the toolbar off screen.
            .children((!self.presentation.is_touch()).then(|| {
                div()
                    .flex_none()
                    .w_full()
                    .pl(gpui_kit::rems(left_inset))
                    .pr(gpui_kit::rems(right_inset))
                    .pb_3()
                    .child(self.toolbar(cx))
            }))
            .children(status_notice.map(|notice| {
                div()
                    .flex_none()
                    .w_full()
                    .pl(gpui_kit::rems(left_inset))
                    .pr(gpui_kit::rems(right_inset))
                    .pb_1()
                    .child(notice)
            }))
            .child(
                div()
                    .id("content-scroll")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_start()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .when(
                        self.presentation.is_touch() && self.table_settings_open(cx),
                        |scroll| scroll.overflow_x_hidden().overflow_y_hidden(),
                    )
                    .track_scroll(&self.scroll)
                    .on_prepaint({
                        let table = cx.weak_entity();
                        let scroll = self.scroll.clone();
                        let rendered_offset = scroll
                            .offset()
                            .x
                            .clamp(-scroll.max_offset().x, gpui_kit::px(0.));
                        move |bounds, w, cx| {
                            // A changed extent can reduce the owner's maximum
                            // during this prepaint. Reconcile the frozen lane
                            // on a fresh frame without waiting for user input.
                            let clamped = rendered_offset != scroll.offset().x;
                            let _ = table.update(cx, |table, cx| {
                                let resized = table.board_viewport != Some(bounds.size.width);
                                if resized {
                                    table.board_viewport = Some(bounds.size.width);
                                }
                                if resized {
                                    cx.notify();
                                }
                            });
                            if clamped {
                                w.on_next_frame(move |_, cx| {
                                    let _ = table.update(cx, |_, cx| cx.notify());
                                });
                            }
                        }
                    })
                    .child(
                        div()
                            .flex_none()
                            .min_w_full()
                            .pl(gpui_kit::rems(left_inset))
                            .pr(gpui_kit::rems(right_inset))
                            // Leave the final row reachable above the floating actions
                            // without shrinking the table's scrolling viewport.
                            .pb(if !self.selection.is_empty() {
                                gpui_kit::rems(7.)
                            } else {
                                gpui_kit::rems(1.5)
                            })
                            .child(body),
                    ),
            )
            .children((!self.presentation.is_touch()).then(|| {
                Scrollbar::new(&self.scroll)
                    .id("board-grid-scrollbars")
                    .mode(ScrollbarMode::Always)
            }))
            .children(self.row_windows.load_failed().then(|| {
                div()
                    .id("items-load-error")
                    .role(Role::Status)
                    .absolute()
                    .top_2()
                    .right_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(cx.theme().popover)
                    .child("Could not load items.")
                    .child(
                        Button::new("retry-items")
                            .small()
                            .label("Retry")
                            .on_click(cx.listener(|table, _, w, cx| {
                                if table.read.search_revision().is_none() {
                                    table.row_windows.retry();
                                } else {
                                    table.reload(w, cx);
                                }
                                cx.notify();
                            })),
                    )
            }))
            .children(
                (!self.read.is_name_only() && !self.selection.is_empty()).then(|| {
                    let footer = div()
                        .id("selection-overlay")
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .when(self.presentation.is_touch() && show_dock, |footer| {
                            footer.bottom(
                                w.rem_size() * crate::board_chrome::BOARD_FIND_DOCK_HEIGHT
                                    + self.safe_bottom,
                            )
                        })
                        .flex()
                        .px_3()
                        .py_3()
                        .child(self.selection_bar(cx));
                    // The application's compact bar starts beside the collapsed workspace rail.
                    if w.viewport_size().width <= gpui_kit::px(700.) {
                        footer.justify_start()
                    } else {
                        footer.justify_center().pb_6()
                    }
                }),
            )
            .children(show_dock.then(|| self.find_dock(w, cx)))
            .children(self.table_settings_overlay(cx))
            .into_any_element()
    }
}
