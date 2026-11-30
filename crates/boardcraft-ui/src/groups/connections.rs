//! Native connections: one retained immediate-save picker for every client.
use super::*;
use boardcraft_mobile_edit_client::{
    BoardColumn, CellValue, ColumnKind, ColumnTable, ConnectionBoardChoice, ConnectionCell,
    ConnectionConfig, ConnectionItemChoice, ConnectionLink, SaveBoardConnections, TypedCell,
};
use gpui_kit::{
    AnyElement, ScrollHandle,
    base::{StyledExt, actions::Cancel},
    component::{FocusableExt, Selectable, button::ButtonVariants, popover::Popover},
    rems,
};
mod preview;
use preview::LinkedItemPreview;

pub(super) enum ConnectionEvent {
    Changed,
    Configure(Uuid),
    OpenBoard(Uuid),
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
    target: Option<Uuid>,
    search: Entity<InputState>,
    connected_only: bool,
    editable: bool,
    configurable: bool,
    blocked: bool,
    available: bool,
    presentation: UiPresentation,
    open: bool,
    hovered: bool,
    loading: bool,
    searching: bool,
    busy: bool,
    failed: bool,
    error: Option<String>,
    search_error: bool,
    more: bool,
    generation: u64,
    focus: FocusHandle,
    scroll: ScrollHandle,
    reader: Option<Task<()>>,
    finder: Option<Task<()>>,
    request: Option<Task<()>>,
    linked_preview: Option<Entity<LinkedItemPreview>>,
    _search: Subscription,
    _focus: Vec<Subscription>,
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
        let CellValue::ConnectBoards(preview) = &accepted.value else {
            unreachable!("connection cells only")
        };
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search or add item"));
        let events = cx.subscribe_in(&search, w, |picker, _, event, w, cx| {
            if matches!(event, InputEvent::Change) {
                picker.find(false, w, cx);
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
            target: column
                .connection_config
                .as_ref()
                .and_then(|c| c.board_ids.first().copied()),
            search,
            connected_only: false,
            editable: false,
            configurable: false,
            blocked: false,
            available: true,
            presentation: UiPresentation::default(),
            open: false,
            hovered: false,
            loading: false,
            searching: false,
            busy: false,
            failed: false,
            error: None,
            search_error: false,
            more: false,
            generation: 0,
            focus,
            scroll: ScrollHandle::new(),
            reader: None,
            finder: None,
            request: None,
            linked_preview: None,
            _search: events,
            _focus: vec![focused, blurred],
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
        self.selected.clear();
        self.latest = None;
        self.error = None;
        self.search.update(cx, |input, cx| {
            input.set_value("", w, cx);
            input.focus(w, cx);
        });
        self.load(w, cx);
        self.find(false, w, cx);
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
            self.finder = None;
            self.generation += 1;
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
        let (binding, board, column, item) =
            (self.binding.clone(), self.board, self.column.id, self.item);
        self.reader = Some(cx.spawn_in(w, async move |picker, cx| {
            let result = binding.connection_cell(board, column, item).await;
            let _ = picker.update(cx, |picker, cx| {
                picker.loading = false;
                match result {
                    Ok(cell) => {
                        picker.selected = cell.links.clone();
                        picker.preview = cell.clone();
                        picker.loaded = Some(cell);
                    }
                    Err(error) => picker.fail(error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn find(&mut self, append: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.finder = None;
        self.search_error = false;
        if !append {
            self.choices.clear();
            self.more = false;
        }
        let Some(target) = self.target else {
            self.searching = false;
            cx.notify();
            return;
        };
        if self.connected_only || !self.editable {
            self.searching = false;
            cx.notify();
            return;
        }
        let search = self.search.read(cx).value().to_string();
        if search.encode_utf16().count() > 240 {
            self.search_error = true;
            self.searching = false;
            cx.notify();
            return;
        }
        self.searching = true;
        let offset = if append { self.choices.len() as u32 } else { 0 };
        let (binding, board, column) = (self.binding.clone(), self.board, self.column.id);
        self.finder = Some(cx.spawn_in(w, async move |picker, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let result = binding
                .connection_items(board, column, target, search, offset)
                .await;
            let _ = picker.update(cx, |picker, cx| {
                if generation != picker.generation {
                    return;
                }
                picker.searching = false;
                match result {
                    Ok(page) => {
                        picker.choices.extend(page.items);
                        picker.more = page.has_more;
                    }
                    Err(_) => picker.search_error = true,
                }
                cx.notify();
            });
        }));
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
    fn content(&self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let touch = self.presentation.is_touch();
        let disabled = self.selection_disabled();
        let width = (w.viewport_size().width - w.rem_size() * 1.5).min(w.rem_size() * 25.);
        let mut body = div()
            .id("connection-picker")
            .role(Role::Dialog)
            .aria_label(if self.editable {
                "Choose items"
            } else {
                "Linked items"
            })
            .test_support()
            .flex()
            .flex_col()
            .gap_0()
            .w(width)
            .min_w_0()
            .max_h((w.viewport_size().height - w.rem_size() * 3.).min(w.rem_size() * 31.25))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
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
                    .child(div().flex_1().text_size(rems(1.)).font_medium().child(
                        if self.editable {
                            "Choose items"
                        } else {
                            "Linked items"
                        },
                    ))
                    .when(self.editable, |header| {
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
        if boards.len() > 1 {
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
                                            picker.find(false, w, cx);
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            );
        } else {
            body = body.child(
                div()
                    .font_semibold()
                    .flex_shrink_0()
                    .text_size(rems(1.))
                    .px_2()
                    .mb(rems(0.625))
                    .child(
                        self.column
                            .connected_boards
                            .first()
                            .map_or(self.column.title.clone(), |board| board.name.clone()),
                    ),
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
                                picker.find(false, w, cx);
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
        let query = self.search.read(cx).value().to_lowercase();
        let mut results = div().flex().flex_col().flex_shrink_0().min_h(rems(9.375));
        if self.connected_only || (query.is_empty() && !self.selected.is_empty()) {
            let mut linked = div().flex().flex_col().mb(rems(1.375)).child(
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::NORMAL)
                    .text_color(cx.theme().muted_foreground)
                    .mb(rems(0.875))
                    .child("Connected items"),
            );
            let shown = self
                .selected
                .iter()
                .filter(|link| link.item_name.to_lowercase().contains(&query))
                .collect::<Vec<_>>();
            for link in &shown {
                let id = link.item_id;
                let opener = w
                    .use_keyed_state(
                        key(format!("connection-preview-opener-{id}")),
                        cx,
                        |_, cx| cx.focus_handle().tab_stop(true),
                    )
                    .read(cx)
                    .clone();
                let link = (*link).clone();
                let name = link.item_name.clone();
                linked = linked.child(
                    div()
                        .id(key(format!("connection-linked-{id}")))
                        .test_support()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(rems(0.375))
                        .my(rems(0.125))
                        .pl(rems(0.9375))
                        .pr(rems(0.375))
                        .min_h(rems(if touch { 2.75 } else { 2. }))
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(rems(0.3125))
                                .bg(cx.theme().info),
                        )
                        .child(
                            Button::new(key(format!("connection-preview-open-{id}")))
                                .ghost()
                                .small()
                                .track_focus(&opener)
                                .flex_1()
                                .min_w_0()
                                .justify_start()
                                .px_0()
                                .accessibility_label(format!("Preview {}", name))
                                .disabled(!link.available || self.pending())
                                .when(touch, |button| button.min_h(rems(2.75)))
                                .child(div().truncate().child(name.clone()))
                                .on_click(cx.listener(move |picker, _, w, cx| {
                                    picker.open_preview(link.clone(), opener.clone(), w, cx);
                                })),
                        )
                        .when(self.editable, |row| {
                            row.child(
                                Button::new(key(format!("connection-remove-{id}")))
                                    .ghost()
                                    .small()
                                    .icon(IconName::Close)
                                    .accessibility_label(format!("Remove connection to {}", name))
                                    .disabled(disabled)
                                    .on_click(cx.listener(move |picker, _, w, cx| {
                                        if picker.selection_disabled() {
                                            return;
                                        }
                                        let next = picker
                                            .selected
                                            .iter()
                                            .filter(|link| link.item_id != id)
                                            .cloned()
                                            .collect();
                                        picker.save(next, false, w, cx);
                                    })),
                            )
                        }),
                );
            }
            if shown.is_empty() && !self.loading {
                linked = linked.child("No connected items match your search.");
            }
            results = results.child(linked);
        }
        if !self.connected_only {
            results = results.child(
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::NORMAL)
                    .text_color(cx.theme().muted_foreground)
                    .mb(rems(0.875))
                    .child("All items"),
            );
            if self.search_error {
                results = results.child("Could not search items.").child(
                    Button::new("connection-retry-search")
                        .label("Retry search")
                        .on_click(cx.listener(|picker, _, w, cx| picker.find(false, w, cx))),
                );
            }
            let mut groups = Vec::new();
            for choice in &self.choices {
                if !groups.contains(&choice.group_id) {
                    groups.push(choice.group_id.clone());
                }
            }
            for group in groups {
                let Some(first) = self.choices.iter().find(|choice| choice.group_id == group)
                else {
                    continue;
                };
                // Group colors are board data, not application palette literals.
                let color = first
                    .group_color
                    .strip_prefix('#')
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .map(|color| gpui_kit::rgb(color).into())
                    .unwrap_or(cx.theme().foreground);
                let mut section = div().flex().flex_col().mb_4().child(
                    div()
                        .id(key(format!("connection-group-{group}")))
                        .test_support()
                        .text_size(rems(1.))
                        .font_weight(gpui_kit::FontWeight::NORMAL)
                        .mb_3()
                        .text_color(color)
                        .child(first.group_name.clone()),
                );
                for choice in self
                    .choices
                    .iter()
                    .filter(|choice| choice.group_id == group)
                {
                    let checked = self.selected.iter().any(|link| link.item_id == choice.id);
                    let row_disabled = disabled || (!checked && self.selected.len() >= 100);
                    let choice = choice.clone();
                    let row_height = rems(if touch { 2.75 } else { 2.25 });
                    section = section.child(
                        // One full-width stock Checkbox owns pointer and keyboard activation.
                        // The stripe and label/divider are presentation only, never handlers.
                        div()
                            .id(key(format!("connection-result-{}", choice.id)))
                            .test_support()
                            .relative()
                            .h(row_height)
                            .flex_shrink_0()
                            .mb(rems(0.125))
                            .child(
                                Checkbox::new(key(format!("connection-choice-{}", choice.id)))
                                    .accessibility_label(choice.name.clone())
                                    .checked(checked)
                                    .disabled(row_disabled)
                                    .relative()
                                    .w_full()
                                    .min_w_0()
                                    .h(row_height)
                                    .items_center()
                                    .gap_2()
                                    .pl(rems(0.8125))
                                    .pr_0()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .rounded(rems(0.1875))
                                    .when(checked, |row| row.bg(cx.theme().info.opacity(0.12)))
                                    .when(!row_disabled && !checked, |row| {
                                        row.hover(|style| style.bg(cx.theme().muted))
                                    })
                                    .child(
                                        div()
                                            .h(row_height - rems(0.125))
                                            .flex()
                                            .items_center()
                                            .min_w_0()
                                            .px_3()
                                            .text_size(rems(0.8125))
                                            .font_medium()
                                            .child(div().truncate().child(choice.name.clone())),
                                    )
                                    .on_click(cx.listener(move |picker, _, w, cx| {
                                        picker.toggle(choice.clone(), w, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .right_0()
                                    .bottom_0()
                                    .rounded(rems(0.1875))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_0()
                                            .bottom_0()
                                            .w(rems(0.375))
                                            .bg(color),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left(rems(2.3125))
                                            .top(rems(0.0625))
                                            .bottom(rems(0.0625))
                                            .border_l_1()
                                            .border_color(cx.theme().border),
                                    ),
                            ),
                    );
                }
                results = results.child(section);
            }
            if self.searching {
                results = results.child("Searching items…");
            } else if self.choices.is_empty() && !self.search_error {
                results = results.child(if self.target.is_some() {
                    "No matching items."
                } else {
                    "Choose a board in Boards settings to connect items."
                });
            }
            if self.more {
                results = results.child(
                    Button::new("connection-more")
                        .label("Load more items")
                        .disabled(self.searching || self.pending())
                        .on_click(cx.listener(|picker, _, w, cx| picker.find(true, w, cx))),
                );
            }
        }
        if self.loading {
            results = results.child("Loading linked items…");
        }
        body = body.child(results);
        if self.busy {
            body = body.child(
                div()
                    .id("connection-saving")
                    .role(Role::Status)
                    .child("Saving connection…"),
            );
        }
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
                original_text
                    .unwrap_or(if prompt { "Connect item" } else { "-" })
                    .to_owned()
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
            picker.searching = false;
            picker.loaded = Some(ConnectionCell::new(4, 2, vec![link(801, "Ink")], 1, false));
            picker.selected = vec![link(801, "Ink")];
            picker.choices = vec![choice(801, "Ink"), choice(802, "Sketch")];
            picker.error = None;
            cx.notify();
        });
    }
    pub(super) fn trigger() -> String {
        format!("connection-cell-{}-{}", ids().0, ids().1)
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
                    && matches!(accepted.value, CellValue::ConnectBoards(_))
            }) {
                cell.update(cx, |cell, cx| {
                    cell.available = false;
                    cx.notify();
                });
            }
        }
        for accepted in &read.cells {
            let Some(column) = read.columns.iter().find(|column| {
                column.id == accepted.column_id && column.kind == ColumnKind::ConnectBoards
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
                    cell.available = true;
                    cell.column = column.clone();
                    cell.name = name;
                    if !cell.open
                        && let CellValue::ConnectBoards(preview) = &accepted.value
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
                self.columns.subscriptions.push(cx.subscribe_in(
                    &cell,
                    w,
                    |table, _, event: &ConnectionEvent, w, cx| {
                        match event {
                            ConnectionEvent::Changed => {
                                table.columns.refresh_needed = true;
                            }
                            ConnectionEvent::Configure(column) => {
                                table.columns.connections_open = false;
                                table.open_column_settings(*column, w, cx);
                            }
                            ConnectionEvent::OpenBoard(board) => {
                                table.columns.connections_open = false;
                                cx.emit(OpenBoard(*board));
                            }
                            ConnectionEvent::AccessLost(error) => cx.emit(AccessLost(*error)),
                        }
                        cx.notify();
                    },
                ));
                self.columns
                    .subscriptions
                    .push(cx.observe_in(&cell, w, |table, _, w, cx| {
                        table.columns.connections_open = table
                            .columns
                            .connections
                            .values()
                            .any(|cell| cell.read(cx).is_open());
                        // Do not remount an open picker after each immediate save.
                        if !table.columns.connections_open {
                            table.refresh_text_board(w, cx);
                        }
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
