//! Status snapshots carry the owning item's shared revision.
//! An uncertain write is followed by a read; choosing again is always deliberate.
use super::*;
#[cfg(test)]
use boardcraft_client::TableWindow;
use boardcraft_client::{
    BoardColumn, CellEdit, CellValue, ColumnKind, StatusCell, StatusChoice, StatusEdit, StatusTable,
};
use gpui_kit::{
    AnyElement, Hsla, MouseButton, StyleRefinement,
    base::StyledExt as _,
    component::{
        Colorize,
        button::{ButtonCustomVariant, ButtonVariants},
        popover::{Popover, PopoverState},
    },
    rems,
};
use std::{cell::Cell, collections::HashSet};
mod bulk;
mod labels;
use labels::LabelPicker;

pub(super) struct StatusColumn {
    generation: Uuid,
    accepted: Option<StatusTable>,
    cells: HashMap<Uuid, CellFocus>,
    loading: bool,
    failed: bool,
    notice: Option<String>,
    pending: Option<Target>,
    // While a write is pending, None is the user's explicit Empty choice.
    pending_value: Option<String>,
    row_writes: HashMap<Uuid, (Target, Option<String>)>,
    row_review: Option<StatusRowReview>,
    request: Option<Task<()>>,
    bulk: bulk::BulkStatus,
    labels: labels::LabelManagement,
    secondary_palettes: HashMap<Uuid, Vec<StatusChoice>>,
    secondary_loading: HashSet<Uuid>,
    secondary_open: Option<SecondaryStatus>,
}

#[derive(Clone)]
struct SecondaryStatus {
    column: Uuid,
    item: Uuid,
    revision: i64,
    focus: FocusHandle,
    trigger: Option<FocusHandle>,
}

struct CellFocus {
    index: usize,
    trigger: FocusHandle,
    selected: FocusHandle,
    baseline: Rc<Cell<Option<Target>>>,
    open: Rc<Cell<bool>>,
}

#[derive(Clone, Copy)]
struct Target {
    generation: Uuid,
    column: Uuid,
    item: Uuid,
    revision: i64,
}

#[derive(Clone)]
struct StatusRowReview {
    target: Target,
    label: String,
    saved: Result<i64, EditError>,
    reload_board: bool,
}

impl StatusColumn {
    pub(super) fn picker_open(&self) -> bool {
        self.bulk.open.get()
            || self.secondary_open.is_some()
            || self.cells.values().any(|cell| cell.open.get())
    }
    pub(super) fn editing_items(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.cells
            .iter()
            .filter(|(_, cell)| cell.open.get())
            .map(|(item, _)| *item)
            .chain(self.secondary_open.iter().map(|editor| editor.item))
    }
    pub(super) fn editing_slot(&self, column: Uuid, item: Uuid) -> bool {
        self.secondary_open
            .as_ref()
            .is_some_and(|editor| editor.item == item && editor.column == column)
            || (self
                .accepted
                .as_ref()
                .is_some_and(|table| table.column_id == column)
                && self.cells.get(&item).is_some_and(|cell| cell.open.get()))
    }
    pub(super) fn clear_secondary(&mut self) {
        self.secondary_open = None;
        self.secondary_palettes.clear();
        self.secondary_loading.clear();
    }
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            generation: Uuid::new_v4(),
            accepted: None,
            cells: HashMap::new(),
            loading: true,
            failed: false,
            notice: None,
            pending: None,
            pending_value: None,
            row_writes: HashMap::new(),
            row_review: None,
            request: None,
            bulk: bulk::BulkStatus::new(cx),
            labels: labels::LabelManagement::new(),
            secondary_palettes: HashMap::new(),
            secondary_loading: HashSet::new(),
            secondary_open: None,
        }
    }

    pub(super) fn accept(&mut self, mut read: StatusTable, cx: &mut App) {
        if let Some(accepted) = &self.accepted
            && accepted.column_id == read.column_id
        {
            for cell in &mut read.cells {
                if let Some(focus) = self.cells.get(&cell.item_id)
                    && let Some(newer) = accepted.cells.get(focus.index)
                    && newer.revision > cell.revision
                {
                    *cell = newer.clone();
                }
            }
        }
        for (index, cell) in read.cells.iter().enumerate() {
            let focus = self.cells.entry(cell.item_id).or_insert_with(|| CellFocus {
                index,
                trigger: cx.focus_handle().tab_stop(true),
                selected: cx.focus_handle().tab_stop(true),
                baseline: Rc::new(Cell::new(None)),
                open: Rc::new(Cell::new(false)),
            });
            focus.index = index;
        }
        self.cells.retain(|id, focus| {
            read.cells
                .get(focus.index)
                .is_some_and(|cell| &cell.item_id == id)
        });
        self.accepted = Some(read);
        self.loading = false;
        self.failed = false;
    }

    pub(super) fn is_saving(&self) -> bool {
        !self.row_writes.is_empty() || self.bulk.active() || self.blocks_view_changes()
    }

    pub(super) fn blocks_view_changes(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn writing_row(&self, item: Uuid) -> bool {
        self.row_writes.contains_key(&item) || self.bulk.pending.contains(&item)
    }

    pub(super) fn begin_card_write(
        &mut self,
        card: &boardcraft_client::VisualItem,
        column: Uuid,
        value: Option<String>,
    ) -> bool {
        if self.writing_row(card.id) {
            return false;
        }
        let target = Target {
            generation: self.generation,
            column,
            item: card.id,
            revision: card.revision,
        };
        self.row_writes.insert(card.id, (target, value));
        true
    }

    pub(super) fn finish_card_write(&mut self, item: Uuid) {
        self.row_writes.remove(&item);
    }

    pub(super) fn expects_cell(&self, cell: &boardcraft_client::TypedCell) -> bool {
        (self.bulk.pending.contains(&cell.item_id) && matches!(cell.value, CellValue::Status(_)))
            || self
                .row_writes
                .get(&cell.item_id)
                .is_some_and(|(target, value)| {
                    target.column == cell.column_id
                        && target.revision.checked_add(1) == Some(cell.revision)
                        && matches!(&cell.value, CellValue::Status(saved) if saved == value)
                })
    }

    pub(super) fn replace_snapshot(
        &mut self,
        read: Option<StatusTable>,
        table_pending: &mut bool,
        cx: &mut App,
    ) {
        // The batch owns its write task until all targets have been reviewed.
        // Replacing a page (including the batch's own readback) must not cancel it.
        if !self.bulk.active() {
            self.generation = Uuid::new_v4();
            self.request = None;
        }
        // Cancelling the request also cancels the completion that unlocks the table.
        if self.pending.take().is_some() {
            self.pending_value = None;
            *table_pending = false;
        }
        if self.row_review.take().is_some() {
            self.notice = None;
        }
        if let Some(read) = read {
            self.bulk.review(&read);
            self.accept(read, cx);
            if let Some(notice) = self.bulk.notice() {
                self.notice = Some(notice);
            }
        } else {
            self.accepted = None;
            self.cells.clear();
            self.loading = false;
            self.failed = false;
        }
    }

    pub(super) fn extend(&mut self, read: StatusTable, cx: &mut App) {
        let Some(current) = self
            .accepted
            .as_mut()
            .filter(|current| current.column_id == read.column_id)
        else {
            self.accept(read, cx);
            return;
        };
        for cell in read.cells {
            match self.cells.entry(cell.item_id) {
                std::collections::hash_map::Entry::Occupied(focus) => {
                    let current = &mut current.cells[focus.get().index];
                    if current.revision <= cell.revision {
                        *current = cell;
                    }
                }
                std::collections::hash_map::Entry::Vacant(focus) => {
                    focus.insert(CellFocus {
                        index: current.cells.len(),
                        trigger: cx.focus_handle().tab_stop(true),
                        selected: cx.focus_handle().tab_stop(true),
                        baseline: Rc::new(Cell::new(None)),
                        open: Rc::new(Cell::new(false)),
                    });
                    current.cells.push(cell);
                }
            }
        }
        current.title = read.title;
        current.choices = read.choices;
        self.loading = false;
        self.failed = false;
    }

    pub(super) fn snapshot(&self) -> Option<&StatusTable> {
        self.accepted.as_ref()
    }

    fn begin_write(&mut self, target: Target, value: &Option<String>) {
        self.pending = Some(target);
        self.pending_value.clone_from(value);
        self.notice = None;
    }

    fn display_value<'a>(
        &'a self,
        column: Uuid,
        item: Uuid,
        revision: i64,
        accepted: &'a Option<String>,
    ) -> &'a Option<String> {
        if let Some((target, value)) = self.row_writes.get(&item)
            && target.column == column
            && target.revision == revision
        {
            return value;
        }
        if self.row_review.is_none()
            && self.pending.is_some_and(|target| {
                target.column == column && target.item == item && target.revision == revision
            })
        {
            &self.pending_value
        } else {
            accepted
        }
    }

    fn saving_text(&self, column: Uuid, item: Uuid) -> Option<&'static str> {
        // A routine save shows no status copy. Reviewing a conflict is a
        // read state, not save chatter.
        if self
            .pending
            .is_some_and(|target| target.column == column && target.item == item)
            && self.row_review.is_some()
        {
            Some("Checking…")
        } else {
            None
        }
    }

    fn cell(&self, item: Uuid) -> Option<&StatusCell> {
        self.accepted
            .as_ref()?
            .cells
            .get(self.cells.get(&item)?.index)
    }

    pub(super) fn choices(&self, column: Uuid) -> Option<&[StatusChoice]> {
        self.accepted
            .as_ref()
            .filter(|table| table.column_id == column)
            .map(|table| table.choices.as_slice())
            .or_else(|| self.secondary_palettes.get(&column).map(Vec::as_slice))
    }

    pub(super) fn advance_row_revision(&mut self, item: Uuid, revision: i64) {
        if let Some(focus) = self.cells.get(&item)
            && let Some(cell) = self
                .accepted
                .as_mut()
                .and_then(|table| table.cells.get_mut(focus.index))
        {
            cell.revision = cell.revision.max(revision);
        }
    }

    pub(super) fn accept_external_cell(&mut self, saved: &boardcraft_client::TypedCell) {
        if let CellValue::Status(value) = &saved.value
            && let Some(table) = &mut self.accepted
            && table.column_id == saved.column_id
            && let Some(focus) = self.cells.get(&saved.item_id)
            && let Some(cell) = table.cells.get_mut(focus.index)
            && cell.revision <= saved.revision
        {
            cell.value.clone_from(value);
            cell.revision = saved.revision;
        }
    }

    /// An accepted label patch repaints cells, palettes and summaries in place,
    /// so an editor that is still open does not have to reload the board.
    pub(super) fn apply_external_label(&mut self, column: Uuid, choice: &StatusChoice) {
        let choices = match self
            .accepted
            .as_mut()
            .filter(|table| table.column_id == column)
        {
            Some(table) => &mut table.choices,
            None => self.secondary_palettes.entry(column).or_default(),
        };
        match choices
            .iter_mut()
            .find(|candidate| candidate.key == choice.key)
        {
            Some(current) => {
                current.label.clone_from(&choice.label);
                current.color.clone_from(&choice.color);
                current.state = choice.state;
            }
            None => choices.push(choice.clone()),
        }
    }

    pub(super) fn labels_active(&self) -> bool {
        self.labels.picker.is_some()
    }

    pub(super) fn bulk_labels_active(&self) -> bool {
        self.labels.picker == Some(LabelPicker::Bulk)
    }
}

fn lane() -> gpui_kit::Div {
    div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
}

pub(super) fn color(choice: Option<&StatusChoice>, cx: &App) -> Hsla {
    // Label colors and the source empty grey are cell data, not chrome tokens.
    choice.map_or_else(
        || gpui_kit::rgb(0xc4c4c4).into(),
        |choice| Hsla::parse_hex(&choice.color).unwrap_or(cx.theme().muted_foreground),
    )
}

fn tile_style(bg: Hsla, cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(bg)
        .foreground(gpui_kit::white())
        .hover(bg.darken(0.08))
        .active(bg.darken(0.15))
}

fn idle_tile(
    id: SharedString,
    caption: &str,
    accessible: String,
    bg: Hsla,
    touch: bool,
    disabled: bool,
    cx: &App,
) -> gpui_kit::base::Button {
    let ring = cx.theme().ring;
    gpui_kit::base::Button::new(id)
        .w_full()
        .h_full()
        .min_h(rems(if touch { 2.75 } else { 2. }))
        .text_sm()
        .text_color(gpui_kit::white())
        .bg(bg)
        .hover(move |style| style.bg(bg.darken(0.08)))
        .active(move |style| style.bg(bg.darken(0.15)))
        .focus_visible(move |style| style.border_1().border_color(ring))
        .accessibility_label(accessible)
        .disabled(disabled)
        .child(caption.to_owned())
}

impl Table {
    pub(super) fn summary_status(&self, column: Uuid, item: Uuid) -> Option<Option<&str>> {
        if self
            .status
            .snapshot()
            .is_some_and(|table| table.column_id == column)
        {
            return self.status.cell(item).map(|cell| cell.value.as_deref());
        }
        match &self.accepted_value(column, item)?.value {
            CellValue::Status(value) => Some(value.as_deref()),
            _ => None,
        }
    }

    pub(super) fn load_secondary_status_palettes(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(read) = &self.columns.accepted else {
            return;
        };
        let actor = read.actor_id;
        let primary = self.status.snapshot().map(|status| status.column_id);
        let columns = read
            .columns
            .iter()
            .filter(|column| column.kind == ColumnKind::Status)
            .map(|column| column.id)
            .filter(|column| primary != Some(*column))
            .filter(|column| !self.status.secondary_palettes.contains_key(column))
            .filter(|column| self.status.secondary_loading.insert(*column))
            .collect::<Vec<_>>();
        if columns.is_empty() {
            return;
        }
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        cx.spawn_in(w, async move |table, cx| {
            let results = futures::future::join_all(columns.into_iter().map(|column| {
                let (binding, executor) = (&binding, &executor);
                async move {
                    (
                        column,
                        session::read_status_labels(binding, board, column, executor).await,
                    )
                }
            }))
            .await;
            let _ = table.update(cx, |table, cx| {
                for (column, result) in results {
                    table.status.secondary_loading.remove(&column);
                    if let Ok(labels) = result
                        && labels.actor_id == actor
                        && labels.column_id == column
                        && table
                            .columns
                            .accepted
                            .as_ref()
                            .is_some_and(|read| read.actor_id == actor)
                    {
                        table
                            .status
                            .secondary_palettes
                            .insert(column, labels.choices);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn status_cell_in_column(
        &self,
        column: &BoardColumn,
        item: Uuid,
        name: &str,
        style: &StyleRefinement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self
            .status
            .snapshot()
            .is_some_and(|read| read.column_id == column.id)
        {
            return self.status_cell(item, name, style, cx);
        }
        let id = column.id;
        let Some(cell) = self.accepted_value(id, item) else {
            return lane()
                .refine_style(style)
                .text_sm()
                .child("Loading…")
                .into_any_element();
        };
        let CellValue::Status(value) = &cell.value else {
            return lane().refine_style(style).into_any_element();
        };
        if let Some(progress) = self.status.saving_text(id, item) {
            return idle_tile(
                key(format!("status-{id}-{item}")),
                progress,
                format!("{} for {name}: {progress}", column.title),
                gpui_kit::rgb(0x757575).into(),
                self.presentation.is_touch(),
                true,
                cx,
            )
            .refine_style(style)
            .into_any_element();
        }
        let value = self.status.display_value(id, item, cell.revision, value);
        let choices = self.status.secondary_palettes.get(&id);
        let selected = choices.and_then(|choices| {
            choices.iter().find(|choice| {
                (choice.key != "empty").then_some(choice.key.as_str()) == value.as_deref()
            })
        });
        let mut label = selected
            .map(|choice| choice.label.clone())
            .or_else(|| value.clone())
            .unwrap_or_default();
        let archived = selected.is_some_and(|choice| choice.state != 0);
        if archived && !label.is_empty() {
            label.push_str("  (archived)");
        }
        let label = label.as_str();
        let bg = color(selected, cx);

        let disabled = self.busy() || self.status.writing_row(item) || !self.read.is_editable();
        let accessible = format!(
            "{} for {name}: {}",
            column.title,
            if label.is_empty() { "Empty" } else { label }
        );
        let Some(picker) = self
            .status
            .secondary_open
            .as_ref()
            .filter(|open| open.column == id && open.item == item)
            .cloned()
        else {
            let revision = cell.revision;
            return idle_tile(
                key(format!("status-{id}-{item}")),
                label,
                accessible,
                bg,
                self.presentation.is_touch(),
                disabled,
                cx,
            )
            .refine_style(style)
            .on_click(cx.listener(move |table, _, w, cx| {
                if !table.status.secondary_palettes.contains_key(&id) {
                    table.load_secondary_status_palettes(w, cx);
                    return;
                }
                let trigger = w.focused(cx);
                let focus = cx.focus_handle().tab_stop(true);
                table.status.secondary_open = Some(SecondaryStatus {
                    column: id,
                    item,
                    revision,
                    focus,
                    trigger,
                });
                cx.notify();
            }))
            .into_any_element();
        };
        let trigger = Button::new(key(format!("status-{id}-{item}")))
            .custom(tile_style(bg, cx))
            .rounded_none()
            .w_full()
            .h_full()
            .bg(bg)
            .text_color(gpui_kit::white())
            .min_h(rems(if self.presentation.is_touch() {
                2.75
            } else {
                2.
            }))
            .label(label.to_owned())
            .accessibility_label(accessible)
            .when_some(picker.trigger.as_ref(), |button, focus| {
                button.track_focus(focus)
            })
            .disabled(disabled);
        let return_focus = picker.trigger.clone();
        let view = cx.weak_entity();
        let closing_view = view.clone();
        let choices = choices.cloned().unwrap_or_default();
        let value = value.clone();
        let presentation = self.presentation;
        let title = column.title.clone();
        lane()
            .refine_style(style)
            .child(
                Popover::new(key(format!("status-popup-{id}-{item}")))
                    .open(true)
                    .track_focus(&picker.focus)
                    .trigger_style(StyleRefinement::default().w_full().h_full())
                    .on_open_change(move |open, w, cx| {
                        if !open {
                            if let Some(trigger) = &return_focus {
                                trigger.focus(w, cx);
                            }
                            let _ = closing_view.update(cx, |table, cx| {
                                table.status.secondary_open = None;
                                cx.notify();
                            });
                        }
                    })
                    .trigger(trigger)
                    .content(move |_, _, cx| {
                        let popup = cx.weak_entity();
                        let owner = view.clone();
                        let target = picker.clone();
                        crate::StatusPalette::new(choices.clone(), &picker.focus)
                            .namespace(format!("status-{id}"))
                            .label(format!("Choose {title}"))
                            .presentation(presentation)
                            .selection(value.clone())
                            .on_change(move |value, w, cx| {
                                let _ = popup.update(cx, |popup: &mut PopoverState, cx| {
                                    popup.dismiss(w, cx)
                                });
                                let _ = owner.update(cx, |table, cx| {
                                    table.save_secondary_status(&target, value, w, cx)
                                });
                            })
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn save_secondary_status(
        &mut self,
        target: &SecondaryStatus,
        value: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.read.is_editable() {
            return;
        }
        let column = target.column;
        let item = target.item;
        let target = Target {
            generation: self.status.generation,
            column,
            item,
            revision: target.revision,
        };
        let Some(cell) = self.accepted_value(column, item) else {
            return;
        };
        if cell.revision != target.revision {
            self.message = "Status changed elsewhere. Review the current value.";
            cx.notify();
            return;
        }
        if matches!(&cell.value, CellValue::Status(current) if *current == value) {
            return;
        }
        if self.read.is_structure() {
            let label = self
                .status
                .choices(column)
                .and_then(|choices| choices.iter().find(|choice| choice.value() == value))
                .filter(|choice| !choice.label.is_empty())
                .map_or_else(
                    || value.as_deref().unwrap_or("Empty"),
                    |choice| choice.label.as_str(),
                )
                .to_owned();
            self.save_windowed_status(target, value, label, false, w, cx);
            return;
        }
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.pending = true;
        self.status.begin_write(target, &value);
        let edit = CellEdit {
            revision: target.revision,
            value: CellValue::Status(value),
        };
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let result = session::save_cell(&binding, board, column, item, &edit, &executor).await;
            let _ = table.update_in(cx, |table, w, cx| {
                table.pending = false;
                table.status.pending = None;
                table.status.pending_value = None;
                match result {
                    Ok(saved) => {
                        table.accept_cell_save(saved, w, cx);
                        table.refresh_text_board(w, cx);
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                        cx.emit(AccessLost(error))
                    }
                    Err(error) => {
                        table.status.notice = Some(
                            "Status not confirmed. Review the current value before choosing again."
                                .into(),
                        );
                        if !matches!(error, EditError::InvalidDraft) {
                            table.reload(w, cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn status_header(&self) -> impl IntoElement {
        lane().child(
            self.status
                .accepted
                .as_ref()
                .map_or("Status", |table| &table.title)
                .to_owned(),
        )
    }

    pub(super) fn status_cell(
        &self,
        item: Uuid,
        name: &str,
        style: &StyleRefinement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(table) = &self.status.accepted else {
            return lane()
                .refine_style(style)
                .text_sm()
                .child(if self.status.loading {
                    "Loading…"
                } else {
                    "Unavailable"
                })
                .into_any_element();
        };
        let Some(cell) = self.status.cell(item) else {
            return lane()
                .refine_style(style)
                .text_sm()
                .child("Reload statuses")
                .into_any_element();
        };
        let Some(focus) = self.status.cells.get(&item) else {
            return lane().refine_style(style).into_any_element();
        };
        let value = self
            .status
            .display_value(table.column_id, item, cell.revision, &cell.value);
        let selected = table.choices.iter().find(|choice| {
            (choice.key != "empty").then_some(choice.key.as_str()) == value.as_deref()
        });
        let progress = self.status.saving_text(table.column_id, item);
        let bg = if progress.is_some() {
            gpui_kit::rgb(0x757575).into()
        } else {
            color(selected, cx)
        };
        let label = progress.unwrap_or_else(|| {
            selected
                .filter(|choice| !choice.label.is_empty())
                .map_or("Empty", |choice| choice.label.as_str())
        });

        let caption =
            progress.unwrap_or_else(|| selected.map_or(" ", |choice| choice.label.as_str()));
        let accessible = format!("{} for {name}: {label}", table.title);
        let label_picker = LabelPicker::Item(item);
        let editing_here = self.status.labels.picker == Some(label_picker);
        let disabled = (self.busy() && !editing_here)
            || self.status.writing_row(item)
            || !self.read.is_editable()
            || self.status.loading
            || self.status.failed;
        let target = Target {
            generation: self.status.generation,
            column: table.column_id,
            item,
            revision: cell.revision,
        };
        let trigger = idle_tile(
            key(format!("status-{item}")),
            caption,
            accessible,
            bg,
            self.presentation.is_touch(),
            disabled,
            cx,
        )
        .track_focus(&focus.trigger);
        if disabled {
            return trigger.refine_style(style).into_any_element();
        }
        let view = cx.weak_entity();
        let initial = focus.selected.clone();
        let return_focus = focus.trigger.clone();
        let baseline = focus.baseline.clone();
        let open_baseline = baseline.clone();
        let open_change = focus.open.clone();
        let opening_view = view.clone();
        let manageable = self.read.is_manageable();
        let presentation = self.presentation;
        let picker = Popover::new(key(format!("status-popup-{item}")))
            .open(focus.open.get())
            // The controlled close callback retains pending drafts and remembers
            // the dismissal request until their acknowledgements arrive.
            .overlay_closable(true)
            .trigger_style(StyleRefinement::default().w_full().h_full())
            .track_focus(&initial)
            .on_open_change(move |is_open, w, cx| {
                if *is_open {
                    open_baseline.set(Some(target));
                }
                let _ = opening_view.update(cx, |table, cx| {
                    open_change
                        .set(*is_open || table.keep_status_label_picker_open(label_picker, w, cx));
                    cx.notify();
                });
            })
            .trigger(
                trigger.on_mouse_down(MouseButton::Left, move |_, w, cx| return_focus.focus(w, cx)),
            )
            .content(move |_, w, cx| {
                let popup = cx.weak_entity();
                if let Ok(Some(editor)) = view.update(cx, |table, cx| {
                    table.status_labels_content(label_picker, popup.clone(), w, cx)
                }) {
                    return editor;
                }
                let choose_owner = view.clone();
                let choose_popup = popup.clone();
                let choose_baseline = baseline.clone();
                let (choices, value) = view
                    .read_with(cx, |table, _| {
                        table
                            .status
                            .snapshot()
                            .map(|status| {
                                (
                                    status.choices.clone(),
                                    table.status.cell(item).and_then(|cell| cell.value.clone()),
                                )
                            })
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                let mut palette = crate::StatusPalette::new(choices, &initial)
                    .presentation(presentation)
                    .selection(value.clone())
                    .on_change(move |value, w, cx| {
                        let captured = choose_baseline.get().unwrap_or(target);
                        _ = choose_popup.update(cx, |p: &mut PopoverState, cx| p.dismiss(w, cx));
                        _ = choose_owner
                            .update(cx, |table, cx| table.set_status(captured, value, w, cx));
                    });
                if manageable {
                    let view = view.clone();
                    palette = palette.edit_labels(Button::new("status-edit-labels").on_click(
                        move |_, w, cx| {
                            _ = view.update(cx, |table, cx| {
                                table.open_status_labels(label_picker, target.column, w, cx)
                            });
                        },
                    ));
                }
                palette.into_any_element()
            });
        lane().refine_style(style).child(picker).into_any_element()
    }

    pub(super) fn status_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.status.is_saving() {
            return None;
        }
        let notice = self.status.notice.as_ref()?;
        Some(
            div()
                .id("status-notice")
                .role(Role::Status)
                .test_support()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_sm()
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .whitespace_normal()
                        .child(notice.clone()),
                )
                .children(self.bulk_status_failures(cx))
                .children(self.status.row_review.as_ref().map(|review| {
                    let reload_board = review.reload_board;
                    Button::new("review-status-row")
                        .small()
                        .label(if reload_board {
                            "Reload board"
                        } else {
                            "Review status"
                        })
                        .disabled(self.pending || self.host_busy)
                        .on_click(cx.listener(move |table, _, w, cx| {
                            if reload_board {
                                table.reload(w, cx);
                            } else {
                                table.review_windowed_status(w, cx);
                            }
                        }))
                }))
                .children(self.status.failed.then(|| {
                    Button::new("reload-status")
                        .small()
                        .label("Reload statuses")
                        .disabled(self.pending || self.status.loading)
                        .on_click(cx.listener(|table, _, w, cx| table.load_status(w, cx)))
                }))
                .into_any_element(),
        )
    }

    pub(super) fn load_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let generation = Uuid::new_v4();
        self.status.generation = generation;
        self.status.loading = true;
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let result = session::read_status(&binding, board, &executor).await;
            let _ = table.update(cx, |table, cx| {
                table.finish_status_read(generation, result, cx)
            });
        }));
        cx.notify();
    }

    fn finish_status_read(
        &mut self,
        generation: Uuid,
        result: Result<StatusTable, EditError>,
        cx: &mut Context<Self>,
    ) {
        if self.status.generation != generation {
            return;
        }
        self.status.loading = false;
        match result {
            Ok(read) => {
                let notice = (!self.status.failed)
                    .then(|| self.status.notice.clone())
                    .flatten();
                self.status.bulk.review(&read);
                self.status.accept(read, cx);
                self.status.notice = self.status.bulk.notice().or(notice);
                self.sync_bulk_status_journal(cx);
            }
            Err(error) => {
                self.status.failed = true;
                self.status.notice =
                    Some("Could not load statuses. Reload statuses to try again.".into());
                if matches!(
                    error,
                    EditError::SessionRejected | EditError::PermissionDenied
                ) {
                    cx.emit(AccessLost(error));
                }
            }
        }
        cx.notify();
    }

    fn set_status(
        &mut self,
        target: Target,
        value: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target.generation != self.status.generation
            || self.busy()
            || !self.read.is_editable()
            || self.status.loading
            || self.status.failed
        {
            return;
        }
        let Some(table) = &self.status.accepted else {
            return;
        };
        let Some(cell) = self.status.cell(target.item) else {
            return;
        };
        if let Some(focus) = self.status.cells.get(&target.item) {
            focus.trigger.focus(w, cx);
        }
        if cell.value == value {
            return;
        }
        let label = table
            .choices
            .iter()
            .find(|choice| choice.value() == value)
            .filter(|choice| !choice.label.is_empty())
            .map_or("Empty", |choice| choice.label.as_str())
            .to_owned();
        if self.read.is_structure() {
            self.save_windowed_status(target, value, label, true, w, cx);
            return;
        }
        self.pending = true;
        self.status.begin_write(target, &value);
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let result = session::set_status(
                &binding,
                board,
                target.column,
                target.item,
                &StatusEdit {
                    revision: target.revision,
                    value,
                    operation_id: None,
                },
                &executor,
            )
            .await;
            let reread = if result.is_err()
                && !matches!(
                    result,
                    Err(EditError::SessionRejected | EditError::PermissionDenied)
                ) {
                Some(session::read_status(&binding, board, &executor).await)
            } else {
                None
            };
            let _ = table.update_in(cx, |table, w, cx| {
                if table.finish_status_write(target, label, result, reread, cx) {
                    table.refresh_after_status(w, cx);
                }
            });
        }));
        cx.notify();
    }

    fn save_windowed_status(
        &mut self,
        target: Target,
        value: Option<String>,
        label: String,
        primary: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.status.writing_row(target.item) {
            return;
        }
        let Some((ordinal, search)) = self.status_row_query(target.item) else {
            self.finish_windowed_status(
                StatusRowReview {
                    target,
                    label,
                    saved: Err(EditError::Conflict),
                    reload_board: true,
                },
                Err(EditError::Conflict),
                w,
                cx,
            );
            return;
        };
        self.status
            .row_writes
            .insert(target.item, (target, value.clone()));
        self.status.notice = None;
        let filters = self.view_filters.clone();
        let query = self.accepted_table_query.clone();
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        // Navigating away may drop this visit. Finish the submitted write
        // anyway and only deliver the result to a still-mounted table.
        cx.spawn_in(w, async move |table, cx| {
            let saved = if primary {
                session::set_status(
                    &binding,
                    board,
                    target.column,
                    target.item,
                    &StatusEdit {
                        revision: target.revision,
                        value,
                        operation_id: None,
                    },
                    &executor,
                )
                .await
                .map(|cell| boardcraft_client::TypedCell {
                    item_id: cell.item_id,
                    column_id: target.column,
                    revision: cell.revision,
                    value: CellValue::Status(cell.value),
                })
            } else {
                session::save_cell(
                    &binding,
                    board,
                    target.column,
                    target.item,
                    &CellEdit {
                        revision: target.revision,
                        value: CellValue::Status(value),
                    },
                    &executor,
                )
                .await
            };
            // Publish the acknowledged value immediately. The ordinary row
            // refresh also checks sorting, filters, summaries and automation.
            if query.is_some()
                && let Ok(cell) = &saved
            {
                let _ = table.update_in(cx, |table, w, cx| {
                    table.status.row_writes.remove(&target.item);
                    if target.generation != table.status.generation {
                        table.refresh_projection(w, cx);
                        return;
                    }
                    table.status.bulk.clear_failure(target.column, target.item);
                    table.status.accept_external_cell(cell);
                    if table
                        .accepted_value(cell.column_id, cell.item_id)
                        .is_some_and(|old| old.revision < cell.revision)
                    {
                        table.accept_cell_save(cell.clone(), w, cx);
                    } else {
                        table.refresh_item_derived(
                            target.item,
                            cell.revision,
                            Some(ColumnKind::Status),
                            w,
                            cx,
                        );
                    }
                    cx.notify();
                });
                return;
            }
            let saved = saved.map(|cell| cell.revision);
            let reread = match saved {
                Err(error @ (EditError::SessionRejected | EditError::PermissionDenied)) => {
                    Err(error)
                }
                _ => {
                    row_windows::read_projected_saved_row(
                        &binding,
                        board,
                        target.item,
                        ordinal,
                        &search,
                        &filters,
                        query.as_ref(),
                    )
                    .await
                }
            };
            let _ = table.update_in(cx, |table, w, cx| {
                table.status.row_writes.remove(&target.item);
                table.finish_windowed_status(
                    StatusRowReview {
                        target,
                        label,
                        saved,
                        reload_board: false,
                    },
                    reread,
                    w,
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    fn review_windowed_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.status.row_review.clone() else {
            return;
        };
        if self.pending || self.host_busy {
            return;
        }
        let Some((ordinal, search)) = self.status_row_query(review.target.item) else {
            self.finish_windowed_status(review, Err(EditError::Conflict), w, cx);
            return;
        };
        self.pending = true;
        self.status.pending = Some(review.target);
        let (binding, board) = (self.binding.clone(), self.board);
        let filters = self.view_filters.clone();
        let query = self.accepted_table_query.clone();
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let reread = row_windows::read_projected_saved_row(
                &binding,
                board,
                review.target.item,
                ordinal,
                &search,
                &filters,
                query.as_ref(),
            )
            .await;
            let _ = table.update_in(cx, |table, w, cx| {
                table.finish_windowed_status(review, reread, w, cx);
            });
        }));
        cx.notify();
    }

    fn finish_windowed_status(
        &mut self,
        mut review: StatusRowReview,
        reread: Result<row_windows::StatusRowRead, EditError>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = review.target;
        if target.generation != self.status.generation {
            return;
        }
        if self
            .status
            .pending
            .is_some_and(|pending| pending.item == target.item)
        {
            self.pending = false;
            self.status.pending = None;
            self.status.pending_value = None;
        }
        if self
            .status
            .row_review
            .as_ref()
            .is_some_and(|other| other.target.item != target.item)
            && review.saved.is_ok()
        {
            self.refresh_item_derived(
                target.item,
                review.saved.unwrap_or(target.revision),
                Some(ColumnKind::Status),
                w,
                cx,
            );
            return;
        }
        self.status.row_review = None;
        let minimum = review.saved.unwrap_or(target.revision);
        let accepted = reread.and_then(|read| {
            match read {
                row_windows::StatusRowRead::Present(layout, row) => {
                    self.accept_changed_row(target.item, minimum, layout, *row, w, cx)
                }
                row_windows::StatusRowRead::Removed(layout, columns, saved) => {
                    self.accept_status_removal(target.item, minimum, layout, columns, saved, w, cx)
                }
            }
            .then_some(())
            .ok_or(EditError::Conflict)
        });
        let reason = match review.saved {
            Ok(_) => "Status saved",
            Err(EditError::Conflict) => "Status changed elsewhere",
            Err(_) => "Status not confirmed",
        };
        match accepted {
            Ok(()) => {
                self.reconcile = false;
                self.status.bulk.clear_failure(target.column, target.item);
                self.status.notice = if review.saved.is_ok() {
                    self.status.bulk.notice()
                } else {
                    Some(format!(
                        "{reason}. Review the current value before choosing {} again.",
                        review.label
                    ))
                };
            }
            Err(error @ (EditError::SessionRejected | EditError::PermissionDenied)) => {
                self.reconcile = true;
                self.status.notice = Some("Checking current access.".into());
                cx.emit(AccessLost(error));
            }
            Err(error) => {
                self.reconcile = true;
                review.reload_board = matches!(error, EditError::Conflict | EditError::Missing);
                let action = if review.reload_board {
                    "Reload the board"
                } else {
                    "Review the current status"
                };
                self.status.notice = Some(format!("{reason}. {action} before choosing again."));
                self.status.row_review = Some(review);
            }
        }
        self.sync_bulk_status_journal(cx);
        cx.notify();
    }

    fn finish_status_write(
        &mut self,
        target: Target,
        label: String,
        result: Result<StatusCell, EditError>,
        reread: Option<Result<StatusTable, EditError>>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.status.generation != target.generation {
            return false;
        }
        let access_lost = matches!(
            &result,
            Err(EditError::SessionRejected | EditError::PermissionDenied)
        ) || matches!(
            &reread,
            Some(Err(EditError::SessionRejected | EditError::PermissionDenied))
        );
        self.pending = false;
        self.status.pending = None;
        self.status.pending_value = None;
        match result {
            Ok(saved) => {
                self.status.bulk.clear_failure(target.column, target.item);
                if let Some(table) = &mut self.status.accepted
                    && let Some(cell) = table
                        .cells
                        .iter_mut()
                        .find(|cell| cell.item_id == target.item)
                    && saved.revision >= cell.revision
                {
                    *cell = saved;
                }
                self.status.notice = self.status.bulk.notice();
            }
            Err(error @ (EditError::SessionRejected | EditError::PermissionDenied)) => {
                self.status.failed = true;
                self.status.notice = Some("Status not saved. Checking current access.".into());
                cx.emit(AccessLost(error));
            }
            Err(error) => {
                let confirmed = match reread {
                    Some(Ok(read)) => {
                        self.status.accept(read, cx);
                        true
                    }
                    Some(Err(
                        access_error @ (EditError::SessionRejected | EditError::PermissionDenied),
                    )) => {
                        self.status.failed = true;
                        cx.emit(AccessLost(access_error));
                        false
                    }
                    _ => {
                        self.status.failed = true;
                        false
                    }
                };
                let reason = if error == EditError::Conflict {
                    "Status changed elsewhere"
                } else {
                    "Status not confirmed"
                };
                self.status.notice = Some(if confirmed {
                    format!("{reason}. Review the current value before choosing {label} again.")
                } else {
                    format!(
                        "{reason}. Reload statuses, then review the current value before choosing {label} again."
                    )
                });
            }
        }
        self.sync_bulk_status_journal(cx);
        cx.notify();
        !access_lost
    }

    fn refresh_after_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // A Status save and its automatic effects can change item revisions,
        // names and groups. Read their accepted snapshot before exact lifecycle
        // commands; promoting a cached title to the new revision would hide edits.
        self.reconcile = true;
        self.message = "Reload the board to refresh current items.";
        self.reload(w, cx);
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::groups::tests::visit_titles;
    use gpui_kit::{
        TestAppContext, px,
        test::{TestEventExt, TestQueryExt, TestWindowExt},
    };

    fn accepted(value: Option<&str>, revision: i64) -> StatusTable {
        StatusTable {
            column_id: Uuid::from_u128(500),
            title: "Status".into(),
            choices: [
                ("working", "Working on it", "#579bfc"),
                ("done", "Done", "#00c875"),
                ("stuck", "Stuck", "#fdab3d"),
            ]
            .into_iter()
            .map(|(key, label, color)| StatusChoice {
                key: key.into(),
                label: label.into(),
                color: color.into(),
                state: 0,
            })
            .collect(),
            cells: [59, 61]
                .into_iter()
                .map(|id| StatusCell {
                    item_id: Uuid::from_u128(id),
                    revision,
                    value: value.map(str::to_owned),
                })
                .collect(),
        }
    }

    fn large_status_structure() -> MainTableRead {
        large_status_structure_with_counts(1, 1)
    }

    pub(super) fn large_status_structure_with_counts(first: usize, second: usize) -> MainTableRead {
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a", "name":"Work", "colour":"#443322", "revision":1, "collapsed":false, "item_count":first, "items":[]},
            {"id":"g-b", "name":"Other", "colour":"#443322", "revision":1, "collapsed":false, "item_count":second, "items":[]},
            {"id":"g-more", "name":"More", "colour":"#443322", "revision":1, "collapsed":false, "item_count":504, "items":[]},
        ])).unwrap();
        MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap()
    }

    pub(super) fn status_window(
        offset: usize,
        items: &[(u128, i64, &str)],
        primary: &str,
        secondary: &str,
    ) -> TableWindow {
        let mut columns = super::super::columns::tests::snapshot(160);
        let mut progress = columns.columns[1].clone();
        progress.id = Uuid::from_u128(502);
        progress.kind = ColumnKind::ProgressTracking;
        progress.title = "Progress".into();
        progress.position = 3;
        let mut priority = columns.columns[0].clone();
        priority.id = Uuid::from_u128(503);
        priority.title = "Priority".into();
        priority.position = 1;
        columns.columns[1].position = 2;
        columns.columns.insert(1, priority);
        columns.columns.push(progress);
        columns.cells.clear();
        let mut status = accepted(None, 1);
        status.cells.clear();
        let items = items
            .iter()
            .map(|&(id, revision, title)| {
                let item = Uuid::from_u128(id);
                let changed = revision > 1;
                let primary = Some(primary.to_owned());
                status.cells.push(StatusCell {
                    item_id: item,
                    revision,
                    value: primary.clone(),
                });
                for (column, value) in [
                    (500, CellValue::Status(primary)),
                    (
                        501,
                        CellValue::Text(changed.then(|| "Set by automation".into())),
                    ),
                    (
                        502,
                        CellValue::ProgressTracking(if changed { 10_000 } else { 0 }),
                    ),
                    (503, CellValue::Status(Some(secondary.into()))),
                ] {
                    columns.cells.push(boardcraft_client::TypedCell {
                        column_id: Uuid::from_u128(column),
                        item_id: item,
                        revision,
                        value,
                    });
                }
                SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: item,
                    revision,
                    title: title.into(),
                    update_count: 0,
                }
            })
            .collect();
        TableWindow {
            offset,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items,
            columns,
            status: Some(status),
        }
    }

    fn mount_large_status_board(table: &mut Table, w: &mut Window, cx: &mut Context<Table>) {
        let initial = status_window(
            0,
            &[(59, 1, "Ink"), (61, 1, "Sketch")],
            "working",
            "working",
        );
        table.read = large_status_structure();
        table.mount_snapshot(Some((initial.columns.clone(), None)), Some(initial), w, cx);
        table
            .status
            .secondary_palettes
            .insert(Uuid::from_u128(503), accepted(None, 1).choices);
    }

    #[gpui_kit::test]
    fn status_leaving_a_large_filter_removes_only_that_row(cx: &mut TestAppContext) {
        let [item, other, column] = [59, 61, 500].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            let before = Some(Uuid::from_u128(1000));
            let after = Some(Uuid::from_u128(1001));
            let mut initial = status_window(
                0,
                &[(59, 1, "Ink"), (61, 1, "Sketch")],
                "working",
                "working",
            );
            initial.search_revision = before;
            let columns = initial.columns.clone();
            table.update(cx, |board, cx| {
                board.view_filters.status_values.push("working".into());
                board.read = large_status_structure().with_search_revision(before);
                board.mount_snapshot(Some((columns.clone(), None)), Some(initial), w, cx);
            });
            w.render_frame(cx);
            w.click(format!("check-{other}"), cx);
            w.click("add-input-g-b", cx);
            w.input("Unsent draft", cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-24.))),
                cx,
            );
            let board = table.read(cx);
            let other_row = board.rows[&other].entity_id();
            let draft = board.entries["g-b"].input.entity_id();
            let scroll = board.scroll.offset();
            assert!(scroll.y < px(0.));
            table.update(cx, |board, cx| {
                board.finish_windowed_status(
                    StatusRowReview {
                        target: Target {
                            item,
                            column,
                            revision: 1,
                            generation: board.status.generation,
                        },
                        label: "Done".into(),
                        saved: Ok(2),
                        reload_board: false,
                    },
                    Ok(row_windows::StatusRowRead::Removed(
                        large_status_structure_with_counts(0, 1).with_search_revision(after),
                        columns,
                        SavedItem {
                            group_id: None,
                            parent_item_id: None,
                            id: item,
                            title: "Ink".into(),
                            revision: 2,
                            update_count: 0,
                        },
                    )),
                    w,
                    cx,
                );
            });
            w.render_frame(cx);
            let board = table.read(cx);
            assert_eq!(board.read.search_revision(), after);
            assert_eq!(board.match_count(cx), 505);
            assert_eq!(board.loaded_item(0), Some(other));
            assert_eq!(board.rows[&other].entity_id(), other_row);
            assert_eq!(board.entries["g-b"].input.entity_id(), draft);
            assert_eq!(w.find("add-input-g-b").value(), Some("Unsent draft"));
            assert_eq!(board.selection, [other]);
            assert_eq!(board.scroll.offset(), scroll);
            assert!(w.try_find(format!("row-{item}")).is_none());
            assert!(!board.reconcile);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn windowed_status_accepts_final_row_without_remounting_board(cx: &mut TestAppContext) {
        let [item, other, column] = [59, 61, 500].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let writes = Rc::new(Cell::new(0));
        let existing = cx
            .update_window(handle, |_, w, cx| {
                table.update(cx, |board, cx| mount_large_status_board(board, w, cx));
                w.render_frame(cx);
                w.click(format!("check-{other}"), cx);
                w.click("add-input-g-b", cx);
                w.input("Retained entry", cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-8.))),
                    cx,
                );
                let board = table.read(cx);
                let original = (
                    board.rows[&item].entity_id(),
                    board.rows[&other].entity_id(),
                    board.scroll.offset(),
                    w.find(format!("row-{other}")).bounds(),
                );
                assert!(original.2.y < px(0.));
                table.update(cx, |board, _| {
                    let latest = status_window(0, &[(59, 2, "Ink revised")], "stuck", "done");
                    board.binding = session::Session::with_windowed_status_for_tests(
                        large_status_structure(),
                        latest,
                        None,
                        (
                            column,
                            item,
                            StatusEdit {
                                revision: 1,
                                value: Some("done".into()),
                                operation_id: None,
                            },
                        ),
                        Ok(StatusCell {
                            item_id: item,
                            revision: 2,
                            value: Some("stuck".into()),
                        }),
                        writes.clone(),
                    );
                });
                w.click(format!("status-{item}"), cx);
                w.click("status-choice-done", cx);
                assert!(table.read(cx).status.is_saving());
                assert!(!table.read(cx).busy());
                assert!(!table.read(cx).status.blocks_view_changes());
                assert!(!table.read(cx).status.writing_row(other));
                original
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(!board.pending && !board.reconcile);
            assert!(board.status.notice.is_none());
            assert_eq!(board.read.groups()[2].item_count(), 504);
            assert_eq!(board.loaded_item(0), Some(item));
            assert_eq!(board.loaded_item(1), Some(other));
            assert_eq!(board.rows[&item].entity_id(), existing.0);
            assert_eq!(board.rows[&other].entity_id(), existing.1);
            assert_eq!(board.scroll.offset(), existing.2);
            assert_eq!(w.find(format!("row-{other}")).bounds(), existing.3);
            assert_eq!(w.find(format!("check-{other}")).checked(), Some(true));
            assert_eq!(w.find("add-input-g-b").value(), Some("Retained entry"));
            assert_eq!(
                w.find(format!("status-{item}")).label(),
                Some("Status for Ink revised: Stuck")
            );
            assert_eq!(board.read.groups()[0].items()[0].revision, 2);
            assert_eq!(
                board
                    .accepted_value(Uuid::from_u128(501), item)
                    .unwrap()
                    .value,
                CellValue::Text(Some("Set by automation".into()))
            );
            assert_eq!(
                board
                    .accepted_value(Uuid::from_u128(502), item)
                    .unwrap()
                    .value,
                CellValue::ProgressTracking(10_000)
            );
            assert_eq!(
                board
                    .accepted_value(Uuid::from_u128(503), item)
                    .unwrap()
                    .value,
                CellValue::Status(Some("done".into()))
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn windowed_status_moves_the_saved_row_and_updates_both_summaries(cx: &mut TestAppContext) {
        let [item, other, column] = [59, 61, 500].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let writes = Rc::new(Cell::new(0));
        let existing = cx
            .update_window(handle, |_, w, cx| {
                table.update(cx, |board, cx| mount_large_status_board(board, w, cx));
                w.render_frame(cx);
                w.click(format!("check-{other}"), cx);
                w.click("add-input-g-b", cx);
                w.input("Retained entry", cx);
                assert_eq!(
                    w.find(format!("status-summary-g-a-{column}-working"))
                        .label(),
                    Some("Working on it · 1 (100%)")
                );
                let board = table.read(cx);
                let row_entities = [item, other].map(|item| board.rows[&item].entity_id());
                table.update(cx, |board, _| {
                    board.binding = session::Session::with_windowed_status_for_tests(
                        large_status_structure_with_counts(0, 2),
                        status_window(0, &[(61, 1, "Sketch")], "working", "working"),
                        Some(status_window(1, &[(59, 2, "Ink")], "done", "working")),
                        (
                            column,
                            item,
                            StatusEdit {
                                revision: 1,
                                value: Some("done".into()),
                                operation_id: None,
                            },
                        ),
                        Ok(StatusCell {
                            item_id: item,
                            revision: 2,
                            value: Some("done".into()),
                        }),
                        writes.clone(),
                    );
                });
                w.click(format!("status-{item}"), cx);
                w.click("status-choice-done", cx);
                row_entities
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(!board.pending && !board.reconcile);
            assert!(board.status.notice.is_none());
            assert_eq!(board.loaded_item(0), Some(other));
            assert_eq!(board.loaded_item(1), Some(item));
            assert_eq!(
                [item, other].map(|item| board.rows[&item].entity_id()),
                existing
            );
            assert_eq!(w.find(format!("check-{other}")).checked(), Some(true));
            assert_eq!(w.find("add-input-g-b").value(), Some("Retained entry"));
            assert_eq!(
                w.find(format!("status-{item}")).label(),
                Some("Status for Ink: Done")
            );
            assert!(
                w.try_find(format!("status-summary-g-a-{column}-working"))
                    .is_none()
            );
            assert_eq!(
                w.find(format!("status-summary-g-b-{column}-working"))
                    .label(),
                Some("Working on it · 1 (50%)")
            );
            assert_eq!(
                w.find(format!("status-summary-g-b-{column}-done")).label(),
                Some("Done · 1 (50%)")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn windowed_status_secondary_reviews_uncertain_write_without_replay(cx: &mut TestAppContext) {
        let [item, column] = [59, 503].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let writes = Rc::new(Cell::new(0));
        let expected = || {
            (
                column,
                item,
                StatusEdit {
                    revision: 1,
                    value: Some("done".into()),
                    operation_id: None,
                },
            )
        };
        let latest = |offset| status_window(offset, &[(59, 2, "Ink")], "working", "done");
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |board, cx| {
                mount_large_status_board(board, w, cx);
                board.binding = session::Session::with_windowed_status_for_tests(
                    large_status_structure(),
                    latest(1),
                    None,
                    expected(),
                    Err(EditError::Transport),
                    writes.clone(),
                );
            });
            w.render_frame(cx);
            table.update(cx, |board, cx| {
                let target = SecondaryStatus {
                    column,
                    item,
                    revision: 1,
                    focus: cx.focus_handle(),
                    trigger: None,
                };
                board.save_secondary_status(&target, Some("done".into()), w, cx);
            });
            assert!(table.read(cx).status.is_saving());
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).reconcile);
            assert_eq!(
                w.find(format!("status-{column}-{item}")).label(),
                Some("Priority for Ink: Working on it")
            );
            assert_eq!(w.find("review-status-row").label(), Some("Review status"));
            table.update(cx, |board, _| {
                board.binding = session::Session::with_windowed_status_for_tests(
                    large_status_structure_with_counts(0, 2),
                    status_window(0, &[(61, 1, "Sketch")], "working", "working"),
                    Some(latest(1)),
                    expected(),
                    Err(EditError::Conflict),
                    writes.clone(),
                );
            });
            w.click("review-status-row", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert!(!table.read(cx).reconcile);
            assert_eq!(table.read(cx).loaded_item(1), Some(item));
            assert_eq!(
                w.find(format!("status-{column}-{item}")).label(),
                Some("Priority for Ink: Done")
            );
            assert!(w.try_find("review-status-row").is_none());
            assert!(
                table
                    .read(cx)
                    .status
                    .notice
                    .as_ref()
                    .unwrap()
                    .contains("before choosing Done again")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_secondary_status_uses_its_own_palette_and_write_route(cx: &mut TestAppContext) {
        let (window, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        let column = Uuid::from_u128(501);
        let writes = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut columns = crate::groups::columns::tests::snapshot(160);
                columns.columns[1].kind = ColumnKind::Status;
                columns.columns[1].title = "Priority".into();
                for value in &mut columns.cells {
                    value.value = CellValue::Status(Some("medium".into()));
                }
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    table.read.clone(),
                    columns.clone(),
                    writes.clone(),
                );
                table.status.accept(accepted(Some("done"), 1), cx);
                table.status.secondary_palettes.insert(
                    column,
                    vec![
                        StatusChoice {
                            key: "medium".into(),
                            label: "Medium".into(),
                            color: "#fdab3d".into(),
                            state: 0,
                        },
                        StatusChoice {
                            key: "high".into(),
                            label: "High".into(),
                            color: "#e2445c".into(),
                            state: 0,
                        },
                    ],
                );
                table.accept_columns(columns, w, cx);
            });
            w.render_frame(cx);
            let trigger = format!("status-{column}-{item}");
            assert_eq!(
                w.find(trigger.clone()).label(),
                Some("Priority for Ink: Medium")
            );
            assert_eq!(
                w.find(format!("status-summary-g-a-{column}-medium"))
                    .label(),
                Some("Medium · 1 (100%)")
            );
            assert_eq!(
                w.find(format!("status-summary-g-a-{}-done", Uuid::from_u128(500)))
                    .label(),
                Some("Done · 1 (100%)")
            );
            w.click(trigger, cx);
            w.render_frame(cx);
            let active = table.read(cx).status.secondary_open.as_ref().unwrap();
            assert_eq!((active.column, active.item), (column, item));
            assert!(w.try_find("status-choice-done").is_none());
            w.click(format!("status-{column}-choice-high"), cx);
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("status-{column}-{item}")).label(),
                Some("Priority for Ink: High")
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        cx.update(|cx| {
            let primary = table.read(cx).status.snapshot().unwrap();
            assert_eq!(primary.cells[0].value.as_deref(), Some("done"));
        });
    }

    #[gpui_kit::test]
    fn picker_preserves_selected_focus_and_always_offers_clear(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let trigger = format!("status-{}", Uuid::from_u128(59));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(accepted(Some("stuck"), 2), cx)
            });
            w.render_frame(cx);
            let row = w.find(format!("row-{}", Uuid::from_u128(59))).bounds();
            let tile = w.find(trigger.clone()).bounds();
            assert!(
                (row.size.height - tile.size.height).abs() <= gpui_kit::px(1.),
                "row {row:?}, tile {tile:?}"
            );
            assert_eq!(row.top(), tile.top());
            w.click(trigger.clone(), cx);
            w.render_frame(cx);
            assert_eq!(w.find("status-choice-stuck").focused(), Some(true));
            assert_eq!(w.find("status-choice-stuck").checked(), Some(true));
            let working = w.find("status-choice-working").bounds();
            let done = w.find("status-choice-done").bounds();
            let stuck = w.find("status-choice-stuck").bounds();
            assert_eq!(working.top(), done.top());
            assert_eq!(working.left(), stuck.left());
            assert!(stuck.top() > working.bottom());
            w.press("up", cx);
            assert_eq!(w.find("status-choice-done").focused(), Some(true));
            w.press("right", cx);
            assert_eq!(w.find("status-choice-stuck").focused(), Some(true));
            w.press("escape", cx);
            assert!(w.try_find("status-clear").is_none());
            assert_eq!(w.find(trigger.clone()).focused(), Some(true));
            w.press("enter", cx);
            w.press("enter", cx); // Confirming the accepted Stuck value closes without a write.
            assert!(w.try_find("status-clear").is_none());
            assert!(!table.read(cx).pending);
            assert!(table.read(cx).status.request.is_none());
            table.update(cx, |table, cx| {
                table.status.accept(accepted(None, 3), cx);
                cx.notify();
            });
            w.render_frame(cx);
            w.click(trigger.clone(), cx);
            assert_eq!(w.find("status-empty").focused(), Some(true));
            assert!(w.find("status-clear").visible());
            w.click("status-clear", cx);
            assert_eq!(w.find(trigger.clone()).focused(), Some(true));
            assert!(!table.read(cx).pending);
            assert!(table.read(cx).status.request.is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn windowed_status_replacement_releases_only_its_own_lock(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, _, cx| {
            table.update(cx, |table, cx| {
                table.pending = true;
                table.status.replace_snapshot(None, &mut table.pending, cx);
                assert!(table.pending);
                table.status.pending = Some(Target {
                    generation: table.status.generation,
                    column: Uuid::from_u128(500),
                    item: Uuid::from_u128(59),
                    revision: 1,
                });
                table.status.replace_snapshot(None, &mut table.pending, cx);
                assert!(!table.pending);
                assert!(table.status.pending.is_none());
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn optimistic_status_clear_rolls_back_on_conflict(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        cx.update_window(handle, |_, w, cx| {
            let target = table.update(cx, |table, cx| {
                table.status.accept(accepted(Some("done"), 1), cx);
                let target = Target {
                    generation: table.status.generation,
                    column: Uuid::from_u128(500),
                    item,
                    revision: 1,
                };
                table.set_status(target, None, w, cx);
                target
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("status-{item}")).label(),
                Some("Status for Ink: Empty")
            );
            table.update(cx, |table, cx| {
                assert_eq!(
                    table.status.cell(item).unwrap().value.as_deref(),
                    Some("done")
                );
                table.status.request = None;
                table.finish_status_write(
                    target,
                    "Empty".into(),
                    Err(EditError::Conflict),
                    Some(Ok(accepted(Some("done"), 2))),
                    cx,
                );
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("status-{item}")).label(),
                Some("Status for Ink: Done")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn saving_status_keeps_table_geometry_without_status_copy(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        let other = Uuid::from_u128(61);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| table.status.accept(accepted(None, 1), cx));
            w.render_frame(cx);
            let before = w.find(format!("row-{item}")).bounds();
            let other_before = w.find(format!("row-{other}")).bounds();
            table.update(cx, |table, cx| {
                table.pending = true;
                table.status.begin_write(
                    Target {
                        generation: table.status.generation,
                        column: Uuid::from_u128(500),
                        item,
                        revision: 1,
                    },
                    &Some("done".into()),
                );
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(format!("row-{item}")).bounds(), before);
            assert_eq!(w.find(format!("row-{other}")).bounds(), other_before);
            // A routine save shows no status copy in any cell.
            assert_eq!(
                w.find(format!("status-{item}")).label(),
                Some("Status for Ink: Done")
            );
            assert_eq!(
                w.find(format!("status-{other}")).label(),
                Some("Status for Sketch: Empty")
            );
            assert!(w.try_find("status-notice").is_none());
            table.update(cx, |table, cx| {
                let target = Target {
                    generation: table.status.generation,
                    column: Uuid::from_u128(500),
                    item,
                    revision: 1,
                };
                table.finish_status_write(
                    target,
                    "Done".into(),
                    Ok(StatusCell {
                        item_id: item,
                        revision: 2,
                        value: Some("done".into()),
                    }),
                    None,
                    cx,
                );
            });
            w.render_frame(cx);
            assert_eq!(w.find(format!("row-{item}")).bounds(), before);
            assert_eq!(
                w.find(format!("status-{item}")).label(),
                Some("Status for Ink: Done")
            );
            assert!(!table.read(cx).pending);
            assert!(!table.read(cx).status.is_saving());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn stale_positive_picker_baseline_accepts_final_item_snapshot(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        let trigger = format!("status-{item}");
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(accepted(Some("working"), 3), cx)
            });
            w.render_frame(cx);
            w.click(trigger.clone(), cx);
            let target = table.read(cx).status.cells[&item].baseline.get().unwrap();
            assert_eq!(target.revision, 3);
            table.update(cx, |table, cx| {
                table.status.accept(accepted(Some("working"), 7), cx);
                cx.notify();
            });
            w.render_frame(cx);
            w.click("status-choice-done", cx);
            assert!(table.read(cx).status.is_saving());
            table.update(cx, |table, cx| {
                table.status.request = None;
                // The item accepted another edit after the picker opened. Its
                // final automatic effects can also differ from the chosen label.
                table.finish_status_write(
                    target,
                    "Done".into(),
                    Ok(StatusCell {
                        item_id: item,
                        revision: 9,
                        value: Some("stuck".into()),
                    }),
                    None,
                    cx,
                );
                table.status.accept(accepted(Some("working"), 7), cx);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(trigger.clone()).label(),
                Some("Status for Ink: Stuck")
            );
            assert_eq!(
                table.read(cx).status.accepted.as_ref().unwrap().cells[0].revision,
                9
            );
            assert!(table.read(cx).status.notice.is_none());
            assert!(!table.read(cx).pending);
            w.click(trigger.clone(), cx);
            assert_eq!(w.find("status-choice-stuck").focused(), Some(true));
            w.press("enter", cx);
            assert!(!table.read(cx).pending);
            assert!(table.read(cx).status.request.is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn status_refresh_reads_current_lifecycle_baselines_without_replacing_drafts(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        let other = Uuid::from_u128(61);
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,
             "items":[{"id":item,"revision":8,"title":"Ink revised"}]},
            {"id":"g-b","name":"Work","colour":"#443322","revision":1,"collapsed":false,
             "items":[{"id":other,"revision":4,"title":"Sketch"}]}
        ]))
        .unwrap();
        let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
        let original_rows = cx
            .update_window(handle, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.status.accept(accepted(Some("done"), 8), cx);
                    table.binding = session::Session::with_snapshot_for_tests(read);
                });
                w.render_frame(cx);
                w.click(format!("check-{item}"), cx);
                w.click("add-input-g-a", cx);
                w.input("Entry draft", cx);
                w.double_click(format!("item-{other}"), cx);
                w.press("secondary-a", cx);
                w.input("Name draft", cx);
                let rows = table
                    .read(cx)
                    .rows
                    .iter()
                    .map(|(id, row)| (*id, row.entity_id()))
                    .collect::<HashMap<_, _>>();
                table.update(cx, |table, cx| table.refresh_after_status(w, cx));
                assert!(table.read(cx).reconcile);
                assert!(table.read(cx).pending);
                rows
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let current = table
                .read(cx)
                .read
                .groups()
                .iter()
                .flat_map(|group| group.items())
                .find(|row| row.id == item)
                .unwrap();
            assert_eq!(current.revision, 8);
            assert_eq!(current.title, "Ink revised");
            assert_eq!(w.find("add-input-g-a").value(), Some("Entry draft"));
            assert_eq!(
                w.find(format!("edit-name-{other}")).value(),
                Some("Name draft")
            );
            assert_eq!(w.find(format!("check-{item}")).checked(), Some(true));
            assert!(
                table
                    .read(cx)
                    .rows
                    .iter()
                    .all(|(id, row)| original_rows[id] == row.entity_id())
            );
            assert!(!table.read(cx).reconcile);
            assert!(!table.read(cx).pending);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn failed_status_reread_and_board_reload_keep_review_until_explicit_recovery(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(accepted(Some("working"), 1), cx)
            });
            w.render_frame(cx);
            w.click(format!("check-{item}"), cx);
            w.click("add-input-g-a", cx);
            w.input("Retained entry", cx);
            w.click(format!("status-{item}"), cx);
            w.click("status-choice-done", cx);
            assert!(table.read(cx).status.is_saving());
        })
        .unwrap();
        // The existing unavailable transport fails the write, Status reread and
        // subsequent full board read through their ordinary asynchronous paths.
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).reconcile);
            assert!(table.read(cx).status.failed);
            assert!(!table.read(cx).pending);
            assert!(!table.read(cx).status.is_saving());
            assert_eq!(w.find("add-input-g-a").value(), Some("Retained entry"));
            assert_eq!(w.find(format!("check-{item}")).checked(), Some(true));
            assert_eq!(w.find("archive-selected").disabled(), Some(true));
            assert_eq!(w.find(format!("status-{item}")).disabled(), Some(true));
            assert!(w.find("status-notice").visible());
            assert!(
                table
                    .read(cx)
                    .status
                    .notice
                    .as_ref()
                    .unwrap()
                    .contains("before choosing Done again")
            );
            let groups = serde_json::from_value(serde_json::json!([
                {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,
                 "items":[{"id":item,"revision":2,"title":"Ink"}]},
                {"id":"g-b","name":"Work","colour":"#443322","revision":1,"collapsed":false,
                 "items":[{"id":Uuid::from_u128(61),"revision":1,"title":"Sketch"}]}
            ]))
            .unwrap();
            let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
            table.update(cx, |table, _| {
                table.binding = session::Session::with_snapshot_for_tests(read)
            });
            w.click("board-tools-menu", cx);
            let reload = w.find_by_label("Reload board").bounds().center();
            w.pointer_down(reload, MouseButton::Left, cx);
            w.pointer_up(reload, MouseButton::Left, cx);
            assert!(table.read(cx).pending);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert!(!table.read(cx).reconcile);
            assert!(!table.read(cx).pending);
            assert_eq!(table.read(cx).read.groups()[0].items()[0].revision, 2);
            assert_eq!(w.find("add-input-g-a").value(), Some("Retained entry"));
            assert_eq!(w.find(format!("check-{item}")).checked(), Some(true));
            // Production mount also requests this Status snapshot. Deliver that
            // reply here; headless tests suppress mount's network request.
            table.update(cx, |table, cx| {
                table.finish_status_read(table.status.generation, Ok(accepted(Some("done"), 2)), cx)
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("status-{item}")).label(),
                Some("Status for Ink: Done")
            );
            assert!(!table.read(cx).status.is_saving());
            assert!(!table.read(cx).status.failed);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn status_access_rejection_in_write_or_reread_does_not_refresh(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, _, cx| {
            table.update(cx, |table, cx| {
                for rejected_read in [false, true] {
                    table.status.accept(accepted(None, 1), cx);
                    let refresh = table.finish_status_write(
                        Target {
                            generation: table.status.generation,
                            column: Uuid::from_u128(500),
                            item: Uuid::from_u128(59),
                            revision: 1,
                        },
                        "Done".into(),
                        Err(if rejected_read {
                            EditError::Transport
                        } else {
                            EditError::PermissionDenied
                        }),
                        rejected_read.then_some(Err(EditError::PermissionDenied)),
                        cx,
                    );
                    assert!(!refresh);
                    assert!(table.status.failed);
                    assert!(table.request.is_none());
                }
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn readonly_status_and_failed_reads_cannot_open_picker(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, false, ["Ink", "Sketch"]);
        let trigger = format!("status-{}", Uuid::from_u128(59));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(accepted(Some("done"), 2), cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find(trigger.clone()).disabled(), Some(true));
            w.click(trigger.clone(), cx);
            assert!(w.try_find("status-clear").is_none());
            table.update(cx, |table, cx| {
                table.finish_status_read(table.status.generation, Err(EditError::Transport), cx);
            });
            w.render_frame(cx);
            assert!(w.find("reload-status").visible());
            assert_eq!(w.find(trigger.clone()).disabled(), Some(true));
            assert_eq!(
                table.read(cx).status.accepted.as_ref().unwrap().cells[0]
                    .value
                    .as_deref(),
                Some("done")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn status_read_generation_and_conflict_review_keep_entry_and_selection(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| table.status.accept(accepted(None, 1), cx));
            w.render_frame(cx);
            w.click(format!("check-{item}"), cx);
            w.click("add-input-g-a", cx);
            w.input("Retained entry", cx);
            table.update(cx, |table, cx| {
                let stale = table.status.generation;
                table.status.generation = Uuid::new_v4();
                table.finish_status_read(stale, Ok(accepted(Some("working"), 2)), cx);
                assert!(
                    table.status.accepted.as_ref().unwrap().cells[0]
                        .value
                        .is_none()
                );
                let target = Target {
                    generation: table.status.generation,
                    column: Uuid::from_u128(500),
                    item,
                    revision: 1,
                };
                table.pending = true;
                table.finish_status_write(
                    target,
                    "Done".into(),
                    Err(EditError::Conflict),
                    Some(Ok(accepted(Some("stuck"), 2))),
                    cx,
                );
                table.finish_status_read(
                    table.status.generation,
                    Ok(accepted(Some("stuck"), 2)),
                    cx,
                );
            });
            w.render_frame(cx);
            assert_eq!(w.find("add-input-g-a").value(), Some("Retained entry"));
            assert_eq!(w.find(format!("check-{item}")).checked(), Some(true));
            assert!(!table.read(cx).pending);
            assert!(!table.read(cx).status.failed);
            assert!(table.read(cx).status.request.is_none());
            assert_eq!(
                table.read(cx).status.accepted.as_ref().unwrap().cells[0]
                    .value
                    .as_deref(),
                Some("stuck")
            );
            assert!(
                table
                    .read(cx)
                    .status
                    .notice
                    .as_ref()
                    .unwrap()
                    .contains("choosing Done again")
            );
            w.click(format!("status-{item}"), cx);
            assert_eq!(w.find("status-choice-stuck").focused(), Some(true));
            w.press("escape", cx);
        })
        .unwrap();
    }
}
