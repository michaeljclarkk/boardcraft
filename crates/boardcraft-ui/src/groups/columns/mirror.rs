use super::*;
use boardcraft_mobile_edit_client::{
    CellEdit, ConnectionPreview, DateValue, MirrorValue, MirroredValue,
};
use futures::StreamExt as _;
use gpui_kit::{
    base::StyledExt as _,
    component::{
        calendar::Date,
        date_picker::{DatePicker, DatePickerState},
        searchable_list::SearchableListItem,
        select::SelectEvent,
    },
};

pub(super) mod settings;

#[derive(Clone)]
struct Choice<T> {
    value: T,
    title: SharedString,
}

impl<T> Choice<T> {
    fn new(value: T, title: impl Into<SharedString>) -> Self {
        Self {
            value,
            title: title.into(),
        }
    }
}

impl<T: Clone + PartialEq + 'static> SearchableListItem for Choice<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.title.clone()
    }
    fn value(&self) -> &T {
        &self.value
    }
}

fn value(cell: &TypedCell) -> Option<&MirrorValue> {
    if let CellValue::Mirror(value) = &cell.value {
        Some(value)
    } else {
        None
    }
}

fn caption(value: &MirroredValue, kind: Option<ColumnKind>, format: UserDateFormat) -> String {
    let Some(text) = value.text.as_deref() else {
        return String::new();
    };
    if kind == Some(ColumnKind::Date) {
        crate::groups::date_caption(text, true, format)
    } else {
        text.to_owned()
    }
}

fn summary(value: Option<&MirrorValue>, format: UserDateFormat) -> AnyElement {
    let Some(value) = value else {
        return div().into_any_element();
    };
    if let Some(issue) = &value.issue {
        let issue = issue.clone();
        return div()
            .id("mirror-issue")
            .test_support()
            .aria_label(issue.clone())
            .w_full()
            .text_center()
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(issue.clone()).build(w, cx)
            })
            .child("Review linked items")
            .into_any_element();
    }
    if value.kind == Some(ColumnKind::Status) {
        let done = gpui_kit::rgb(0x00c875).into();
        let neutral = gpui_kit::rgb(0xc4c4c4).into();
        let mut segments: Vec<(&str, Hsla, usize)> = Vec::new();
        for item in &value.values {
            let (label, color) = if value.done_only {
                if item.done {
                    ("Done", done)
                } else {
                    ("Remaining", neutral)
                }
            } else {
                (
                    item.text
                        .as_deref()
                        .filter(|value| !value.is_empty())
                        .unwrap_or("Empty"),
                    item.color
                        .as_deref()
                        .and_then(|color| Hsla::parse_hex(color).ok())
                        .unwrap_or(neutral),
                )
            };
            if let Some(segment) = segments
                .iter_mut()
                .find(|segment| segment.0 == label && segment.1 == color)
            {
                segment.2 += 1;
            } else {
                segments.push((label, color, 1));
            }
        }
        return div()
            .w_full()
            .h(rems(1.5))
            .flex()
            .rounded(rems(0.1875))
            .overflow_hidden()
            .children(segments.into_iter().map(|(label, color, count)| {
                let percent = (count * 100 + value.values.len() / 2) / value.values.len();
                let tooltip = format!("{label} · {percent}%");
                div()
                    .id(key(format!("mirror-status-{label}-{}", color.to_hex())))
                    .test_support()
                    .aria_label(tooltip.clone())
                    .flex_1()
                    .flex_grow(count as f32)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(color)
                    .text_xs()
                    .text_color(gpui_kit::white())
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                    })
                    .child(if value.values.len() == 1 {
                        label.to_owned()
                    } else {
                        String::new()
                    })
            }))
            .into_any_element();
    }
    let text = if value.kind == Some(ColumnKind::Number) {
        value.number_result.clone().unwrap_or_default()
    } else {
        value
            .values
            .iter()
            .map(|entry| caption(entry, value.kind, format))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    };
    div()
        .id("mirror-value-summary")
        .test_support()
        .aria_label(text.clone())
        .w_full()
        .text_center()
        .truncate()
        .child(text)
        .into_any_element()
}

pub(super) fn cell(
    table: &Table,
    column: &BoardColumn,
    item: Uuid,
    name: &str,
    cx: &mut Context<Table>,
) -> AnyElement {
    let column_id = column.id;
    let open = table
        .columns
        .mirror
        .as_ref()
        .filter(|entity| entity.read(cx).slot == (column_id, item));
    let pending = open.is_some_and(|entity| entity.read(cx).saving);
    let focus = open.map(|entity| entity.read(cx).focus.clone());
    let content = open.cloned();
    let format = table.binding.user_presentation().date_format;
    let summary = summary(
        table.accepted_value(column_id, item).and_then(value),
        format,
    );
    let label = format!("{} for {name}", column.title);
    let owner = cx.weak_entity();
    Popover::new(key(format!("mirror-popover-{column_id}-{item}")))
        .open(open.is_some())
        .overlay_closable(!pending)
        .p_0()
        .when_some(focus, |popover, focus| popover.track_focus(&focus))
        .trigger_style(StyleRefinement::default().w_full().h_full())
        .trigger(
            Button::new(key(format!("mirror-cell-{column_id}-{item}")))
                .ghost()
                .rounded_none()
                .w_full()
                .h_full()
                .min_w_0()
                .px_2()
                .accessibility_label(label)
                .child(summary),
        )
        .on_open_change(move |open, w, cx| {
            let _ = owner.update(cx, |table, cx| {
                if *open {
                    table.open_mirror(column_id, item, w, cx);
                } else if table
                    .columns
                    .mirror
                    .as_ref()
                    .is_some_and(|cell| cell.read(cx).slot == (column_id, item))
                {
                    table.dismiss_mirror(w, cx);
                }
            });
        })
        .content(move |_, _, _| {
            content
                .clone()
                .map(|cell| cell.into_any_element())
                .unwrap_or_else(|| div().into_any_element())
        })
        .into_any_element()
}

#[derive(Clone, Copy)]
struct SourceWindow {
    board: Uuid,
    actor: Uuid,
    board_revision: i64,
    view_revision: i64,
    ordinal: usize,
    item: Uuid,
}

impl Table {
    pub(in crate::groups) fn mirror_slot(&self, cx: &App) -> Option<(Uuid, Uuid)> {
        self.columns
            .mirror
            .as_ref()
            .map(|panel| panel.read(cx).slot)
    }

    pub(in crate::groups) fn mirror_write_active(&self, cx: &App) -> bool {
        self.columns
            .mirror
            .as_ref()
            .is_some_and(|panel| panel.read(cx).saving)
    }

    fn open_mirror(&mut self, column: Uuid, item: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending
            || self
                .columns
                .mirror
                .as_ref()
                .is_some_and(|cell| cell.read(cx).saving)
        {
            return;
        }
        let Some(definition) = self
            .column_definitions()
            .iter()
            .find(|field| field.id == column)
        else {
            return;
        };
        let title = definition.title.clone();
        let editable = self.read.is_editable() && !self.busy();
        let initial = self.accepted_value(column, item).and_then(value).cloned();
        let owner = cx.weak_entity();
        let panel = cx.new(|cx| Cell {
            owner,
            binding: self.binding.clone(),
            title,
            slot: (column, item),
            touch: self.presentation.is_touch(),
            editable,
            focus: cx.focus_handle(),
            value: initial,
            edit: None,
            saved_but_unread: false,
            saving: false,
            error: None,
            request: None,
        });
        self.columns.mirror = Some(panel);
        w.refresh();
        cx.notify();
    }

    fn accept_mirror_target(&mut self, saved: TypedCell, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .accepted_value(saved.column_id, saved.item_id)
            .is_some_and(|cell| cell.revision > saved.revision)
        {
            return;
        }
        if let Some(editor) = self.columns.text.get(&(saved.column_id, saved.item_id))
            && let Some(column) = self
                .column_definitions()
                .iter()
                .find(|column| column.id == saved.column_id)
            && let Some(name) = self.item_title(saved.item_id, cx)
        {
            editor.update(cx, |editor, cx| {
                editor.sync(&saved, &column.title, &name, &column.labels, cx)
            });
        }
        self.status.accept_external_cell(&saved);
        self.accept_cell_write(saved, w, cx);
    }

    pub(in crate::groups) fn dismiss_mirror(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.columns.mirror else {
            return false;
        };
        if !panel.read(cx).saving {
            self.columns.mirror = None;
            w.refresh();
            cx.notify();
        }
        true
    }

    fn mirror_window(&self, item: Uuid) -> Option<SourceWindow> {
        let columns = self.columns.accepted.as_ref()?;
        Some(SourceWindow {
            board: self.board,
            actor: columns.actor_id,
            board_revision: self.read.revision(),
            view_revision: self.read.view_revision(),
            ordinal: self.loaded_item_ordinal(item)?,
            item,
        })
    }

    fn accept_mirror_window(
        &mut self,
        scope: SourceWindow,
        window: TableWindow,
        cx: &mut Context<Self>,
    ) -> bool {
        let [row] = window.items.as_slice() else {
            return false;
        };
        let Some(current) = self.mirror_window(scope.item) else {
            return false;
        };
        if current.board != scope.board
            || current.actor != scope.actor
            || current.ordinal != scope.ordinal
            || current.board_revision != scope.board_revision
            || current.view_revision != scope.view_revision
            || window.offset != scope.ordinal
            || window.board_revision != scope.board_revision
            || window.view_revision != scope.view_revision
            || window.search_revision != self.read.search_revision()
            || window.columns.actor_id != scope.actor
            || window.columns.board_revision != scope.board_revision
            || row.id != scope.item
        {
            return false;
        }
        if self
            .read
            .groups()
            .iter()
            .flat_map(|group| group.items())
            .any(|item| item.id == row.id && item.revision > row.revision)
        {
            return false;
        }
        let Some(columns) = &mut self.columns.accepted else {
            return false;
        };
        let mut received = false;
        for cell in window.columns.cells.into_iter().filter(|cell| {
            cell.item_id == row.id && cell.revision == row.revision && value(cell).is_some()
        }) {
            if !columns
                .columns
                .iter()
                .any(|column| column.id == cell.column_id && column.kind == ColumnKind::Mirror)
            {
                continue;
            }
            let id = (cell.column_id, row.id);
            if let Some(&index) = self.columns.cell_index.get(&id) {
                if columns.cells[index].revision > cell.revision {
                    continue;
                }
                columns.cells[index] = cell;
            } else {
                self.columns.cell_index.insert(id, columns.cells.len());
                columns.cells.push(cell);
            }
            received = true;
        }
        cx.notify();
        received
    }

    pub(super) fn sync_open_mirror(
        &self,
        source: Option<Uuid>,
        received: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.columns.mirror else {
            return;
        };
        let (column, item) = panel.read(cx).slot;
        if source.is_some_and(|source| source != item) {
            return;
        }
        let fresh = received
            .then(|| self.accepted_value(column, item).and_then(value).cloned())
            .flatten();
        panel.update(cx, |panel, cx| {
            if let Some(value) = fresh {
                panel.value = Some(value);
            }
            if source.is_some() && panel.saved_but_unread {
                panel.saving = false;
                panel.saved_but_unread = !received;
                panel.error = if received {
                    None
                } else {
                    Some("The linked field was saved. Could not reload linked values.".into())
                };
            }
            cx.notify();
        });
    }

    pub(super) fn refresh_mirror_dependents(
        &mut self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        include: Option<Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut sources = self.mirror_dependents(board, item, &[column]);
        sources.extend(include);
        self.refresh_mirror_sources(sources, w, cx)
    }

    /// Refresh mirrors that read one of `columns` on `item`. A peer's cell
    /// change names no column on the wire, so the caller passes every column
    /// it re-read for that item and this picks the mirror rows that read them.
    pub(crate) fn refresh_mirror_dependents_for_columns(
        &mut self,
        board: Uuid,
        item: Uuid,
        columns: &[Uuid],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let sources = self.mirror_dependents(board, item, columns);
        self.refresh_mirror_sources(sources, w, cx)
    }

    fn mirror_dependents(
        &self,
        board: Uuid,
        item: Uuid,
        columns: &[Uuid],
    ) -> std::collections::BTreeSet<Uuid> {
        self.columns
            .accepted
            .iter()
            .flat_map(|columns| &columns.cells)
            .filter(|cell| {
                value(cell).is_some_and(|value| {
                    value.values.iter().any(|target| {
                        target.board_id == board
                            && target.item_id == item
                            && columns.contains(&target.column_id)
                    })
                })
            })
            .map(|cell| cell.item_id)
            .collect()
    }

    fn refresh_mirror_sources(
        &mut self,
        sources: impl IntoIterator<Item = Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let requests: Vec<_> = sources
            .into_iter()
            .filter_map(|item| {
                let scope = self.mirror_window(item)?;
                self.columns.mirror_read_sequence =
                    self.columns.mirror_read_sequence.wrapping_add(1);
                let sequence = self.columns.mirror_read_sequence;
                self.columns.mirror_reads.insert(item, sequence);
                Some((scope, sequence))
            })
            .collect();
        if requests.is_empty() {
            return false;
        }
        let binding = self.binding.clone();
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        self.saves.retain(|task| !task.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            let requests = futures::stream::iter(requests)
                .map(|(scope, sequence)| {
                    let binding = binding.clone();
                    let search = &search;
                    let filters = &filters;
                    async move {
                        let result = session::table_window_with_filters(
                            &binding,
                            scope.board,
                            scope.ordinal,
                            1,
                            search,
                            filters,
                        )
                        .await;
                        (scope, sequence, result)
                    }
                })
                .buffer_unordered(4);
            futures::pin_mut!(requests);
            while let Some((scope, sequence, result)) = requests.next().await {
                let _ = table.update(cx, |table, cx| {
                    if table.columns.mirror_reads.get(&scope.item) != Some(&sequence) {
                        return;
                    }
                    table.columns.mirror_reads.remove(&scope.item);
                    let received = table.window_search() == search
                        && table.view_filters == filters
                        && result.is_ok_and(|window| table.accept_mirror_window(scope, window, cx));
                    table.sync_open_mirror(Some(scope.item), received, cx);
                });
            }
        }));
        true
    }
}

enum Control {
    Text(Entity<InputState>),
    Number(Entity<InputState>),
    Date(Entity<DatePickerState>, Option<String>),
    Status(Entity<SelectState<Vec<Choice<Option<String>>>>>),
}

impl Control {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Text(input) | Self::Number(input) => input.read(cx).focus_handle(cx),
            Self::Date(input, _) => input.read(cx).focus_handle(cx),
            Self::Status(input) => input.read(cx).focus_handle(cx),
        }
    }

    fn value(&self, cx: &App) -> Result<CellValue, &'static str> {
        match self {
            Self::Text(input) => {
                let text = input.read(cx).value().to_string();
                Ok(CellValue::Text((!text.is_empty()).then_some(text)))
            }
            Self::Number(input) => {
                let text = input.read(cx).value();
                let text = text.trim();
                if !text.is_empty() && !super::super::text_cell::plain_number(text) {
                    return Err(super::super::text_cell::NUMBER_ERROR);
                }
                Ok(CellValue::Number(
                    (!text.is_empty()).then(|| text.to_owned()),
                ))
            }
            Self::Date(input, time) => Ok(CellValue::Date(match input.read(cx).date() {
                Date::Single(Some(date)) => Some(DateValue::new(date.to_string(), time.clone())),
                _ => None,
            })),
            Self::Status(input) => Ok(CellValue::Status(
                input.read(cx).selected_value().cloned().flatten(),
            )),
        }
    }

    fn render(&self, title: &str, disabled: bool, touch: bool) -> AnyElement {
        match self {
            Self::Text(input) | Self::Number(input) => Input::new(input)
                .id("mirror-edit-value")
                .aria_label(title.to_owned())
                .disabled(disabled)
                .w_full()
                .when(touch, |input| input.large())
                .into_any_element(),
            Self::Date(input, _) => div()
                .id("mirror-edit-value")
                .test_support()
                .aria_label(title.to_owned())
                .child(
                    DatePicker::new(input)
                        .placeholder("Choose a date")
                        .cleanable(true)
                        .disabled(disabled)
                        .w_full()
                        .when(touch, |input| input.large()),
                )
                .into_any_element(),
            Self::Status(input) => Select::new(input)
                .id("mirror-edit-value")
                .accessibility_label(title.to_owned())
                .disabled(disabled)
                .w_full()
                .when(touch, |input| input.large())
                .into_any_element(),
        }
    }
}

struct LinkedEdit {
    target: MirroredValue,
    title: Option<String>,
    revision: Option<i64>,
    control: Option<Control>,
    can_edit: bool,
}

pub(in crate::groups) struct Cell {
    owner: WeakEntity<Table>,
    binding: session::Session,
    pub(super) slot: (Uuid, Uuid),
    title: String,
    touch: bool,
    editable: bool,
    focus: FocusHandle,
    value: Option<MirrorValue>,
    edit: Option<LinkedEdit>,
    saved_but_unread: bool,
    pub(super) saving: bool,
    error: Option<String>,
    request: Option<Task<()>>,
}

impl Cell {
    fn edit(&mut self, target: MirroredValue, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || self.saving {
            return;
        }
        self.edit = Some(LinkedEdit {
            target,
            title: None,
            revision: None,
            control: None,
            can_edit: false,
        });
        self.load(w, cx);
    }

    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.edit else {
            return;
        };
        let (board, item) = (edit.target.board_id, edit.target.item_id);
        let binding = self.binding.clone();
        self.error = None;
        self.request = Some(cx.spawn_in(w, async move |panel, cx| {
            let result = binding.connection_preview(board, item).await;
            let _ = panel.update_in(cx, |panel, w, cx| {
                match result {
                    Ok(data) => panel.accept_linked_field(data, w, cx),
                    Err(error) => panel.error = Some(crate::home::reason(&error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn accept_linked_field(
        &mut self,
        data: ConnectionPreview,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = &mut self.edit else {
            return;
        };
        let field = data
            .columns
            .columns
            .iter()
            .find(|column| column.id == edit.target.column_id);
        let value = data.columns.cells.iter().find(|cell| {
            cell.column_id == edit.target.column_id && cell.item_id == edit.target.item_id
        });
        let (Some(field), Some(value)) = (field, value) else {
            self.error = Some("The linked field is unavailable.".into());
            return;
        };
        if Some(field.kind) != self.value.as_ref().and_then(|value| value.kind)
            || field.kind != value.value.kind()
        {
            self.error = Some("The linked field is unavailable.".into());
            return;
        }
        edit.title = Some(field.title.clone());
        edit.revision = Some(value.revision);
        edit.can_edit = data.can_edit;
        if !data.can_edit {
            self.error = Some("You do not have permission to edit this linked item.".into());
        }
        if let Some(Control::Date(_, time)) = &mut edit.control
            && let CellValue::Date(date) = &value.value
        {
            time.clone_from(&date.as_ref().and_then(|date| date.time.clone()));
        }
        if edit.control.is_some() {
            return;
        }
        edit.control = match &value.value {
            CellValue::Text(value) | CellValue::Number(value) => {
                let input = cx.new(|cx| {
                    InputState::new(w, cx).default_value(value.as_deref().unwrap_or_default())
                });
                if field.kind == ColumnKind::Number {
                    Some(Control::Number(input))
                } else {
                    Some(Control::Text(input))
                }
            }
            CellValue::Date(value) => {
                let input = cx.new(|cx| {
                    let mut input = DatePickerState::new(w, cx).date_format("%Y-%m-%d");
                    input.set_date(
                        Date::Single(value.as_ref().and_then(|value| value.date.parse().ok())),
                        w,
                        cx,
                    );
                    input
                });
                Some(Control::Date(
                    input,
                    value.as_ref().and_then(|value| value.time.clone()),
                ))
            }
            CellValue::Status(value) => {
                let mut choices = vec![Choice::new(None, "Empty")];
                if let Some(palette) = data
                    .status_labels
                    .iter()
                    .find(|palette| palette.column_id == field.id)
                {
                    choices.extend(
                        palette
                            .choices
                            .iter()
                            .filter(|choice| choice.key != "empty")
                            .map(|choice| {
                                Choice::new(Some(choice.key.clone()), choice.label.clone())
                            }),
                    );
                }
                let index = choices
                    .iter()
                    .position(|choice| &choice.value == value)
                    .map(IndexPath::new);
                Some(Control::Status(
                    cx.new(|cx| SelectState::new(choices, index, w, cx)),
                ))
            }
            _ => None,
        };
        if !self.touch
            && edit.can_edit
            && let Some(control) = &edit.control
        {
            let focus = control.focus_handle(cx);
            let panel = cx.weak_entity();
            w.defer(cx, move |w, cx| {
                if panel.upgrade().is_some_and(|panel| {
                    let panel = panel.read(cx);
                    panel
                        .edit
                        .as_ref()
                        .filter(|edit| edit.can_edit)
                        .and_then(|edit| edit.control.as_ref())
                        .is_some_and(|control| control.focus_handle(cx) == focus)
                }) {
                    focus.focus(w, cx);
                }
            });
        }
    }

    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self
            .edit
            .as_ref()
            .filter(|edit| edit.can_edit && !self.saving)
        else {
            return;
        };
        let Some((control, revision)) = edit.control.as_ref().zip(edit.revision) else {
            return;
        };
        let value = match control.value(cx) {
            Ok(value) => value,
            Err(message) => {
                self.error = Some(message.into());
                cx.notify();
                return;
            }
        };
        let edit_request = CellEdit { revision, value };
        let (board, item, column) = (
            edit.target.board_id,
            edit.target.item_id,
            edit.target.column_id,
        );
        let binding = self.binding.clone();
        let executor = cx.background_executor().clone();
        self.saving = true;
        self.error = None;
        self.request = Some(cx.spawn_in(w, async move |panel, cx| {
            let result =
                session::save_cell(&binding, board, column, item, &edit_request, &executor).await;
            let _ = panel.update_in(cx, |panel, w, cx| {
                match result {
                    Ok(saved) => {
                        panel.edit = None;
                        panel.saved_but_unread = true;
                        let source = panel.slot.1;
                        panel.saving = panel
                            .owner
                            .update(cx, |table, cx| {
                                if table.board == board {
                                    table.accept_mirror_target(saved, w, cx);
                                }
                                table.refresh_mirror_dependents(
                                    board,
                                    item,
                                    column,
                                    Some(source),
                                    w,
                                    cx,
                                )
                            })
                            .unwrap_or(false);
                        if !panel.saving {
                            panel.error = Some(
                                "The linked field was saved. Could not reload linked values."
                                    .into(),
                            );
                        }
                    }
                    Err(error) => {
                        panel.saving = false;
                        if matches!(error, EditError::Conflict | EditError::Transport) {
                            if let Some(edit) = &mut panel.edit {
                                edit.revision = None;
                            }
                        }
                        panel.error = Some(crate::home::reason(&error).into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let source_item = self.slot.1;
        self.saving = self
            .owner
            .update(cx, |table, cx| {
                table.refresh_mirror_sources([source_item], w, cx)
            })
            .unwrap_or(false);
        self.error = (!self.saving).then(|| "Could not reload linked values.".into());
        cx.notify();
    }

    fn open_target(&self, target: &MirroredValue, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |table, cx| {
            table.columns.mirror = None;
            w.refresh();
            cx.emit(super::super::OpenLinkedItem {
                board: target.board_id,
                item: target.item_id,
                title: target.item_name.clone(),
            });
            cx.notify();
        });
    }
}

impl Render for Cell {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("mirror-popover-content")
            .test_support()
            .track_focus(&self.focus)
            .w((w.viewport_size().width - gpui_kit::px(20.)).min(w.rem_size() * 16.25))
            .max_h(w.viewport_size().height * 0.70)
            .overflow_y_scrollbar()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .text_sm();
        if let Some(edit) = &self.edit {
            body = body
                .child(div().font_semibold().child(edit.target.item_name.clone()))
                .when(edit.control.is_none() && self.error.is_none(), |body| {
                    body.child(
                        div()
                            .id("mirror-field-loading")
                            .role(Role::Status)
                            .child("Loading field…"),
                    )
                })
                .when_some(
                    edit.title.as_ref().zip(edit.control.as_ref()),
                    |body, (title, control)| {
                        body.child(title.clone()).child(control.render(
                            title,
                            self.saving || !edit.can_edit,
                            self.touch,
                        ))
                    },
                )
                .when_some(self.error.as_ref(), |body, error| {
                    body.child(
                        div()
                            .id("mirror-edit-error")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(error.clone())
                            .text_color(cx.theme().danger)
                            .child(error.clone()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("mirror-edit-save")
                                .primary()
                                .label("Save to linked item")
                                .disabled(
                                    self.saving
                                        || !edit.can_edit
                                        || edit.control.is_none()
                                        || edit.revision.is_none(),
                                )
                                .on_click(cx.listener(|panel, _, w, cx| panel.save(w, cx))),
                        )
                        .child(
                            Button::new("mirror-edit-back")
                                .label("Back")
                                .disabled(self.saving)
                                .on_click(cx.listener(|panel, _, _, cx| {
                                    panel.request = None;
                                    panel.edit = None;
                                    panel.error = None;
                                    cx.notify();
                                })),
                        )
                        .when(self.error.is_some() && edit.revision.is_none(), |actions| {
                            actions.child(
                                Button::new("mirror-edit-retry")
                                    .label("Reload linked field")
                                    .disabled(self.saving)
                                    .on_click(cx.listener(|panel, _, w, cx| panel.load(w, cx))),
                            )
                        }),
                );
            return body;
        }
        let format = self.binding.user_presentation().date_format;
        let issue = self.value.as_ref().and_then(|value| value.issue.as_ref());
        let values = self
            .value
            .as_ref()
            .map_or(&[][..], |value| value.values.as_slice());
        let kind = self.value.as_ref().and_then(|value| value.kind);
        body.child(div().font_semibold().child(self.title.clone()))
            .when_some(issue, |body, issue| body.child(issue.clone()))
            .when(values.is_empty() && issue.is_none(), |body| {
                body.child("No visible linked values.")
            })
            .when(self.saving, |body| {
                body.child(
                    div()
                        .id("mirror-refreshing")
                        .role(Role::Status)
                        .child("Refreshing linked values…"),
                )
            })
            .when_some(self.error.as_ref(), |body, error| {
                body.child(
                    div()
                        .id("mirror-refresh-error")
                        .role(Role::Alert)
                        .child(error.clone()),
                )
                .child(
                    Button::new("mirror-refresh-retry")
                        .label("Reload linked values")
                        .disabled(self.saving)
                        .on_click(cx.listener(|panel, _, w, cx| panel.refresh(w, cx))),
                )
            })
            .children(values.iter().map(|target| {
                let item = target.item_id;
                let column = target.column_id;
                let text = caption(target, kind, format);
                let link = target.clone();
                let edit = target.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new(key(format!("mirror-open-{item}-{column}")))
                            .link()
                            .min_w_0()
                            .flex_1()
                            .justify_start()
                            .accessibility_label(target.item_name.clone())
                            .child(
                                div()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .child(target.item_name.clone()),
                            )
                            .disabled(self.saving)
                            .on_click(
                                cx.listener(move |panel, _, w, cx| panel.open_target(&link, w, cx)),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .max_w(rems(6.))
                            .truncate()
                            .child(if text.is_empty() {
                                "Empty".into()
                            } else {
                                text
                            }),
                    )
                    .when(self.editable, |row| {
                        row.child(
                            Button::new(key(format!("mirror-edit-{item}-{column}")))
                                .label("Edit")
                                .disabled(self.saving || self.saved_but_unread)
                                .on_click(cx.listener(move |panel, _, w, cx| {
                                    panel.edit(edit.clone(), w, cx)
                                })),
                        )
                    })
            }))
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use boardcraft_mobile_edit_client::{MirrorBoardChoice, MirrorColumnChoice, SavedItem};
    use gpui_kit::{TestAppContext, test::TestWindowExt};

    #[gpui_kit::test]
    fn mirror_settings_choose_fields_and_edit_the_linked_number_without_losing_drafts(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(1240.), gpui_kit::px(940.)),
        );
        let board = Uuid::from_u128(201);
        let source = Uuid::from_u128(59);
        let target = Uuid::from_u128(61);
        let number = Uuid::from_u128(501);
        let connection = Uuid::from_u128(502);
        let mirror = Uuid::from_u128(503);
        let mut read = super::super::tests::number_snapshot(160);
        read.cells[1].value = CellValue::Number(Some("4".into()));
        let target_read = ColumnTable {
            can_manage: false,
            columns: vec![read.columns[1].clone()],
            cells: vec![read.cells[1].clone()],
            ..read.clone()
        };
        let mut preview = ConnectionPreview::new(
            board,
            target,
            "Review".into(),
            "Sketch".into(),
            "g-b".into(),
            "Work".into(),
            "#443322".into(),
            target_read,
            Vec::new(),
            Vec::new(),
        );
        preview.can_edit = true;
        let mut link = read.columns[1].clone();
        link.id = connection;
        link.kind = ColumnKind::ConnectBoards;
        link.title = "Related work".into();
        link.position = 2;
        read.columns.push(link);
        let mut definition = read.columns[1].clone();
        definition.id = mirror;
        definition.kind = ColumnKind::Mirror;
        definition.title = "Mirror".into();
        definition.position = 3;
        read.columns.push(definition);
        let mirror_cell = |text: &str| TypedCell {
            column_id: mirror,
            item_id: source,
            revision: 1,
            value: CellValue::Mirror(MirrorValue {
                kind: Some(ColumnKind::Number),
                done_only: false,
                issue: None,
                number_result: Some(text.to_owned()),
                values: vec![MirroredValue {
                    item_id: target,
                    board_id: board,
                    item_name: "Sketch".into(),
                    column_id: number,
                    text: Some(text.to_owned()),
                    color: None,
                    done: false,
                }],
            }),
        };
        read.cells.push(mirror_cell("4"));
        let latest = TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: vec![SavedItem {
                group_id: None,
                parent_item_id: None,
                id: source,
                revision: 1,
                title: "Ink".into(),
                update_count: 0,
            }],
            columns: ColumnTable {
                cells: vec![mirror_cell("6")],
                ..read.clone()
            },
            status: None,
        };
        let mut ordinary_write_window = latest.clone();
        ordinary_write_window.columns.cells = vec![mirror_cell("8")];
        let choices = vec![MirrorBoardChoice {
            id: board,
            name: "Review".into(),
            columns: vec![MirrorColumnChoice {
                id: number,
                name: "Numbers".into(),
                kind: ColumnKind::Number,
            }],
        }];
        let saved = TypedCell {
            column_id: number,
            item_id: target,
            revision: 2,
            value: CellValue::Number(Some("6".into())),
        };

        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding =
                    session::Session::with_mirror_for_tests(choices, preview, saved, latest);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("mirror", cx);
            w.click("choose-mirror-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Mirror"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            w.within("column-mirror-connection").click("input", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let target_choice = format!("column-mirror-field-{board}");
            assert_eq!(w.find(target_choice.clone()).label(), Some("Review"));
            w.click("column-create", cx);
            assert_eq!(w.find("column-save-error").label(), Some("Choose a Connect boards column and one accessible Text, Number, Date or Status column of the same type on each selected board."));
            w.within(target_choice).click("input", cx);
            w.press("down", cx);
            w.press("enter", cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("column-mirror-numbers").value(), Some("Sum"));
            w.click("column-cancel", cx);
            w.click("add-input-g-a", cx);
            w.input("Retained entry draft", cx);
            w.click("board-search-input", cx);
            assert_eq!(w.find("board-search-input").focused(), Some(true));
            w.click(format!("mirror-cell-{mirror}-{source}"), cx);
            w.click(format!("mirror-edit-{target}-{number}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("mirror-edit-value").value(), Some("4"));
            assert_eq!(w.find("mirror-edit-value").focused(), Some(true));
            assert_eq!(w.find("board-search-input").focused(), Some(false));
            w.press("tab", cx);
            assert_eq!(w.find("mirror-edit-value").focused(), Some(false));
            w.click("mirror-edit-value", cx);
            assert_eq!(w.find("mirror-edit-value").focused(), Some(true));
            w.press("secondary-a", cx);
            w.press("6", cx);
            assert_eq!(w.find("mirror-edit-value").value(), Some("6"));
            assert_eq!(w.find("board-search-input").value(), Some(""));
            w.click("mirror-edit-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("mirror-value-summary").label(), Some("6"));
            assert!(
                w.try_find(format!("mirror-edit-{target}-{number}"))
                    .is_some()
            );
            assert!(w.try_find("mirror-edit-save").is_none());
            assert_eq!(
                w.find("add-input-g-a").value(),
                Some("Retained entry draft")
            );
            assert_eq!(
                table.read(cx).accepted_value(number, target).unwrap().value,
                CellValue::Number(Some("6".into()))
            );
            table.update(cx, |table, cx| {
                table.binding =
                    session::Session::with_item_audit_window_for_tests(ordinary_write_window);
                table.accept_cell_save(
                    TypedCell {
                        column_id: number,
                        item_id: target,
                        revision: 3,
                        value: CellValue::Number(Some("8".into())),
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
            assert_eq!(w.find("mirror-value-summary").label(), Some("8"));
            let panel = table.read(cx).columns.mirror.as_ref().unwrap().read(cx);
            assert_eq!(
                panel.value.as_ref().unwrap().values[0].text.as_deref(),
                Some("8")
            );
            {
                let table = table.read(cx);
                assert!(
                    table
                        .mirror_dependents(board, target, &[number])
                        .contains(&source)
                );
                assert!(
                    table
                        .mirror_dependents(board, target, &[Uuid::nil()])
                        .is_empty()
                );
            }
            table.update(cx, |table, cx| assert!(table.dismiss_top(w, cx)));
        })
        .unwrap();
    }
}
