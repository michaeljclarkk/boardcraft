//! Ordered board columns and the shared Add a column workflow.
use super::text_cell::{TextCell, TextEvent};
use super::*;
use boardcraft_mobile_edit_client::{
    BoardColumn, CellValue, ColumnKind, ColumnTable, CreateColumn,
};
use gpui_kit::{
    AnyElement,
    component::{
        button::ButtonVariants,
        popover::{Popover, PopoverState},
    },
    rems,
};

pub(super) struct Columns {
    pub(super) accepted: Option<ColumnTable>,
    pub(super) text: HashMap<(Uuid, Uuid), Entity<TextCell>>,
    pub(super) editor: Option<Entity<ColumnEditor>>,
    pub(super) picker: Option<String>,
    pub(super) refresh_needed: bool,
    loading: bool,
    error: bool,
    generation: u64,
    search: Entity<InputState>,
    request: Option<Task<()>>,
    drafts: Option<Task<()>>,
    draft_error: bool,
    subscriptions: Vec<Subscription>,
    _search: Subscription,
}
impl Columns {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Table>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search columns"));
        let events = cx.subscribe(&search, |_: &mut Table, _, _: &InputEvent, cx| cx.notify());
        Self {
            accepted: None,
            text: HashMap::new(),
            editor: None,
            picker: None,
            refresh_needed: false,
            loading: false,
            error: false,
            generation: 0,
            search,
            request: None,
            drafts: None,
            draft_error: false,
            subscriptions: Vec::new(),
            _search: events,
        }
    }
}

impl Table {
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
        if self
            .columns
            .accepted
            .as_ref()
            .is_some_and(|old| old.actor_id != read.actor_id)
        {
            self.columns.text.clear();
            self.columns.subscriptions.clear();
        }
        read.cells
            .retain(|cell| matches!(cell.value, CellValue::Text(_)));
        for (id, cell) in &self.columns.text {
            if !read
                .cells
                .iter()
                .any(|accepted| (accepted.column_id, accepted.item_id) == *id)
            {
                cell.update(cx, |cell, cx| cell.unavailable(w, cx));
            }
        }
        for accepted in &read.cells {
            let Some(column) = read
                .columns
                .iter()
                .find(|column| column.id == accepted.column_id && column.kind == ColumnKind::Text)
            else {
                continue;
            };
            let name = self.rows.get(&accepted.item_id).map_or_else(
                || "Unavailable item".into(),
                |row| row.read(cx).accepted_title().to_owned(),
            );
            let id = (accepted.column_id, accepted.item_id);
            if let Some(cell) = self.columns.text.get(&id) {
                cell.update(cx, |cell, cx| cell.sync(accepted, &column.title, &name, cx));
            } else {
                let cell = cx.new(|cx| {
                    TextCell::new(
                        self.binding.clone(),
                        read.actor_id,
                        self.board,
                        accepted.clone(),
                        w,
                        cx,
                    )
                });
                cell.update(cx, |cell, cx| cell.sync(accepted, &column.title, &name, cx));
                self.retain_text_cell(id, cell, w, cx);
            }
        }
        self.columns.error = false;
        self.columns.loading = false;
        self.columns.accepted = Some(read);
        self.configure_text_cells(cx);
        self.discover_cell_drafts(w, cx);
        cx.notify();
    }

    fn retain_text_cell(
        &mut self,
        id: (Uuid, Uuid),
        cell: Entity<TextCell>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.columns.subscriptions.push(cx.subscribe_in(
            &cell,
            w,
            |table, _, event: &TextEvent, w, cx| {
                match event {
                    TextEvent::Changed => {
                        table.columns.refresh_needed = true;
                        table.refresh_text_board(w, cx);
                    }
                    TextEvent::AccessLost(error) => cx.emit(AccessLost(*error)),
                }
                cx.notify();
            },
        ));
        self.columns
            .subscriptions
            .push(cx.observe_in(&cell, w, |table, _, w, cx| {
                table.refresh_text_board(w, cx);
                cx.notify();
            }));
        self.columns.text.insert(id, cell);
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
                Ok(false) => (),
                Err(()) => self.columns.draft_error = true,
            }
        }
        self.configure_text_cells(cx);
        cx.notify();
    }

    pub(super) fn configure_text_cells(&self, cx: &mut Context<Self>) {
        let blocked = self.host_busy
            || self.editor.is_some()
            || self.columns.editor.is_some()
            || self.filter_dialog.is_some()
            || self.views_open
            || self.status.labels_active();
        for cell in self.columns.text.values() {
            cell.update(cx, |cell, cx| {
                cell.configure(self.presentation, self.read.is_editable(), blocked, cx)
            });
        }
    }
    pub(super) fn text_pending(&self, cx: &App) -> bool {
        self.columns
            .text
            .values()
            .any(|cell| cell.read(cx).pending())
    }
    pub(super) fn text_work(&self, cx: &App) -> bool {
        self.columns
            .text
            .values()
            .any(|cell| cell.read(cx).has_work())
    }
    pub(super) fn exact_commands_blocked(&self, cx: &App) -> bool {
        self.busy() || self.text_pending(cx)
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
    pub(super) fn ordered_columns(&self) -> Vec<BoardColumn> {
        self.columns
            .accepted
            .as_ref()
            .map_or_else(Vec::new, |read| read.columns.clone())
    }
    pub(super) fn column_cells(
        &self,
        mut row: crate::BoardRow,
        item: Uuid,
        name: &str,
        cx: &mut Context<Self>,
    ) -> crate::BoardRow {
        let columns = self.ordered_columns();
        if columns.is_empty() {
            return row.cell(self.status_cell(item, name, cx));
        }
        for column in columns {
            let cell = match column.kind {
                ColumnKind::Status => self.status_cell(item, name, cx),
                ColumnKind::Text => self.columns.text.get(&(column.id, item)).map_or_else(
                    || div().child("Loading…").into_any_element(),
                    |cell| cell.clone().into_any_element(),
                ),
            };
            row = row.cell_with_width(cell, column.width);
        }
        row.trailing(div().w_full().h_full())
    }
    pub(super) fn column_headers(
        &self,
        mut row: crate::BoardRow,
        group: &str,
        cx: &mut Context<Self>,
    ) -> crate::BoardRow {
        let columns = self.ordered_columns();
        if columns.is_empty() {
            row = row.cell(self.status_header());
        }
        for column in columns {
            let header = div()
                .id(key(format!("column-header-{group}-{}", column.id)))
                .role(Role::ColumnHeader)
                .test_support()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(column.title);
            row = row.cell_with_width(header, column.width);
        }
        row.trailing(self.add_column_trigger(group, cx))
    }
    pub(super) fn blank_column_cells(&self, mut row: crate::BoardRow) -> crate::BoardRow {
        let columns = self.ordered_columns();
        if columns.is_empty() {
            return row.cell(div().w_40().h_full()).trailing(div());
        }
        for column in columns {
            row = row.cell_with_width(div().w_full().h_full(), column.width);
        }
        row.trailing(div())
    }
    pub(super) fn column_notices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notices = Vec::new();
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
        if self.columns.draft_error {
            notices.push(div().id("cell-draft-recovery-error").role(Role::Status).flex().items_center().gap_2().child("Some saved Text changes could not be read. Their saved contents have been kept.")
                .child(Button::new("retry-cell-draft-recovery").label("Retry saved changes").on_click(cx.listener(|table,_,w,cx|table.discover_cell_drafts(w,cx)))).into_any_element());
        }
        for cell in self.columns.text.values() {
            if let Some(notice) = cell.read(cx).notice(cell) {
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
            .on_open_change(move |shown, w, cx| {
                let _ = open.update(cx, |table, cx| {
                    if *shown {
                        table.columns.picker = Some(group_change.clone());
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
            .content(move |_, _, cx| {
                let popup = cx.weak_entity();
                owner
                    .update(cx, |table, cx| table.column_picker_content(popup, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .into_any_element()
    }
    fn column_picker_content(
        &self,
        popup: WeakEntity<PopoverState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let query = self.columns.search.read(cx).value().trim().to_lowercase();
        div()
            .id("column-type-picker")
            .role(Role::Dialog)
            .aria_label("Add a column")
            .flex()
            .flex_col()
            .gap_3()
            .w(rems(22.5))
            .p_3()
            .child(
                Input::new(&self.columns.search)
                    .id("column-search")
                    .aria_label("Search columns"),
            )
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
            .when(!"text".contains(&query), |picker| {
                picker.child("No matching column types")
            })
            .into_any_element()
    }
    pub(super) fn open_column_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_column_dialog(false, w, cx);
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
            let busy = editor.read(cx).busy;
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
                        .child("Add a column"),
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
            .is_some_and(|editor| editor.read(cx).busy)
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

pub(super) struct ColumnEditor {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    snapshot: ColumnTable,
    id: Uuid,
    column_revision: i64,
    name: Entity<InputState>,
    width: Entity<InputState>,
    search: Entity<InputState>,
    choosing: bool,
    presentation: UiPresentation,
    busy: bool,
    uncertain: bool,
    error: Option<String>,
    latest: Option<ColumnTable>,
    request: Option<Task<()>>,
    _inputs: Vec<Subscription>,
}
impl ColumnEditor {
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
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search columns"));
        let inputs = [&name, &width, &search]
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
        Self {
            owner,
            binding,
            board,
            snapshot,
            id: Uuid::new_v4(),
            column_revision: 0,
            name,
            width,
            search,
            choosing: false,
            presentation,
            busy: false,
            uncertain: false,
            error: None,
            latest: None,
            request: None,
            _inputs: inputs,
        }
    }
    fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.busy {
            let _ = self
                .owner
                .update(cx, |table, cx| table.finish_column_form(w, cx));
        }
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.uncertain || self.name.read(cx).value().trim().is_empty() {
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
        self.busy = true;
        self.error = None;
        let input = CreateColumn {
            id: self.id,
            column_revision: self.column_revision,
            board_revision: self.snapshot.board_revision,
            title,
            kind: ColumnKind::Text,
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
        };
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request=Some(cx.spawn_in(w,async move|editor,cx|{
            let result=session::create_column(&binding,board,&input,&executor).await;
            let _=editor.update_in(cx,|editor,w,cx|{
                editor.busy=false;
                match result{
                    Ok(read)=>editor.accept_review(read,w,cx),
                    Err(error)=>{editor.uncertain=error!=EditError::InvalidDraft;editor.error=Some(match error{EditError::InvalidDraft=>"The column could not be saved. Check its name and width.",EditError::Conflict=>"The board changed. Review the latest board before applying your retained draft.",_=>"The column could not be confirmed. Your draft is retained. Review the latest board before retrying."}.into());if matches!(error,EditError::PermissionDenied|EditError::SessionRejected){let _=editor.owner.update(cx,|_,cx|cx.emit(AccessLost(error)));}}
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
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |editor, cx| {
            let read = session::read_columns(&binding, board, &executor).await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                editor.busy = false;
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
            if column.kind == ColumnKind::Text
                && column.title == self.name.read(cx).value().trim()
                && Some(column.width) == self.width.read(cx).value().parse::<i64>().ok()
            {
                let _ = self.owner.update(cx, |table, cx| {
                    table.accept_columns(read, w, cx);
                    table.finish_column_form(w, cx);
                    table.reconcile = true;
                    table.reload(w, cx);
                });
                return;
            }
            self.error=Some("The column was saved with earlier settings. Your newer draft is retained. Review the accepted settings before applying it.".into());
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
            return div()
                .id("column-form-type-picker")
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
                .when("text".contains(&query), |picker| {
                    picker.child("Essentials").child(
                        Button::new("choose-text-column")
                            .label("Text")
                            .on_click(cx.listener(|editor, _, w, cx| {
                                editor.choosing = false;
                                editor.name.update(cx, |input, cx| {
                                    input.set_value("Text", w, cx);
                                    input.focus(w, cx);
                                });
                                cx.notify();
                            })),
                    )
                })
                .when(!"text".contains(&query), |picker| {
                    picker.child("No matching column types")
                });
        }
        let input = |input: &Entity<InputState>, id, label| {
            Input::new(input)
                .id(id)
                .aria_label(label)
                .disabled(self.busy)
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
                    editor.cancel(w, cx);
                    cx.stop_propagation();
                }),
            )
            .child("Column name")
            .child(input(&self.name, "column-name", "Column name"))
            .child(
                Button::new("column-change-type")
                    .label("Text · Change type")
                    .self_start()
                    .disabled(self.busy)
                    .on_click(cx.listener(|editor, _, w, cx| {
                        editor.choosing = true;
                        editor.search.update(cx, |input, cx| {
                            input.set_value("", w, cx);
                            input.focus(w, cx);
                        });
                        cx.notify();
                    })),
            )
            .child("Width (pixels)")
            .child(input(&self.width, "column-width", "Width (pixels)"));
        if let Some(error) = &self.error {
            body = body
                .child(
                    div()
                        .id("column-save-error")
                        .role(Role::Alert)
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                )
                .child(
                    Button::new("column-review")
                        .label("Review latest board")
                        .disabled(self.busy)
                        .on_click(cx.listener(|editor, _, w, cx| editor.review(w, cx))),
                );
        }
        if let Some(latest) = &self.latest {
            body=body.child(div().id("column-latest").flex().flex_col().gap_2()
                .child(format!("Latest board revision: {}. Review the accepted names below before applying your retained draft.",latest.board_revision))
                .child(latest.columns.iter().map(|column|column.title.as_str()).collect::<Vec<_>>().join(" · "))
                .children(latest.columns.iter().find(|column|column.id==self.id).map(|column|format!("Accepted column: {} · Width {} pixels · Revision {}",column.title,column.width,column.revision)))
                .child(Button::new("column-use-revision").label("Keep my draft and use this revision").disabled(self.busy).on_click(cx.listener(|editor,_,_,cx|{if let Some(read)=editor.latest.take(){editor.column_revision=read.columns.iter().find(|column|column.id==editor.id).map_or(0,|column|column.revision);editor.snapshot=read;editor.uncertain=false;editor.error=None;cx.notify();}}))));
        }
        div()
            .id("column-form-content")
            .flex()
            .flex_col()
            .child(body)
            .child(
                div()
                    .id("column-form-actions")
                    .test_support()
                    .flex()
                    .justify_end()
                    .gap_3()
                    .p(if compact { rems(0.75) } else { rems(1.5) })
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("column-cancel")
                            .label("Cancel")
                            .disabled(self.busy)
                            .on_click(cx.listener(|editor, _, w, cx| editor.cancel(w, cx))),
                    )
                    .child(
                        Button::new("column-create")
                            .label(if self.busy { "Saving…" } else { "Add column" })
                            .primary()
                            .disabled(
                                self.busy
                                    || self.uncertain
                                    || self.name.read(cx).value().trim().is_empty(),
                            )
                            .on_click(cx.listener(|editor, _, w, cx| editor.save(w, cx))),
                    ),
            )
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
            actor_id: Uuid::from_u128(700),
            board_revision: 7,
            can_manage: true,
            columns: vec![
                BoardColumn {
                    id: Uuid::from_u128(500),
                    title: "Status".into(),
                    kind: ColumnKind::Status,
                    position: 0,
                    width: 160,
                    revision: 1,
                },
                BoardColumn {
                    id: Uuid::from_u128(501),
                    title: "Notes".into(),
                    kind: ColumnKind::Text,
                    position: 1,
                    width,
                    revision: 1,
                },
            ],
            cells: [59, 61]
                .into_iter()
                .map(|id| boardcraft_mobile_edit_client::TypedCell {
                    column_id: Uuid::from_u128(501),
                    item_id: Uuid::from_u128(id),
                    revision: 1,
                    value: CellValue::Text(None),
                })
                .collect(),
        }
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
                id: Uuid::from_u128(502),
                title: "Later column".into(),
                kind: ColumnKind::Text,
                position: 9,
                width: 160,
                revision: 1,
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
    fn narrow_desktop_pan_keeps_names_beside_navigation_and_text_reachable(
        cx: &mut TestAppContext,
    ) {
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
            assert_eq!(name.left(), viewport.left() + gpui_kit::px(68.));
            assert!((name.size.width - gpui_kit::px(360.)).abs() <= gpui_kit::px(1.));
            assert!(name.right() < viewport.right());
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-650.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            let frozen = w.find(format!("name-cell-{item}")).bounds();
            let title = w.find(format!("item-{item}")).bounds();
            let text = w.find(format!("text-cell-{column}-{item}")).bounds();
            assert_eq!(frozen.left(), name.left());
            assert_eq!(w.find("check-group-g-b").bounds().left(), selection.left());
            assert!((frozen.size.width - gpui_kit::px(160.)).abs() <= gpui_kit::px(1.));
            assert!(title.left() >= frozen.left());
            assert!(title.right() <= frozen.right());
            assert_eq!(text.size.width, gpui_kit::px(160.));
            assert!(text.left() >= frozen.right());
            assert!(text.right() <= viewport.right());
            assert!(w.find("add-column-g-b").bounds().right() <= viewport.right());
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
