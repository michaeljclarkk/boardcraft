//! Native connections: one retained immediate-save picker for every client.
use super::*;
use boardcraft_mobile_edit_client::{
    BoardColumn, CellValue, ColumnKind, ColumnTable, ConnectionBoardChoice, ConnectionCell,
    ConnectionConfig, ConnectionItemChoice, ConnectionItemPage, ConnectionLink,
    SaveBoardConnections, TypedCell,
};
use gpui_kit::{
    AnyElement, ScrollHandle,
    base::{StyledExt, actions::Cancel},
    component::{
        FocusableExt, Selectable, VirtualListScrollHandle, button::ButtonVariants, popover::Popover,
    },
    rems,
};
mod picker_rows;
mod preview;
use picker_rows::PickerRows;
use preview::LinkedItemPreview;

pub(super) enum ConnectionEvent {
    Changed,
    Configure(Uuid),
    OpenBoard(Uuid),
    OpenItem(OpenLinkedItem),
    AccessLost(EditError),
}
impl EventEmitter<ConnectionEvent> for ConnectionPicker {}

pub(super) struct ConnectionPicker {
    binding: session::Session,
    board: Uuid,
    column: BoardColumn,
    item: Uuid,
    name: String,
    preview: ConnectionCell,
    loaded: Option<ConnectionCell>,
    selected: Vec<ConnectionLink>,
    latest: Option<ConnectionCell>,
    choices: Vec<ConnectionItemChoice>,
    next_offset: u32,
    page: CandidatePage,
    target: Option<Uuid>,
    search: Entity<InputState>,
    query: String,
    connected_only: bool,
    editable: bool,
    configurable: bool,
    blocked: bool,
    available: bool,
    presentation: UiPresentation,
    open: bool,
    hovered: bool,
    loading: bool,
    busy: bool,
    failed: bool,
    error: Option<String>,
    generation: u64,
    focus: FocusHandle,
    results_focus: FocusHandle,
    scroll: VirtualListScrollHandle,
    rows: Option<PickerRows>,
    reader: Option<Task<()>>,
    finder: Option<Task<()>>,
    request: Option<Task<()>>,
    linked_preview: Option<Entity<LinkedItemPreview>>,
    _search: Subscription,
    _focus: Vec<Subscription>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CandidatePage {
    Idle,
    Loading,
    More,
    Complete,
    Failed,
}

fn failure(error: EditError) -> &'static str {
    match error {
        EditError::Conflict => {
            "This item or column changed. Review latest connections before retrying."
        }
        EditError::PermissionDenied => "You no longer have permission to change these connections.",
        EditError::Missing => "This item or column is no longer available.",
        EditError::SessionRejected => "Your session has ended. Your selection is retained.",
        EditError::InvalidDraft => {
            "These connections could not be saved. Check the selected items."
        }
        EditError::DependencyCycle => "This dependency would create a cycle. Choose another item.",
        EditError::Transport => {
            "The server could not be reached. Retry when the connection is restored."
        }
        _ => "Could not load or save connections. Check your connection and retry.",
    }
}

impl ConnectionPicker {
    fn new(
        binding: session::Session,
        board: Uuid,
        column: &BoardColumn,
        accepted: &TypedCell,
        name: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (CellValue::ConnectBoards(preview) | CellValue::Dependency(preview)) = &accepted.value
        else {
            unreachable!("connection cells only")
        };
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search or add item"));
        let events = cx.subscribe_in(&search, w, |picker, search, event, w, cx| {
            if picker.open && matches!(event, InputEvent::Change) {
                let query = search.read(cx).value();
                if picker.query.as_str() != query.as_ref() {
                    picker.query = query.to_string();
                    picker.restart_search(true, w, cx);
                }
            }
        });
        let focus = cx.focus_handle().tab_stop(true);
        let owner = cx.weak_entity();
        let focused = w.on_focus_in(&focus, cx, move |_, cx| {
            let _ = owner.update(cx, |_, cx| cx.notify());
        });
        let owner = cx.weak_entity();
        let blurred = w.on_focus_out(&focus, cx, move |_, _, cx| {
            let _ = owner.update(cx, |_, cx| cx.notify());
        });
        let results_focus = cx.focus_handle();
        let result_blurred = cx.on_focus_lost(w, |picker, w, cx| {
            // Culling the focused row leaves its viewport as the closest mounted focus target.
            if picker.open
                && w.focus_lost_restore_target(cx).as_ref() == Some(&picker.results_focus)
            {
                picker.results_focus.focus(w, cx);
            }
        });
        Self {
            binding,
            board,
            column: column.clone(),
            item: accepted.item_id,
            name,
            preview: preview.clone(),
            loaded: None,
            selected: Vec::new(),
            latest: None,
            choices: Vec::new(),
            next_offset: 0,
            page: CandidatePage::Idle,
            target: column
                .connection_config
                .as_ref()
                .and_then(|c| c.board_ids.first().copied()),
            search,
            query: String::new(),
            connected_only: false,
            editable: false,
            configurable: false,
            blocked: false,
            available: true,
            presentation: UiPresentation::default(),
            open: false,
            hovered: false,
            loading: false,
            busy: false,
            failed: false,
            error: None,
            generation: 0,
            focus,
            results_focus,
            scroll: VirtualListScrollHandle::new(),
            rows: None,
            reader: None,
            finder: None,
            request: None,
            linked_preview: None,
            _search: events,
            _focus: vec![focused, blurred, result_blurred],
        }
    }
    pub(super) fn configure(
        &mut self,
        presentation: UiPresentation,
        editable: bool,
        configurable: bool,
        blocked: bool,
        cx: &mut Context<Self>,
    ) {
        if self.open && self.editable && !editable {
            self.connected_only = true;
            self.reset_search();
        }
        self.presentation = presentation;
        self.editable = editable;
        self.configurable = configurable;
        self.blocked = blocked;
        cx.notify();
    }
    pub(super) fn pending(&self) -> bool {
        self.busy || self.failed
    }
    pub(super) fn has_work(&self) -> bool {
        self.is_open() || self.pending()
    }
    pub(super) fn is_open(&self) -> bool {
        self.open || self.linked_preview.is_some()
    }
    fn selection_disabled(&self) -> bool {
        !self.editable
            || self.busy
            || self.failed
            || self.loading
            || !self.available
            || !self.loaded.as_ref().is_some_and(|cell| !cell.has_more)
    }
    fn fail(&mut self, error: EditError, cx: &mut Context<Self>) {
        self.error = Some(failure(error).into());
        if matches!(
            error,
            EditError::SessionRejected | EditError::PermissionDenied
        ) {
            cx.emit(ConnectionEvent::AccessLost(error));
        }
    }
    fn show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_open()
            || self.blocked
            || !self.available
            || (!self.editable && self.preview.total_count == 0)
        {
            return;
        }
        if !self.editable
            && self.preview.total_count == 1
            && let Some(link) = self.preview.links.first().filter(|link| link.available)
        {
            self.open_preview(link.clone(), self.focus.clone(), w, cx);
            return;
        }
        self.open = true;
        self.connected_only = !self.editable;
        self.loaded = None;
        self.selected.clone_from(&self.preview.links);
        self.latest = None;
        self.error = None;
        self.query.clear();
        self.search.update(cx, |input, cx| {
            input.set_value("", w, cx);
            input.focus(w, cx);
        });
        self.load(w, cx);
        self.restart_search(false, w, cx);
        cx.notify();
    }
    pub(super) fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.linked_preview.take().is_some() {
            w.close_dialog(cx);
            self.focus.focus(w, cx);
            cx.notify();
            return true;
        }
        if !self.open {
            return false;
        }
        if !self.pending() {
            self.open = false;
            self.reader = None;
            self.reset_search();
            self.focus.focus(w, cx);
        }
        cx.notify();
        true
    }
    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending() {
            return;
        }
        self.loading = true;
        self.error = None;
        self.rows = None;
        let (binding, board, column, item) =
            (self.binding.clone(), self.board, self.column.id, self.item);
        self.reader = Some(cx.spawn_in(w, async move |picker, cx| {
            let result = binding.connection_cell(board, column, item).await;
            let _ = picker.update(cx, |picker, cx| {
                if !picker.open || !picker.available {
                    return;
                }
                picker.loading = false;
                match result {
                    Ok(cell) => {
                        picker.selected = cell.links.clone();
                        picker.preview = cell.clone();
                        picker.loaded = Some(cell);
                    }
                    Err(error) => picker.fail(error, cx),
                }
                picker.rows = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn reset_search(&mut self) {
        self.generation += 1;
        self.finder = None;
        self.choices.clear();
        self.next_offset = 0;
        self.page = CandidatePage::Idle;
        self.rows = None;
        self.scroll.set_offset(gpui_kit::Point::default());
    }

    fn restart_search(&mut self, debounce: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.reset_search();
        self.request_page(debounce, w, cx);
        cx.notify();
    }

    fn request_page(&mut self, debounce: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target else { return };
        if !self.open
            || !self.available
            || !self.editable
            || self.connected_only
            || matches!(self.page, CandidatePage::Loading | CandidatePage::Complete)
        {
            return;
        }
        if self.query.encode_utf16().count() > 240 {
            self.page = CandidatePage::Failed;
            self.rows = None;
            cx.notify();
            return;
        }
        let generation = self.generation;
        let search = self.query.clone();
        self.page = CandidatePage::Loading;
        self.rows = None;
        let offset = self.next_offset;
        let (binding, board, column) = (self.binding.clone(), self.board, self.column.id);
        self.finder = Some(cx.spawn_in(w, async move |picker, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
            let result = binding
                .connection_items(board, column, target, search, offset)
                .await;
            let _ = picker.update(cx, |picker, cx| {
                picker.accept_page(generation, offset, result, cx);
            });
        }));
        cx.notify();
    }
    fn accept_page(
        &mut self,
        generation: u64,
        offset: u32,
        result: Result<ConnectionItemPage, EditError>,
        cx: &mut Context<Self>,
    ) {
        if !self.open
            || !self.available
            || generation != self.generation
            || self.page != CandidatePage::Loading
            || offset != self.next_offset
        {
            return;
        }
        self.page = match result {
            Ok(page) => {
                // Offset tracks server rows, including duplicates if rows moved between reads.
                self.next_offset += page.items.len() as u32;
                let mut ids = self
                    .choices
                    .iter()
                    .map(|choice| choice.id)
                    .collect::<std::collections::HashSet<_>>();
                if self.column.kind == ColumnKind::Dependency {
                    ids.insert(self.item);
                }
                self.choices.extend(
                    page.items
                        .into_iter()
                        .filter(|choice| ids.insert(choice.id)),
                );
                if page.has_more {
                    CandidatePage::More
                } else {
                    CandidatePage::Complete
                }
            }
            Err(_) => CandidatePage::Failed,
        };
        self.rows = None;
        cx.notify();
    }
    fn toggle(&mut self, choice: ConnectionItemChoice, w: &mut Window, cx: &mut Context<Self>) {
        if self.selection_disabled() {
            return;
        }
        let existing = self.selected.iter().any(|link| link.item_id == choice.id);
        let mut next = self.selected.clone();
        if existing {
            next.retain(|link| link.item_id != choice.id);
        } else {
            if next.len() >= 100 {
                return;
            }
            if !self
                .column
                .connection_config
                .as_ref()
                .is_some_and(|c| c.allow_multiple)
            {
                next.clear();
            }
            next.push(ConnectionLink::new(
                choice.id,
                choice.board_id,
                choice.name,
                true,
            ));
        }
        self.save(next, false, w, cx);
    }
    fn save(
        &mut self,
        next: Vec<ConnectionLink>,
        use_latest: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.editable || !self.available {
            return;
        }
        let Some(baseline) = (if use_latest {
            self.latest.as_ref()
        } else {
            self.loaded.as_ref()
        }) else {
            return;
        };
        if baseline.has_more || next.len() > 100 {
            return;
        }
        let input = SaveBoardConnections::new(
            baseline.item_revision,
            baseline.column_revision,
            next.iter().map(|link| link.item_id).collect(),
        );
        self.selected = next.clone();
        self.rows = None;
        self.busy = true;
        self.failed = false;
        self.error = None;
        let (binding, board, column, item) =
            (self.binding.clone(), self.board, self.column.id, self.item);
        self.request = Some(cx.spawn_in(w, async move |picker, cx| {
            let result = binding.save_connections(board, column, item, input).await;
            let _ = picker.update(cx, |picker, cx| {
                picker.busy = false;
                match result {
                    Ok(mut cell) => {
                        // Cold reads are UUID-sorted; an open picker retains the user's order.
                        let mut ordered = next
                            .iter()
                            .filter_map(|wanted| {
                                cell.links
                                    .iter()
                                    .find(|saved| saved.item_id == wanted.item_id)
                                    .cloned()
                            })
                            .collect::<Vec<_>>();
                        ordered.extend(
                            cell.links
                                .iter()
                                .filter(|saved| {
                                    !next.iter().any(|wanted| wanted.item_id == saved.item_id)
                                })
                                .cloned(),
                        );
                        cell.links = ordered.clone();
                        picker.selected = ordered;
                        picker.preview = cell.clone();
                        picker.loaded = Some(cell);
                        picker.latest = None;
                        picker.rows = None;
                        cx.emit(ConnectionEvent::Changed);
                    }
                    Err(error) => {
                        picker.failed = true;
                        picker.fail(error, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let (binding, board, column, item) =
            (self.binding.clone(), self.board, self.column.id, self.item);
        self.request = Some(cx.spawn_in(w, async move |picker, cx| {
            let result = binding.connection_cell(board, column, item).await;
            let _ = picker.update(cx, |picker, cx| {
                picker.busy = false;
                match result {
                    Ok(cell) => picker.latest = Some(cell),
                    Err(error) => picker.fail(error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn content(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let touch = self.presentation.is_touch();
        let width = (w.viewport_size().width - w.rem_size() * 1.5).min(w.rem_size() * 25.);
        let dependency = self.column.kind == ColumnKind::Dependency;
        let title = if dependency {
            "Depends on"
        } else if self.editable {
            "Choose items"
        } else {
            "Linked items"
        };
        let mut body = div()
            .id("connection-picker")
            .role(Role::Dialog)
            .aria_label(title)
            .test_support()
            .flex()
            .flex_col()
            .gap_0()
            .w(width)
            .min_w_0()
            .max_h((w.viewport_size().height - w.rem_size() * 3.).min(w.rem_size() * 31.25))
            .p_4()
            .capture_action(cx.listener(|picker, _: &Cancel, w, cx| {
                picker.cancel(w, cx);
                cx.stop_propagation();
            }))
            .capture_action(
                cx.listener(|picker, _: &gpui_kit::component::input::Escape, w, cx| {
                    picker.cancel(w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(rems(0.375))
                    .mb(rems(1.375))
                    .child(
                        div()
                            .flex_1()
                            .text_size(rems(1.))
                            .font_medium()
                            .child(title),
                    )
                    .when(self.editable && !dependency, |header| {
                        header.child(
                            Button::new("connection-settings")
                                .ghost()
                                .small()
                                .accessibility_label("Boards settings")
                                .child(div().text_size(rems(0.875)).child("Boards settings"))
                                .icon(IconName::Settings2)
                                .disabled(self.pending() || !self.configurable)
                                .on_click(cx.listener(|picker, _, w, cx| {
                                    if picker.pending() || !picker.configurable {
                                        return;
                                    }
                                    picker.cancel(w, cx);
                                    cx.emit(ConnectionEvent::Configure(picker.column.id));
                                })),
                        )
                    })
                    .child(
                        Button::new("connection-close")
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .accessibility_label("Close item picker")
                            .disabled(self.pending())
                            .on_click(cx.listener(|picker, _, w, cx| {
                                picker.cancel(w, cx);
                            })),
                    ),
            );
        if let Some(text) = self
            .preview
            .original_text
            .as_ref()
            .filter(|text| !text.is_empty())
        {
            let text = format!("Original text: {text}");
            body = body.child(
                div()
                    .id("connection-original-text")
                    .test_support()
                    .aria_label(text.clone())
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .mb_3()
                    .child(text),
            );
        }
        let boards = self
            .column
            .connection_config
            .as_ref()
            .map_or(&[][..], |c| c.board_ids.as_slice());
        if !dependency && boards.len() > 1 {
            let target = self.target;
            let owner = cx.weak_entity();
            let known = self.column.connected_boards.clone();
            let boards = boards.to_vec();
            let title = known
                .iter()
                .find(|board| Some(board.id) == target)
                .map_or("Unavailable board", |board| board.name.as_str())
                .to_owned();
            body = body.child(
                Button::new("connection-board")
                    .label(title)
                    .ghost()
                    .w_full()
                    .font_semibold()
                    .text_size(rems(1.))
                    .mb(rems(0.625))
                    .accessibility_label("Connected board")
                    .disabled(self.pending())
                    .dropdown_menu(move |mut menu, _, _| {
                        for id in &boards {
                            let id = *id;
                            let name = known
                                .iter()
                                .find(|board| board.id == id)
                                .map_or("Unavailable board", |board| board.name.as_str());
                            let owner = owner.clone();
                            menu = menu.item(
                                PopupMenuItem::new(name.to_owned())
                                    .checked(Some(id) == target)
                                    .on_click(move |_, w, cx| {
                                        let _ = owner.update(cx, |picker, cx| {
                                            picker.target = Some(id);
                                            picker.restart_search(false, w, cx);
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            );
        } else {
            let title = self
                .column
                .connected_boards
                .first()
                .map_or(self.column.title.as_str(), |board| board.name.as_str())
                .to_owned();
            body = body.child(
                div()
                    .id("connection-fixed-board")
                    .test_support()
                    .aria_label(title.clone())
                    .font_semibold()
                    .flex_shrink_0()
                    .text_size(rems(1.))
                    .px_2()
                    .mb(rems(0.625))
                    .child(title),
            );
        }
        body = body.child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(rems(0.3125))
                .mb(rems(1.75))
                .child(
                    Input::new(&self.search)
                        .id("connection-search")
                        .aria_label("Search items to connect")
                        .prefix(IconName::Search)
                        .text_size(rems(0.875))
                        .h(rems(if touch { 2.75 } else { 2. }))
                        .px(rems(0.625))
                        .py_0()
                        .rounded(rems(0.1875))
                        .focus_ring(false)
                        .when(
                            self.search.read(cx).focus_handle(cx).is_focused(w),
                            |input| input.border_color(cx.theme().primary),
                        )
                        .flex_1()
                        .when(touch, |input| input.large()),
                )
                .when(self.editable, |row| {
                    row.child(
                        Button::new("connection-filter")
                            .ghost()
                            .icon(IconName::ListFilter)
                            .accessibility_label("Show connected items")
                            .selected(self.connected_only)
                            .on_click(cx.listener(|picker, _, w, cx| {
                                picker.connected_only = !picker.connected_only;
                                picker.restart_search(false, w, cx);
                            })),
                    )
                }),
        );
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("connection-error")
                    .role(Role::Alert)
                    .test_support()
                    .text_color(cx.theme().danger)
                    .mb_2()
                    .child(error.clone()),
            );
        }
        if self.loaded.is_none() && !self.loading {
            body = body.child(
                Button::new("connection-retry-load")
                    .label("Retry linked items")
                    .on_click(cx.listener(|picker, _, w, cx| picker.load(w, cx))),
            );
        }
        if self.loaded.as_ref().is_some_and(|cell| cell.has_more) {
            body = body.child("This cell has more than 100 links. Editing is unavailable so the complete selection is retained.");
        }
        if self.failed {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .my_2()
                    .p_2()
                    .border_1()
                    .border_color(cx.theme().danger)
                    .child("Your selection has not been saved.")
                    .child(
                        Button::new("connection-retry-save")
                            .label("Retry save")
                            .disabled(self.busy)
                            .on_click(cx.listener(|picker, _, w, cx| {
                                picker.save(picker.selected.clone(), false, w, cx)
                            })),
                    )
                    .child(
                        Button::new("connection-review")
                            .label("Review latest connections")
                            .disabled(self.busy)
                            .on_click(cx.listener(|picker, _, w, cx| picker.review(w, cx))),
                    )
                    .child(
                        Button::new("connection-discard")
                            .label("Discard unsaved selection")
                            .disabled(self.busy)
                            .on_click(cx.listener(|picker, _, _, cx| {
                                picker.selected = picker
                                    .loaded
                                    .as_ref()
                                    .map_or_else(Vec::new, |cell| cell.links.clone());
                                picker.failed = false;
                                picker.error = None;
                                picker.latest = None;
                                picker.rows = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(latest) = &self.latest {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .my_2()
                    .p_2()
                    .bg(cx.theme().muted)
                    .child("Latest saved connections")
                    .child(if latest.links.is_empty() {
                        "No linked items".into()
                    } else {
                        latest
                            .links
                            .iter()
                            .map(|link| link.item_name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .child(
                        Button::new("connection-use-revision")
                            .label("Save my selection using this revision")
                            .disabled(self.busy || latest.has_more)
                            .on_click(cx.listener(|picker, _, w, cx| {
                                picker.save(picker.selected.clone(), true, w, cx)
                            })),
                    ),
            );
        }
        body = body.child(self.result_list(w, cx));
        body.into_any_element()
    }
}

impl Render for ConnectionPicker {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let change = owner.clone();
        let readonly_empty = !self.editable && self.preview.total_count == 0;
        let readonly_unavailable = !self.editable
            && self.preview.total_count == 1
            && !self
                .preview
                .links
                .first()
                .is_some_and(|link| link.available);
        let prompt = !readonly_empty && (self.open || self.hovered || self.focus.is_focused(w));
        let original_text = self
            .preview
            .original_text
            .as_deref()
            .filter(|text| !text.is_empty());
        let summary = self.preview.links.first().map_or_else(
            || {
                if self.presentation.is_touch()
                    && self.column.kind == ColumnKind::Dependency
                    && !prompt
                    && original_text.is_none()
                {
                    "Not Required".to_owned()
                } else {
                    original_text
                        .unwrap_or(if prompt { "Connect item" } else { "-" })
                        .to_owned()
                }
            },
            |link| link.item_name.clone(),
        );
        let summary = div()
            .id(key(format!(
                "connection-summary-{}-{}",
                self.column.id, self.item
            )))
            .test_support()
            .aria_label(summary.clone())
            .relative()
            .flex_1()
            .min_w_0()
            .h(rems(1.625))
            .line_height(rems(1.625))
            .text_size(rems(0.8125))
            .text_center()
            .truncate()
            .when(
                self.preview.total_count == 0 && original_text.is_some(),
                |summary| summary.text_color(cx.theme().muted_foreground),
            )
            .when(!readonly_empty, |summary| {
                summary
                    .pl(rems(0.875))
                    .pr(rems(0.5625))
                    .rounded(rems(0.1875))
                    .overflow_hidden()
                    .bg(cx.theme().muted)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(rems(0.3125))
                            .bg(cx.theme().info),
                    )
            })
            .when(
                self.preview.total_count == 0 && original_text.is_some(),
                |summary| {
                    let text = format!("Original text: {}", original_text.unwrap_or_default());
                    summary.tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(w, cx)
                    })
                },
            )
            .child(summary);
        let summary = div()
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(rems(0.1875))
            .child(summary)
            .when(self.preview.total_count > 1, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(rems(0.6875))
                        .child(format!("+{}", self.preview.total_count - 1)),
                )
            });
        Popover::new(key(format!(
            "connection-popover-{}-{}",
            self.column.id, self.item
        )))
        .open(self.open)
        .overlay_closable(!self.pending() && self.linked_preview.is_none())
        .p_0()
        .trigger_style(gpui_kit::StyleRefinement::default().w_full().h_full())
        .track_focus(&self.search.read(cx).focus_handle(cx))
        .on_open_change(move |open, w, cx| {
            let _ = change.update(cx, |picker, cx| {
                if *open {
                    picker.show(w, cx);
                } else if picker.linked_preview.is_none() {
                    picker.cancel(w, cx);
                }
            });
        })
        .trigger(
            Button::new(key(format!(
                "connection-cell-{}-{}",
                self.column.id, self.item
            )))
            .ghost()
            .rounded_none()
            .w_full()
            .h_full()
            .gap(rems(0.1875))
            .px(rems(0.4375))
            .py(rems(0.1875))
            .track_focus(&self.focus)
            .accessibility_label(format!(
                "Connect item: {} for {}",
                self.column.title, self.name
            ))
            .child(summary)
            .disabled(self.blocked || !self.available || readonly_empty || readonly_unavailable)
            .on_hover(cx.listener(|picker, hovered, _, cx| {
                if picker.hovered != *hovered {
                    picker.hovered = *hovered;
                    cx.notify();
                }
            }))
            .when(self.presentation.is_touch(), |button| {
                button.min_h(rems(2.75))
            }),
        )
        .content(move |_, w, cx| {
            owner
                .update(cx, |picker, cx| picker.content(w, cx))
                .unwrap_or_else(|_| div().into_any_element())
        })
    }
}

pub(super) struct ConnectionSettings {
    binding: session::Session,
    board: Uuid,
    selected: Vec<Uuid>,
    allow_multiple: bool,
    known: Vec<ConnectionBoardChoice>,
    choices: Vec<ConnectionBoardChoice>,
    search: Entity<InputState>,
    disabled: bool,
    touch: bool,
    loading: bool,
    error: bool,
    more: bool,
    generation: u64,
    request: Option<Task<()>>,
    _search: Subscription,
}
impl ConnectionSettings {
    pub(super) fn new(
        binding: session::Session,
        board: Uuid,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search boards"));
        let events = cx.subscribe_in(&search, w, |settings, _, event, w, cx| {
            if matches!(event, InputEvent::Change) {
                settings.load(false, w, cx);
            }
        });
        Self {
            binding,
            board,
            selected: Vec::new(),
            allow_multiple: true,
            known: Vec::new(),
            choices: Vec::new(),
            search,
            disabled: false,
            touch,
            loading: false,
            error: false,
            more: false,
            generation: 0,
            request: None,
            _search: events,
        }
    }
    pub(super) fn config(&self) -> ConnectionConfig {
        ConnectionConfig::new(self.selected.clone(), self.allow_multiple)
    }
    pub(super) fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        cx.notify();
    }
    pub(super) fn prepare(
        &mut self,
        column: Option<&BoardColumn>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(column) = column {
            self.selected = column
                .connection_config
                .as_ref()
                .map_or_else(Vec::new, |config| config.board_ids.clone());
            self.allow_multiple = column
                .connection_config
                .as_ref()
                .is_none_or(|config| config.allow_multiple);
            self.known = column.connected_boards.clone();
        }
        self.load(false, w, cx);
    }
    fn toggle(&mut self, id: Uuid, checked: bool, cx: &mut Context<Self>) {
        if self.disabled || (checked && self.selected.len() >= 50) {
            return;
        }
        self.selected.retain(|selected| *selected != id);
        if checked {
            self.selected.push(id);
        }
        cx.notify();
    }
    fn load(&mut self, append: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let search = self.search.read(cx).value().to_string();
        if !append {
            self.choices.clear();
            self.more = false;
        }
        if search.encode_utf16().count() > 240 {
            self.error = true;
            self.loading = false;
            self.request = None;
            cx.notify();
            return;
        }
        self.loading = true;
        self.error = false;
        let (binding, board, offset) = (
            self.binding.clone(),
            self.board,
            if append { self.choices.len() as u32 } else { 0 },
        );
        self.request = Some(cx.spawn_in(w, async move |settings, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let result = binding.connection_boards(board, search, offset).await;
            let _ = settings.update(cx, |settings, cx| {
                if generation != settings.generation {
                    return;
                }
                settings.loading = false;
                match result {
                    Ok(page) => {
                        for board in &page.items {
                            if !settings.known.iter().any(|known| known.id == board.id) {
                                settings.known.push(board.clone());
                            }
                        }
                        settings.choices.extend(page.items);
                        settings.more = page.has_more;
                    }
                    Err(_) => settings.error = true,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
impl Render for ConnectionSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("connection-settings-form")
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child("Connect boards")
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Choose the local boards whose items can be linked from this column."),
            );
        let mut chips = div().flex().flex_wrap().gap_1();
        for id in &self.selected {
            let id = *id;
            let name = self
                .known
                .iter()
                .find(|board| board.id == id)
                .map_or("Unavailable board", |board| board.name.as_str())
                .to_owned();
            chips = chips.child(
                Button::new(key(format!("connection-disconnect-{id}")))
                    .small()
                    .label(format!("{name} ×"))
                    .accessibility_label(format!("Disconnect board {name}"))
                    .disabled(self.disabled)
                    .on_click(
                        cx.listener(move |settings, _, _, cx| settings.toggle(id, false, cx)),
                    ),
            );
        }
        body = body.child(chips).child("Search boards").child(
            Input::new(&self.search)
                .id("connection-board-search")
                .aria_label("Search boards")
                .disabled(self.disabled)
                .when(self.touch, |input| input.large()),
        );
        let mut choices = div()
            .id("connection-board-choices")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(rems(12.5))
            .overflow_y_scroll();
        for choice in &self.choices {
            let id = choice.id;
            let checked = self.selected.contains(&id);
            choices = choices.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        Checkbox::new(key(format!("connection-board-choice-{id}")))
                            .label(choice.name.clone())
                            .checked(checked)
                            .disabled(self.disabled || (!checked && self.selected.len() >= 50))
                            .when(self.touch, |checkbox| checkbox.min_h(rems(2.75)))
                            .on_click(cx.listener(move |settings, checked, _, cx| {
                                settings.toggle(id, *checked, cx)
                            })),
                    )
                    .child(
                        div()
                            .pl_6()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(choice.workspace_name.clone()),
                    ),
            );
        }
        if self.loading {
            choices = choices.child("Loading boards…");
        } else if self.choices.is_empty() && !self.error {
            choices = choices.child("No matching boards.");
        }
        body = body.child(choices);
        if self.error {
            body = body
                .child(
                    div()
                        .id("connection-boards-error")
                        .role(Role::Alert)
                        .test_support()
                        .text_color(cx.theme().danger)
                        .child("Could not load boards."),
                )
                .child(
                    Button::new("connection-boards-retry")
                        .label("Retry boards")
                        .disabled(self.disabled || self.loading)
                        .on_click(cx.listener(|settings, _, w, cx| settings.load(false, w, cx))),
                );
        }
        if self.more {
            body = body.child(
                Button::new("connection-boards-more")
                    .label("Load more boards")
                    .disabled(self.disabled || self.loading)
                    .on_click(cx.listener(|settings, _, w, cx| settings.load(true, w, cx))),
            );
        }
        body.child(div().text_xs().text_color(cx.theme().muted_foreground).child("Removing a board from this selection retains existing links. You can still remove those links individually."))
            .child(Checkbox::new("connection-allow-multiple").label("Allow linking multiple items").checked(self.allow_multiple).disabled(self.disabled).on_click(cx.listener(|settings, checked, _, cx| { settings.allow_multiple = *checked; cx.notify(); })))
            .child(div().flex().flex_wrap().gap_2().child(Checkbox::new("connection-two-way").label("Create a two-way connection").disabled(true)).child(div().text_xs().text_color(cx.theme().muted_foreground).child("Not available yet")))
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, test::TestWindowExt};

    #[gpui_kit::test]
    fn connections_original_text_fallback_note_links_and_readonly_empty(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            let mut read = snapshot(true);
            for cell in &mut read.cells {
                cell.value = CellValue::ConnectBoards(
                    ConnectionCell::new(1, 1, Vec::new(), 0, false)
                        .with_original_text(Some("  Ink; Sketch  ".into())),
                );
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            let summary = format!("connection-summary-{}-{}", ids().0, ids().1);
            assert_eq!(w.find(summary.clone()).label(), Some("  Ink; Sketch  "));
            w.click(trigger(), cx);
            let picker = table.read(cx).columns.connections[&ids()].clone();
            ready(&picker, cx);
            w.render_frame(cx);
            assert_eq!(
                w.find("connection-original-text").label(),
                Some("Original text:   Ink; Sketch  ")
            );
            w.click("connection-close", cx);
            picker.update(cx, |picker, cx| {
                picker.preview = ConnectionCell::new(1, 1, vec![link(801, "Ink")], 1, false)
                    .with_original_text(Some("Unmatched source".into()));
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(summary.clone()).label(), Some("Ink"));
            picker.update(cx, |picker, cx| {
                picker.editable = false;
                picker.preview = ConnectionCell::new(1, 1, Vec::new(), 0, false)
                    .with_original_text(Some("Source only".into()));
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(summary).label(), Some("Source only"));
            assert_eq!(w.find(trigger()).disabled(), Some(true));
            w.click(trigger(), cx);
            assert!(!picker.read(cx).is_open());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn touch_dependency_empty_reads_not_required(cx: &mut TestAppContext) {
        use crate::UiPresentation;
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            let mut read = snapshot(false);
            read.columns[1].kind = ColumnKind::Dependency;
            read.columns[1].title = "Dependency".into();
            read.columns[1].connection_config = Some(ConnectionConfig::new(vec![target()], true));
            for cell in &mut read.cells {
                cell.value = CellValue::Dependency(ConnectionCell::new(1, 1, Vec::new(), 0, false));
            }
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            let summary = format!("connection-summary-{}-{}", ids().0, ids().1);
            assert_eq!(w.find(summary).label(), Some("Not Required"));
        })
        .unwrap();
    }

    pub(super) fn ids() -> (Uuid, Uuid) {
        (Uuid::from_u128(501), Uuid::from_u128(59))
    }
    pub(super) fn target() -> Uuid {
        Uuid::from_u128(800)
    }
    pub(super) fn link(id: u128, name: &str) -> ConnectionLink {
        ConnectionLink::new(Uuid::from_u128(id), target(), name.into(), true)
    }
    fn choice(id: u128, name: &str) -> ConnectionItemChoice {
        ConnectionItemChoice::new(
            Uuid::from_u128(id),
            target(),
            name.into(),
            "Review".into(),
            "work".into(),
            "Work".into(),
            "#0073ea".into(),
        )
    }
    pub(super) fn snapshot(multiple: bool) -> ColumnTable {
        let mut read = super::super::columns::tests::snapshot(240);
        read.columns[1].kind = ColumnKind::ConnectBoards;
        read.columns[1].title = "Connect boards".into();
        read.columns[1].connection_config = Some(ConnectionConfig::new(vec![target()], multiple));
        read.columns[1].connected_boards = vec![ConnectionBoardChoice::new(
            target(),
            "Review".into(),
            "Workspace".into(),
        )];
        for cell in &mut read.cells {
            cell.value = CellValue::ConnectBoards(ConnectionCell::new(
                1,
                1,
                vec![link(801, "Ink")],
                1,
                false,
            ));
        }
        read
    }
    pub(super) fn ready(picker: &Entity<ConnectionPicker>, cx: &mut App) {
        picker.update(cx, |picker, cx| {
            picker.reader = None;
            picker.finder = None;
            picker.loading = false;
            picker.loaded = Some(ConnectionCell::new(4, 2, vec![link(801, "Ink")], 1, false));
            picker.selected = vec![link(801, "Ink")];
            picker.choices = vec![choice(801, "Ink"), choice(802, "Sketch")];
            picker.page = CandidatePage::Complete;
            picker.rows = None;
            picker.error = None;
            cx.notify();
        });
    }
    pub(super) fn trigger() -> String {
        format!("connection-cell-{}-{}", ids().0, ids().1)
    }

    #[gpui_kit::test]
    fn connections_picker_culls_linked_and_candidate_rows_and_retries_the_boundary(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let row_id = |id| format!("connection-choice-{}", Uuid::from_u128(id));
        let scroll = |distance| {
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(distance)))
        };
        let picker = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| table.accept_columns(snapshot(true), w, cx));
                w.render_frame(cx);
                w.click(trigger(), cx);
                let picker = table.read(cx).columns.connections[&ids()].clone();
                ready(&picker, cx);
                picker.update(cx, |picker, cx| {
                    let links: Vec<_> = (1_000..1_036)
                        .map(|id| link(id, &format!("Candidate {id}")))
                        .collect();
                    picker.loaded = Some(ConnectionCell::new(4, 2, links.clone(), 36, false));
                    picker.selected = links;
                    picker.choices = (1_000..1_050)
                        .map(|id| {
                            let mut item = choice(id, &format!("Candidate {id}"));
                            if id >= 1_020 {
                                item.group_id = "reserve".into();
                                item.group_name = "Reserve".into();
                            }
                            item
                        })
                        .collect();
                    picker.page = CandidatePage::More;
                    picker.next_offset = 50;
                    cx.notify();
                });
                w.render_frame(cx);
                assert!(
                    w.find(format!("connection-linked-{}", Uuid::from_u128(1_000)))
                        .visible()
                );
                assert!(
                    w.try_find(format!("connection-linked-{}", Uuid::from_u128(1_035)))
                        .is_none()
                );
                assert!(w.try_find(row_id(1_000)).is_none());

                w.scroll("connection-results", scroll(-1_350.), cx);
                assert!(
                    w.try_find(format!("connection-linked-{}", Uuid::from_u128(1_000)))
                        .is_none()
                );
                assert!(w.find("connection-group-work").visible());
                assert_eq!(w.find(row_id(1_000)).checked(), Some(true));
                assert!(w.try_find(row_id(1_049)).is_none());
                assert!(picker.read(cx).page == CandidatePage::More);

                w.scroll("connection-results", scroll(-5_000.), cx);
                assert!(w.find(row_id(1_049)).visible());
                assert!(w.try_find(row_id(1_000)).is_none());
                picker
            })
            .unwrap();
        cx.run_until_parked();

        cx.update_window(window, |_, w, cx| {
            assert!(picker.read(cx).page == CandidatePage::Failed);
            assert_eq!(picker.read(cx).next_offset, 50);
            assert_eq!(picker.read(cx).choices.len(), 50);
            w.render_frame(cx);
            w.scroll("connection-results", scroll(-600.), cx);
            assert!(w.find("connection-search-error").visible());
            w.click("connection-retry-search", cx);
            picker.update(cx, |picker, cx| {
                assert!(picker.page == CandidatePage::Loading);
                picker.finder = None;
                let candidates = (1_050..1_060)
                    .map(|id| {
                        let mut item = choice(id, &format!("Candidate {id}"));
                        item.group_id = "reserve".into();
                        item.group_name = "Reserve".into();
                        item
                    })
                    .collect();
                picker.accept_page(
                    picker.generation,
                    50,
                    Ok(ConnectionItemPage::new(candidates, false, 50)),
                    cx,
                );
            });
            w.render_frame(cx);
            assert!(w.try_find(row_id(1_059)).is_none());
            w.scroll("connection-results", scroll(-600.), cx);
            assert!(w.find(row_id(1_059)).visible());
            assert!(w.try_find("connection-group-reserve").is_none());
            assert!(w.try_find("connection-retry-search").is_none());
            w.click(row_id(1_059), cx);
            assert!(picker.read(cx).busy);
            assert_eq!(picker.read(cx).selected.len(), 37);
            assert_eq!(picker.read(cx).selected[0].item_id, Uuid::from_u128(1_000));
            assert_eq!(picker.read(cx).selected[36].item_id, Uuid::from_u128(1_059));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connections_picker_rejects_old_search_results_and_dismisses_with_escape(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let picker = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| table.accept_columns(snapshot(true), w, cx));
                w.render_frame(cx);
                w.click(trigger(), cx);
                let picker = table.read(cx).columns.connections[&ids()].clone();
                assert!(picker.read(cx).page == CandidatePage::Loading);
                w.render_frame(cx);
                assert!(w.find(("connection-unresolved-row", 0usize)).visible());
                assert!(w.try_find("connection-no-matches").is_none());
                ready(&picker, cx);
                w.click("connection-search", cx);
                assert_eq!(w.find("connection-search").focused(), Some(true));
                w.input("a", cx);
                picker
            })
            .unwrap();
        cx.run_until_parked();
        let previous = cx
            .update_window(window, |_, w, cx| {
                let previous = picker.read(cx).generation;
                assert_eq!(picker.read(cx).query, "a");
                w.input("b", cx);
                previous
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            picker.update(cx, |picker, cx| {
                assert_eq!(picker.query, "ab");
                picker.accept_page(
                    previous,
                    0,
                    Ok(ConnectionItemPage::new(
                        vec![choice(803, "Stale")],
                        false,
                        0,
                    )),
                    cx,
                );
                assert!(picker.choices.is_empty());
                assert_eq!(picker.selected, vec![link(801, "Ink")]);
            });
            w.render_frame(cx);
            assert!(w.find("connection-searching").visible());
            assert!(w.try_find("connection-no-matches").is_none());
            let current = picker.read(cx).generation;
            picker.update(cx, |picker, cx| {
                picker.finder = None;
                picker.accept_page(
                    current,
                    0,
                    Ok(ConnectionItemPage::new(Vec::new(), false, 0)),
                    cx,
                );
            });
            w.render_frame(cx);
            assert!(w.find("connection-no-matches").visible());
            assert!(w.try_find(("connection-unresolved-row", 0usize)).is_none());
            w.press("escape", cx);
            assert!(!picker.read(cx).open);
            assert_eq!(w.find(trigger()).focused(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connections_picker_escape_after_scrolling_focused_checkbox(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let picker = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| table.accept_columns(snapshot(true), w, cx));
                w.render_frame(cx);
                w.click(trigger(), cx);
                let picker = table.read(cx).columns.connections[&ids()].clone();
                ready(&picker, cx);
                picker.update(cx, |picker, cx| {
                    picker.choices = (1000..1050)
                        .map(|id| choice(id, &format!("Candidate {id}")))
                        .collect();
                    cx.notify();
                });
                picker
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("connection-search", cx);
            let choice = format!("connection-choice-{}", Uuid::from_u128(1000));
            for _ in 0..12 {
                if w.find(choice.clone()).focused() == Some(true) {
                    break;
                }
                w.press("tab", cx);
            }
            assert_eq!(w.find(choice.clone()).focused(), Some(true));
            w.scroll(
                "connection-results",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-5_000.),
                )),
                cx,
            );
            assert!(w.try_find(choice).is_none());
            w.press("escape", cx);
            assert!(!picker.read(cx).open);
            assert_eq!(w.find(trigger()).focused(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connections_picker_failure_keeps_selection_blocks_close_and_discards_through_controls(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let picker = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| table.accept_columns(snapshot(true), w, cx));
                w.render_frame(cx);
                w.click(trigger(), cx);
                let picker = table.read(cx).columns.connections[&ids()].clone();
                ready(&picker, cx);
                w.render_frame(cx);
                let ink = w
                    .find("connection-result-00000000-0000-0000-0000-000000000321")
                    .bounds();
                let sketch = w
                    .find("connection-result-00000000-0000-0000-0000-000000000322")
                    .bounds();
                assert_eq!(ink.size.height, w.rem_size() * 2.25);
                assert_eq!(sketch.top() - ink.bottom(), w.rem_size() * 0.125);
                assert_eq!(
                    w.find(format!("connection-summary-{}-{}", ids().0, ids().1))
                        .bounds()
                        .size
                        .height,
                    w.rem_size() * 1.625
                );
                assert_eq!(
                    w.find("connection-choice-00000000-0000-0000-0000-000000000321")
                        .checked(),
                    Some(true)
                );
                w.click("connection-choice-00000000-0000-0000-0000-000000000322", cx);
                assert!(picker.read(cx).busy);
                assert_eq!(
                    picker
                        .read(cx)
                        .selected
                        .iter()
                        .map(|link| link.item_id)
                        .collect::<Vec<_>>(),
                    vec![Uuid::from_u128(801), Uuid::from_u128(802)]
                );
                assert_eq!(w.find("connection-close").disabled(), Some(true));
                w.press("escape", cx);
                assert!(picker.read(cx).open);
                picker
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(picker.read(cx).failed);
            assert_eq!(w.find("connection-settings").disabled(), Some(true));
            assert_eq!(w.find("connection-close").disabled(), Some(true));
            w.scroll(
                "connection-results",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-500.),
                )),
                cx,
            );
            assert_eq!(
                w.find("connection-choice-00000000-0000-0000-0000-000000000322")
                    .checked(),
                Some(true)
            );
            assert_eq!(
                w.find("connection-choice-00000000-0000-0000-0000-000000000322")
                    .disabled(),
                Some(true)
            );
            w.click("connection-close", cx);
            w.press("escape", cx);
            table.update(cx, |table, cx| {
                assert!(table.dismiss_top(w, cx));
            });
            assert!(picker.read(cx).open);
            w.click("connection-retry-save", cx);
            assert!(picker.read(cx).busy);
            assert_eq!(
                picker.read(cx).selected,
                vec![link(801, "Ink"), link(802, "Sketch")]
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(picker.read(cx).failed);
            w.click("connection-filter", cx);
            assert!(picker.read(cx).connected_only);
            w.click("connection-discard", cx);
            assert_eq!(picker.read(cx).selected, vec![link(801, "Ink")]);
            assert!(!picker.read(cx).failed);
            w.click("connection-close", cx);
            assert!(!picker.read(cx).open);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn dependency_picker_excludes_itself_and_recovers_a_rejected_cycle(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let board = Uuid::from_u128(201);
        let (column, item) = ids();
        let other = Uuid::from_u128(61);
        let candidate = |id, name: &str| {
            ConnectionItemChoice::new(
                id,
                board,
                name.into(),
                "Review".into(),
                "work".into(),
                "Work".into(),
                "#0073ea".into(),
            )
        };
        let empty = ConnectionCell::new(1, 2, Vec::new(), 0, false);
        let binding = session::Session::with_dependency_for_tests(
            board,
            column,
            item,
            vec![ConnectionItemPage::new(
                vec![candidate(item, "Ink"), candidate(other, "Sketch")],
                false,
                0,
            )],
            vec![empty.clone(), empty.clone()],
            Err(EditError::DependencyCycle),
        );
        let mut read = snapshot(true);
        let definition = &mut read.columns[1];
        definition.kind = ColumnKind::Dependency;
        definition.title = "Dependency".into();
        definition.connection_config = Some(ConnectionConfig::new(vec![board], true));
        definition.connected_boards = vec![ConnectionBoardChoice::new(
            board,
            "Review".into(),
            "Workspace".into(),
        )];
        for cell in &mut read.cells {
            cell.value = CellValue::Dependency(empty.clone());
        }
        let picker = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.binding = binding;
                    table.accept_columns(read, w, cx);
                });
                w.render_frame(cx);
                w.click(trigger(), cx);
                table.read(cx).columns.connections[&(column, item)].clone()
            })
            .unwrap();
        cx.run_until_parked();
        let choose = format!("connection-choice-{other}");
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("connection-picker").label(), Some("Depends on"));
            assert_eq!(w.find("connection-fixed-board").label(), Some("Review"));
            assert!(w.try_find("connection-settings").is_none());
            assert!(w.try_find("connection-board").is_none());
            assert!(w.try_find(format!("connection-choice-{item}")).is_none());
            assert_eq!(picker.read(cx).next_offset, 2);
            assert_eq!(w.find(choose.clone()).checked(), Some(false));
            w.click(choose.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("connection-error").role(), Some(Role::Alert));
            assert_eq!(
                picker.read(cx).error.as_deref(),
                Some("This dependency would create a cycle. Choose another item.")
            );
            assert_eq!(picker.read(cx).selected[0].item_id, other);
            assert_eq!(w.find("connection-close").disabled(), Some(true));
            w.click("connection-retry-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(picker.read(cx).failed);
            w.click("connection-review", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("connection-use-revision").is_some());
            assert_eq!(picker.read(cx).selected[0].item_id, other);
            w.click("connection-discard", cx);
            w.render_frame(cx);
            assert!(w.try_find("connection-error").is_none());
            assert_eq!(w.find(choose).checked(), Some(false));
            w.press("escape", cx);
            assert!(!picker.read(cx).is_open());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connections_single_mode_replaces_and_readonly_has_no_mutation_controls(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(snapshot(false), w, cx));
            w.render_frame(cx);
            w.click(trigger(), cx);
            let picker = table.read(cx).columns.connections[&ids()].clone();
            ready(&picker, cx);
            w.render_frame(cx);
            w.click("connection-choice-00000000-0000-0000-0000-000000000322", cx);
            assert_eq!(picker.read(cx).selected, vec![link(802, "Sketch")]);
            assert!(picker.read(cx).busy);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connections_readonly_picker_lists_links_without_settings_or_remove(cx: &mut TestAppContext) {
        let (window, table) = super::super::tests::visit_titles(cx, false, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                let mut read = snapshot(true);
                for cell in &mut read.cells {
                    cell.value = CellValue::ConnectBoards(ConnectionCell::new(
                        1,
                        1,
                        vec![link(801, "Ink"), link(802, "Sketch")],
                        2,
                        false,
                    ));
                }
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            w.click(trigger(), cx);
            let picker = table.read(cx).columns.connections[&ids()].clone();
            ready(&picker, cx);
            w.render_frame(cx);
            assert_eq!(w.find("connection-picker").label(), Some("Linked items"));
            assert!(w.try_find("connection-settings").is_none());
            assert!(w.try_find("connection-filter").is_none());
            assert!(
                w.try_find("connection-remove-00000000-0000-0000-0000-000000000321")
                    .is_none()
            );
            assert!(w.find("connection-picker").bounds().size.width <= w.viewport_size().width);
            w.click("connection-close", cx);
            assert!(!picker.read(cx).open);
            let mut empty = snapshot(true);
            for cell in &mut empty.cells {
                cell.value =
                    CellValue::ConnectBoards(ConnectionCell::new(1, 1, Vec::new(), 0, false));
            }
            table.update(cx, |table, cx| table.accept_columns(empty, w, cx));
            w.render_frame(cx);
            assert_eq!(w.find(trigger()).disabled(), Some(true));
            w.click(trigger(), cx);
            assert!(!picker.read(cx).open);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connections_settings_catalog_limits_boards_and_keeps_draft_after_failed_save(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let settings = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click("add-column-g-a", cx);
                w.input("connect boards", cx);
                w.click("choose-connect-boards-column", cx);
                assert_eq!(w.find("column-name").value(), Some("Connect boards"));
                let editor = table.read(cx).columns.editor.clone().unwrap();
                let settings = editor.read(cx).connections.clone();
                settings.update(cx, |settings, cx| {
                    settings.request = None;
                    settings.loading = false;
                    settings.choices = vec![ConnectionBoardChoice::new(
                        target(),
                        "Review".into(),
                        "Workspace".into(),
                    )];
                    cx.notify();
                });
                w.render_frame(cx);
                w.click(
                    "connection-board-choice-00000000-0000-0000-0000-000000000320",
                    cx,
                );
                w.click("connection-allow-multiple", cx);
                assert_eq!(
                    settings.read(cx).config(),
                    ConnectionConfig::new(vec![target()], false)
                );
                assert_eq!(w.find("connection-two-way").disabled(), Some(true));
                w.click("column-create", cx);
                assert_eq!(w.find("connection-allow-multiple").disabled(), Some(true));
                settings
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                settings.read(cx).config(),
                ConnectionConfig::new(vec![target()], false)
            );
            assert!(w.find("column-review").visible());
            settings.update(cx, |settings, cx| {
                settings.selected = (1..=50).map(Uuid::from_u128).collect();
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("connection-board-choice-00000000-0000-0000-0000-000000000320")
                    .disabled(),
                Some(true)
            );
        })
        .unwrap();
    }
}

impl Table {
    pub(super) fn accept_connection_cells(
        &mut self,
        read: &ColumnTable,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (id, cell) in &self.columns.connections {
            if !read.cells.iter().any(|accepted| {
                (accepted.column_id, accepted.item_id) == *id
                    && matches!(
                        accepted.value,
                        CellValue::ConnectBoards(_) | CellValue::Dependency(_)
                    )
            }) {
                cell.update(cx, |cell, cx| {
                    if cell.available && cell.open {
                        cell.reader = None;
                        cell.loading = false;
                        cell.reset_search();
                    }
                    cell.available = false;
                    cx.notify();
                });
            }
        }
        self.sync_connection_cells(read, w, cx);
    }

    pub(super) fn sync_connection_cells(
        &mut self,
        read: &ColumnTable,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for accepted in &read.cells {
            if !matches!(
                accepted.value.kind(),
                ColumnKind::ConnectBoards | ColumnKind::Dependency
            ) {
                continue;
            }
            let Some(column) = read.columns.iter().find(|column| {
                column.id == accepted.column_id
                    && matches!(
                        column.kind,
                        ColumnKind::ConnectBoards | ColumnKind::Dependency
                    )
            }) else {
                continue;
            };
            let id = (accepted.column_id, accepted.item_id);
            let name = self.rows.get(&accepted.item_id).map_or_else(
                || "Unavailable item".into(),
                |row| row.read(cx).accepted_title().to_owned(),
            );
            if let Some(cell) = self.columns.connections.get(&id) {
                cell.update(cx, |cell, cx| {
                    let changed = !cell.available
                        || cell.column.revision != column.revision
                        || cell.column.connection_config != column.connection_config
                        || cell.column.connected_boards != column.connected_boards;
                    cell.available = true;
                    cell.column = column.clone();
                    cell.name = name;
                    if changed {
                        let targets = column
                            .connection_config
                            .as_ref()
                            .map_or(&[][..], |config| config.board_ids.as_slice());
                        if !cell.target.is_some_and(|target| targets.contains(&target)) {
                            cell.target = targets.first().copied();
                        }
                        if cell.open {
                            cell.restart_search(false, w, cx);
                            cell.load(w, cx);
                        }
                    }
                    if !cell.open
                        && let CellValue::ConnectBoards(preview) | CellValue::Dependency(preview) =
                            &accepted.value
                    {
                        cell.preview = preview.clone();
                    }
                    cx.notify();
                });
            } else {
                let cell = cx.new(|cx| {
                    ConnectionPicker::new(
                        self.binding.clone(),
                        self.board,
                        column,
                        accepted,
                        name,
                        w,
                        cx,
                    )
                });
                cell.update(cx, |cell, cx| {
                    cell.configure(
                        self.presentation,
                        self.read.is_editable(),
                        self.read.is_manageable(),
                        self.cell_controls_blocked(),
                        cx,
                    );
                });
                self.columns.subscriptions.push(cx.subscribe_in(
                    &cell,
                    w,
                    |table, picker, event: &ConnectionEvent, w, cx| {
                        match event {
                            ConnectionEvent::Changed => {
                                let picker = picker.read(cx);
                                let preview = picker.preview.clone();
                                let saved = boardcraft_mobile_edit_client::TypedCell {
                                    item_id: picker.item,
                                    column_id: picker.column.id,
                                    revision: preview.item_revision,
                                    value: if picker.column.kind == ColumnKind::Dependency {
                                        CellValue::Dependency(preview)
                                    } else {
                                        CellValue::ConnectBoards(preview)
                                    },
                                };
                                table.accept_cell_save(saved, w, cx);
                            }
                            ConnectionEvent::Configure(column) => {
                                table.columns.connections_open = false;
                                table.open_column_settings(*column, w, cx);
                            }
                            ConnectionEvent::OpenBoard(board) => {
                                table.columns.connections_open = false;
                                cx.emit(OpenBoard(*board));
                            }
                            ConnectionEvent::OpenItem(item) => {
                                table.columns.connections_open = false;
                                cx.emit(OpenLinkedItem {
                                    board: item.board,
                                    item: item.item,
                                    title: item.title.clone(),
                                });
                            }
                            ConnectionEvent::AccessLost(error) => cx.emit(AccessLost(*error)),
                        }
                        cx.notify();
                    },
                ));
                self.columns
                    .subscriptions
                    .push(cx.observe_in(&cell, w, |table, _, _, cx| {
                        table.columns.connections_open = table
                            .columns
                            .connections
                            .values()
                            .any(|cell| cell.read(cx).is_open());
                        cx.notify();
                    }));
                self.columns.connections.insert(id, cell);
            }
        }
    }
    pub(super) fn dismiss_connections(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        for cell in self.columns.connections.values() {
            if cell.update(cx, |cell, cx| cell.cancel(w, cx)) {
                return true;
            }
        }
        false
    }
}
