//! Stock Kit dialog composition. Raw fields and reviewed baselines belong to this editor.
use super::*;
use boardcraft_mobile_edit_client::{BoardColumn, ColumnMapping};
use futures::{StreamExt, TryStreamExt};
use gpui_kit::{
    Hsla,
    base::StyledExt,
    component::{
        Colorize, IndexPath,
        button::{ButtonCustomVariant, ButtonVariants},
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        select::{Select, SelectEvent, SelectItem, SelectState},
    },
};

struct VisualSubitemEntry {
    owner: WeakEntity<Table>,
    parent: Uuid,
    _owner_events: Subscription,
}
impl Render for VisualSubitemEntry {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div().into_any_element();
        };
        let table = owner.read(cx);
        let Some(entry) = table.subitem_entries.get(&self.parent) else {
            return div().into_any_element();
        };
        let input = entry.input.clone();
        let notice = entry.notice;
        let pending = table.busy();
        let parent = self.parent;
        let submit = owner.downgrade();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                Input::new(&input)
                    .id("visual-subitem-name")
                    .aria_label("Subitem name")
                    .disabled(pending),
            )
            .child(super::status(notice))
            .child(
                Button::new("visual-subitem-add")
                    .label("Add subitem")
                    .primary()
                    .disabled(pending)
                    .on_click(move |_, w, cx| {
                        let _ = submit.update(cx, |table, cx| table.create_subitem(parent, w, cx));
                    }),
            )
            .into_any_element()
    }
}
impl Table {
    pub(super) fn open_visual_subitem_entry(
        &mut self,
        parent: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.entity();
        let Some(proposed) = self
            .subitem_entries
            .get(&parent)
            .map(|entry| entry.proposed)
        else {
            return;
        };
        let title = self.selection_records.get(&parent).map_or_else(
            || "Add subitem".to_owned(),
            |item| format!("Add subitem to {}", item.title),
        );
        let dialog = cx.new(|cx| {
            let events = cx.observe_in(&owner, w, move |_, owner, w, cx| {
                if owner
                    .read(cx)
                    .subitem_entries
                    .get(&parent)
                    .is_some_and(|entry| entry.proposed != proposed)
                {
                    w.close_dialog(cx);
                }
                cx.notify();
            });
            VisualSubitemEntry {
                owner: owner.downgrade(),
                parent,
                _owner_events: events,
            }
        });
        w.open_dialog(cx, move |shell, _, _| {
            shell.title(title.clone()).child(dialog.clone())
        });
    }
}

const GROUP_COLOURS: [&str; 12] = [
    "#579bfc", "#00c875", "#fdab3d", "#e2445c", "#a25ddc", "#ffcb00", "#0086c0", "#ff158a",
    "#9aadbd", "#784bd1", "#037f4c", "#c4c4c4",
];

#[derive(Clone)]
struct Destination {
    id: SharedString,
    name: SharedString,
}
impl SelectItem for Destination {
    type Value = SharedString;
    fn title(&self) -> SharedString {
        self.name.clone()
    }
    fn value(&self) -> &SharedString {
        &self.id
    }
}

fn group_choices(read: &MainTableRead) -> Vec<Destination> {
    read.groups()
        .iter()
        .map(|group| Destination {
            id: key(group.id()),
            name: key(group.name()),
        })
        .collect()
}

/// The reference keeps items with the deleted group unless a destination is
/// chosen; the empty id is that keep option.
fn delete_group_choices(read: &MainTableRead, deleting: &str) -> Vec<Destination> {
    let mut choices = vec![Destination {
        id: "".into(),
        name: "Keep with deleted group for recovery".into(),
    }];
    choices.extend(
        read.groups()
            .iter()
            .filter(|group| group.id() != deleting)
            .map(|group| Destination {
                id: key(group.id()),
                name: key(format!("Move to {}", group.name())),
            }),
    );
    choices
}

struct ColumnChoice {
    source: Uuid,
    name: SharedString,
    target: Entity<SelectState<Vec<Destination>>>,
}

struct BoardDestination {
    state: Entity<SelectState<Vec<Destination>>>,
    board: Uuid,
    source: Uuid,
    can_move: bool,
    columns: Vec<ColumnChoice>,
    loading: bool,
    failed: bool,
    request: Option<Task<()>>,
    _events: Subscription,
}

impl BoardDestination {
    fn is_cross_board(&self) -> bool {
        self.board != self.source
    }
}

#[derive(Clone)]
pub(super) enum Kind {
    Group(Option<String>),
    Move(Uuid),
    MoveSelection,
    DuplicateSelection,
    ConvertSelection,
    ArchiveSelection,
    DeleteSelection,
    /// Delete a group, keeping or moving its contained items.
    DeleteGroup(String),
    ArchiveRoot(Uuid),
}
impl Kind {
    fn is_batch(&self) -> bool {
        matches!(
            self,
            Self::MoveSelection
                | Self::DuplicateSelection
                | Self::ConvertSelection
                | Self::ArchiveSelection
                | Self::DeleteSelection
        )
    }

    fn needs_owner(&self) -> bool {
        matches!(
            self,
            Self::Group(_)
                | Self::DeleteGroup(_)
                | Self::ArchiveRoot(_)
                | Self::ArchiveSelection
                | Self::DeleteSelection
        )
    }

    fn is_group(&self) -> bool {
        matches!(self, Self::Group(_) | Self::DeleteGroup(_))
    }
}
#[derive(PartialEq)]
pub(super) enum Phase {
    Ready,
    Saving,
    Conflict,
    Reading,
    Reviewed,
    Uncertain,
}

struct Review {
    read: MainTableRead,
    selected_rows: Option<HashMap<Uuid, SavedItem>>,
}

impl Review {
    fn item(&self, id: Uuid) -> Option<&SavedItem> {
        if let Some(rows) = &self.selected_rows {
            return rows.get(&id);
        }
        self.read
            .groups()
            .iter()
            .flat_map(|g| g.items())
            .find(|row| row.id == id)
    }
}

pub(super) struct Editor {
    owner: WeakEntity<Table>,
    presentation: crate::UiPresentation,
    kind: Kind,
    id: String,
    group_revision: Option<i64>,
    board_revision: i64,
    items: Vec<(Uuid, i64)>,
    operation: Uuid,
    name: Entity<InputState>,
    colour: String,
    colour_picker: Entity<ColorPickerState>,
    target: Entity<SelectState<Vec<Destination>>>,
    destination: Option<BoardDestination>,
    convert_to_item: bool,
    names: Vec<String>,
    confirm_focus: FocusHandle,
    pub(super) phase: Phase,
    review: Option<Review>,
    pub(super) message: SharedString,
    _events: Subscription,
    _colour_events: Subscription,
    _target_events: Subscription,
}
impl Editor {
    fn command(&self, cx: &App) -> Option<TableCommand> {
        if self.phase != Phase::Ready {
            return None;
        }
        if matches!(self.kind, Kind::Group(_)) && self.name.read(cx).value().trim().is_empty() {
            return None;
        }
        Some(match &self.kind {
            Kind::Group(_) => TableCommand::GroupFields {
                id: self.id.clone(),
                revision: self.group_revision,
                board_revision: self.board_revision,
                name: self.name.read(cx).value().to_string(),
                colour: self.colour.clone(),
            },
            Kind::Move(id) => TableCommand::Move {
                id: *id,
                group: self.target.read(cx).selected_value()?.to_string(),
                revision: self.items.first()?.1,
            },
            Kind::MoveSelection
            | Kind::DuplicateSelection
            | Kind::ConvertSelection
            | Kind::ArchiveSelection
            | Kind::DeleteSelection => TableCommand::Selection {
                operation: self.operation,
                board_revision: self.board_revision,
                items: self.items.clone(),
                action: match self.kind {
                    Kind::MoveSelection => {
                        let group = self.target.read(cx).selected_value()?.to_string();
                        let destination = self.destination.as_ref()?;
                        if destination.loading || destination.failed {
                            return None;
                        }
                        if destination.is_cross_board() {
                            let mappings = destination
                                .columns
                                .iter()
                                .map(|column| ColumnMapping {
                                    source_column_id: column.source,
                                    target_column_id: column
                                        .target
                                        .read(cx)
                                        .selected_value()
                                        .and_then(|value| value.parse().ok()),
                                })
                                .collect();
                            SelectionAction::MoveToBoard {
                                board: destination.board,
                                group,
                                mappings,
                            }
                        } else {
                            SelectionAction::Move(group)
                        }
                    }
                    Kind::DuplicateSelection => SelectionAction::Duplicate,
                    Kind::ConvertSelection if self.convert_to_item => {
                        SelectionAction::ConvertToItem(
                            self.target.read(cx).selected_value()?.to_string(),
                        )
                    }
                    Kind::ConvertSelection => SelectionAction::ConvertToSubitem(
                        self.target.read(cx).selected_value()?.parse().ok()?,
                    ),
                    Kind::ArchiveSelection => SelectionAction::Archive,
                    _ => SelectionAction::Delete,
                },
            },
            Kind::ArchiveRoot(id) => TableCommand::Root {
                id: *id,
                operation: self.operation,
                board_revision: self.board_revision,
                revision: self.items.first()?.1,
                action: RootAction::Archive,
            },
            Kind::DeleteGroup(_) => {
                // The keep option is the empty id, which becomes null.
                let move_items_to_group_id = self
                    .target
                    .read(cx)
                    .selected_value()
                    .map(|value| value.to_string())
                    .filter(|value| !value.is_empty());
                TableCommand::Group {
                    id: self.id.clone(),
                    board_revision: self.board_revision,
                    restore: false,
                    delete: true,
                    move_items_to_group_id,
                }
            }
        })
    }

    fn chooses_group(&self) -> bool {
        matches!(self.kind, Kind::Move(_) | Kind::MoveSelection)
            || (matches!(self.kind, Kind::ConvertSelection) && self.convert_to_item)
    }

    fn select_board(&mut self, board: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let Some(destination) = &mut self.destination else {
            return;
        };
        if !destination.can_move || matches!(self.phase, Phase::Saving | Phase::Reading) {
            return;
        }
        if destination.board == board && !destination.failed {
            return;
        }
        destination.board = board;
        destination.columns.clear();
        destination.loading = destination.is_cross_board();
        destination.failed = false;
        destination.request = None;
        self.message = "".into();
        let snapshot = self.owner.read_with(cx, |table, _| {
            (table.binding.clone(), group_choices(&table.read))
        });
        let Ok((binding, groups)) = snapshot else {
            return;
        };
        let groups = if destination.loading {
            Vec::new()
        } else {
            groups
        };
        self.target.update(cx, |select, cx| {
            let first = (!groups.is_empty()).then(|| IndexPath::new(0));
            select.set_items(groups, w, cx);
            select.set_selected_index(first, w, cx);
        });
        if destination.loading {
            let source = destination.source;
            destination.request = Some(cx.spawn_in(w, async move |editor, cx| {
                let (source, target) = futures::join!(
                    binding.selection_columns(source),
                    session::table_structure(&binding, board, ""),
                );
                let result = source.and_then(|source| {
                    let (target, columns) = target?;
                    if !target.is_editable() {
                        return Err(EditError::PermissionDenied);
                    }
                    Ok((
                        group_choices(&target),
                        source.ok_or(EditError::Missing)?,
                        columns.ok_or(EditError::Missing)?,
                    ))
                });
                let _ = editor.update_in(cx, |editor, w, cx| {
                    let Some(destination) = &mut editor.destination else {
                        return;
                    };
                    if destination.board != board {
                        return;
                    }
                    destination.loading = false;
                    match result {
                        Ok((groups, source, target)) => {
                            editor.target.update(cx, |select, cx| {
                                let first = (!groups.is_empty()).then(|| IndexPath::new(0));
                                select.set_items(groups, w, cx);
                                select.set_selected_index(first, w, cx);
                            });
                            destination.columns = source
                                .columns
                                .iter()
                                .chain(&source.hidden_columns)
                                .map(|column| Self::column_choice(column, &target.columns, w, cx))
                                .collect();
                        }
                        Err(error) => {
                            destination.failed = true;
                            editor.message = crate::home::reason(&error).into();
                        }
                    }
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    fn column_choice(
        column: &BoardColumn,
        targets: &[BoardColumn],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> ColumnChoice {
        let mut choices = vec![Destination {
            id: "".into(),
            name: "Create equivalent new column".into(),
        }];
        choices.extend(
            targets
                .iter()
                .filter(|target| target.kind == column.kind)
                .map(|target| Destination {
                    id: key(target.id.to_string()),
                    name: key(&target.title),
                }),
        );
        ColumnChoice {
            source: column.id,
            name: key(&column.title),
            target: cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(0)), w, cx)),
        }
    }
    #[cfg(test)]
    pub(super) fn choose_delete_group_destination(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = SharedString::from(id);
        self.target
            .update(cx, |select, cx| select.set_selected_value(&value, w, cx));
        cx.notify();
    }

    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self.command(cx) else {
            return;
        };
        self.phase = Phase::Saving;
        self.message = "".into();
        cx.notify();
        let weak = cx.weak_entity();
        let _ = self
            .owner
            .update(cx, |t, cx| t.submit(command, Some(weak), w, cx));
    }
    fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Saving | Phase::Reading) {
            let _ = self.owner.update(cx, |t, cx| t.close_editor(w, cx));
        }
    }
    fn review_problem(&self, review: &Review, cx: &App) -> Option<&'static str> {
        let read = &review.read;
        if !read.is_editable() || (self.kind.needs_owner() && !read.is_manageable()) {
            return Some("Current access does not allow this change");
        }
        if self.items.iter().any(|(id, _)| review.item(*id).is_none()) {
            return Some("An original item is unavailable");
        }
        if self
            .destination
            .as_ref()
            .is_some_and(BoardDestination::is_cross_board)
            && !read.is_manageable()
        {
            return Some("An Owner can move items between boards.");
        }
        if self.chooses_group()
            && !self
                .destination
                .as_ref()
                .is_some_and(BoardDestination::is_cross_board)
            && !self
                .target
                .read(cx)
                .selected_value()
                .is_some_and(|id| read.groups().iter().any(|g| g.id() == id.as_ref()))
        {
            return Some("Destination unavailable");
        }
        let exists = read.groups().iter().any(|g| g.id() == self.id);
        match self.kind {
            Kind::Group(None) if exists => {
                Some("Proposed group already exists. Close and inspect the board.")
            }
            Kind::Group(Some(_)) | Kind::DeleteGroup(_) if !exists => Some("Group unavailable"),
            _ => None,
        }
    }
    fn adopt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_ref() else {
            return;
        };
        if self.review_problem(review, cx).is_some() {
            return;
        }
        let read = &review.read;
        for ((id, revision), name) in self.items.iter_mut().zip(&mut self.names) {
            if let Some(row) = review.item(*id) {
                *revision = row.revision;
                name.clone_from(&row.title);
            }
        }
        if matches!(self.kind, Kind::Group(Some(_))) {
            self.group_revision = read
                .groups()
                .iter()
                .find(|g| g.id() == self.id)
                .map(|g| g.revision());
        }
        if let Kind::DeleteGroup(id) = &self.kind {
            let choices = delete_group_choices(read, id);
            self.target.update(cx, |s, cx| s.set_items(choices, w, cx));
        } else if self.chooses_group()
            && !self
                .destination
                .as_ref()
                .is_some_and(BoardDestination::is_cross_board)
        {
            self.target
                .update(cx, |s, cx| s.set_items(group_choices(read), w, cx));
        }
        self.board_revision = read.revision();
        self.review = None;
        self.message = "Latest revisions adopted. Confirm separately to save.".into();
        self.phase = Phase::Ready;
        let _ = self.owner.update(cx, |t, cx| {
            t.reconcile = false;
            cx.notify();
        });
        cx.notify();
    }
}
impl Table {
    pub(crate) fn can_add_group(&self) -> bool {
        self.read.is_manageable() && !self.busy()
    }

    pub(crate) fn open_add_group(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_editor(Kind::Group(None), w, cx);
    }

    pub(super) fn close_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        w.close_dialog(cx);
        cx.notify();
    }
    pub(super) fn open_editor(&mut self, kind: Kind, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if !self.read.is_editable() || (kind.needs_owner() && !self.read.is_manageable()) {
            return;
        }
        let group = match &kind {
            Kind::Group(Some(id)) | Kind::DeleteGroup(id) => {
                self.read.groups().iter().find(|g| g.id() == id)
            }
            _ => None,
        };
        if matches!(&kind, Kind::Group(Some(_)) | Kind::DeleteGroup(_)) && group.is_none() {
            return;
        }
        let id = match &kind {
            Kind::DeleteGroup(id) => id.clone(),
            _ => group.map_or_else(
                || {
                    if matches!(kind, Kind::Group(None)) {
                        format!("g-{}", Uuid::new_v4())
                    } else {
                        String::new()
                    }
                },
                |g| g.id().into(),
            ),
        };
        let name = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(group.map_or("New group", |g| g.name()))
                .validate(|value, _| value.encode_utf16().count() <= 160)
        });
        let colour = group.map_or(GROUP_COLOURS[0], |g| g.colour()).to_owned();
        let shown_colour =
            Hsla::parse_hex(&colour).unwrap_or_else(|_| Hsla::parse_hex(GROUP_COLOURS[0]).unwrap());
        let colour_picker = cx.new(|cx| ColorPickerState::new(w, cx).default_value(shown_colour));
        let ids = match &kind {
            Kind::Move(id) | Kind::ArchiveRoot(id) => vec![*id],
            kind if kind.is_batch() => self.selection.clone(),
            _ => vec![],
        };
        let rows = if ids.is_empty() {
            Vec::new()
        } else {
            let loaded: HashMap<_, _> = self
                .read
                .groups()
                .iter()
                .flat_map(|group| group.items().iter().map(|item| (item.id, item)))
                .collect();
            ids.iter()
                .filter_map(|id| {
                    [self.selection_records.get(id), loaded.get(id).copied()]
                        .into_iter()
                        .flatten()
                        .max_by_key(|item| item.revision)
                })
                .collect()
        };
        if ids.len() != rows.len()
            || (rows.is_empty() && !matches!(kind, Kind::Group(_) | Kind::DeleteGroup(_)))
        {
            return;
        }
        let converting = matches!(kind, Kind::ConvertSelection);
        let convert_to_item = converting && rows.iter().all(|row| row.parent_item_id.is_some());
        let (choices, first) = if let Kind::DeleteGroup(deleting) = &kind {
            (
                delete_group_choices(&self.read, deleting),
                Some(IndexPath::new(0)),
            )
        } else if converting && !convert_to_item {
            let selected: HashSet<_> = ids.iter().copied().collect();
            let choices: Vec<_> = self
                .read
                .groups()
                .iter()
                .flat_map(|group| group.items())
                .filter(|item| item.parent_item_id.is_none() && !selected.contains(&item.id))
                .map(|item| Destination {
                    id: key(item.id.to_string()),
                    name: key(&item.title),
                })
                .collect();
            (choices, None)
        } else {
            let choices = group_choices(&self.read);
            let first = (!choices.is_empty()).then(|| IndexPath::new(0));
            (choices, first)
        };
        let target = cx.new(|cx| SelectState::new(choices, first, w, cx));
        let board_choices = matches!(kind, Kind::MoveSelection).then(|| {
            let mut choices: Vec<_> = self
                .selection_boards
                .iter()
                .map(|(id, name)| Destination {
                    id: key(id.to_string()),
                    name: key(name),
                })
                .collect();
            let id = key(self.board.to_string());
            let first = choices
                .iter()
                .position(|choice| choice.id == id)
                .unwrap_or_else(|| {
                    choices.push(Destination {
                        id,
                        name: key(&self.board_name),
                    });
                    choices.len() - 1
                });
            cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(first)), w, cx))
        });
        let items = rows.iter().map(|r| (r.id, r.revision)).collect();
        let names = if matches!(kind, Kind::DeleteGroup(_)) {
            group.map(|g| vec![g.name().to_owned()]).unwrap_or_default()
        } else {
            rows.iter().map(|r| r.title.clone()).collect()
        };
        let board_revision = self.read.revision();
        let owner = cx.weak_entity();
        let editor = cx.new(|cx| {
            let events = cx.subscribe_in(&name, w, |e: &mut Editor, _, event, w, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    e.save(w, cx);
                }
                cx.notify();
            });
            let colour_events =
                cx.subscribe_in(&colour_picker, w, |e: &mut Editor, _, event, _, cx| {
                    if let ColorPickerEvent::Change(Some(value)) = event
                        && !matches!(e.phase, Phase::Saving | Phase::Reading)
                    {
                        let rgb = gpui_kit::Rgba::from(*value);
                        e.colour = format!(
                            "#{:02x}{:02x}{:02x}",
                            (rgb.r * 255.).round() as u8,
                            (rgb.g * 255.).round() as u8,
                            (rgb.b * 255.).round() as u8,
                        );
                        cx.notify();
                    }
                });
            let target_events =
                cx.subscribe(&target, |_: &mut Editor, _, _: &SelectEvent<_>, cx| {
                    cx.notify();
                });
            let destination = board_choices.map(|state| {
                let events = cx.subscribe_in(&state, w, |editor: &mut Editor, _, event, w, cx| {
                    if let SelectEvent::Confirm(Some(id)) = event
                        && let Ok(board) = id.parse()
                    {
                        editor.select_board(board, w, cx);
                    }
                });
                BoardDestination {
                    state,
                    board: self.board,
                    source: self.board,
                    can_move: self.read.is_manageable(),
                    columns: Vec::new(),
                    loading: false,
                    failed: false,
                    request: None,
                    _events: events,
                }
            });
            Editor {
                owner,
                presentation: self.presentation,
                kind,
                id,
                group_revision: group.map(|g| g.revision()),
                board_revision,
                items,
                operation: Uuid::new_v4(),
                name: name.clone(),
                colour,
                colour_picker,
                target,
                destination,
                convert_to_item,
                names,
                confirm_focus: cx.focus_handle().tab_stop(true),
                phase: Phase::Ready,
                review: None,
                message: "".into(),
                _events: events,
                _colour_events: colour_events,
                _target_events: target_events,
            }
        });
        self.editor = Some(editor.clone());
        let weak = cx.weak_entity();
        let cancel = editor.downgrade();
        let initial = std::cell::Cell::new(true);
        w.open_dialog(cx, move |dialog, w, cx| {
            let weak = weak.clone();
            let cancel = cancel.clone();
            let d = editor.read(cx);
            let title = match d.kind {
                Kind::Group(None) => "Add group",
                Kind::Group(Some(_)) => "Edit group",
                Kind::Move(_) | Kind::MoveSelection => "Move selected items",
                Kind::DuplicateSelection => "Duplicate selected items",
                Kind::ConvertSelection if d.convert_to_item => "Convert to items",
                Kind::ConvertSelection => "Convert to subitems",
                Kind::ArchiveRoot(_) | Kind::ArchiveSelection => "Archive selected items?",
                Kind::DeleteSelection => "Delete selected items?",
                Kind::DeleteGroup(_) => "Delete this group?",
            };
            let group = matches!(d.kind, Kind::Group(_));
            let delete_group = matches!(d.kind, Kind::DeleteGroup(_));
            let pending = matches!(d.phase, Phase::Saving | Phase::Reading);
            let text_close = d.presentation.is_touch() || cfg!(target_os = "android");
            let centered = group || delete_group || (d.kind.is_batch() && !text_close);
            let wide = d
                .destination
                .as_ref()
                .is_some_and(BoardDestination::is_cross_board);
            let width = gpui_kit::px(if wide { 1180. } else { 560. })
                .min(w.viewport_size().width - gpui_kit::px(32.));
            let confirm = d.confirm_focus.clone();
            if initial.replace(false) {
                if group {
                    name.update(cx, |n, cx| {
                        let end = n.value().len();
                        n.set_selected_range(end..end, cx);
                        n.focus(w, cx);
                    });
                } else if matches!(d.kind, Kind::ConvertSelection) && !d.convert_to_item {
                    let focus = d.target.read(cx).focus_handle(cx);
                    focus.focus(w, cx);
                } else {
                    confirm.focus(w, cx);
                }
            }
            dialog
                .title(title)
                .when(centered, |dialog| dialog.w(width).centered())
                .close_button(!pending && (group || delete_group || !text_close))
                .overlay_closable(false)
                .keyboard(false)
                .child(editor.clone())
                .on_close(move |_, _, cx| {
                    let _ = weak.update(cx, |t, cx| {
                        t.editor = None;
                        cx.notify();
                    });
                })
                .on_cancel(move |_, w, cx| {
                    let _ = cancel.update(cx, |e, cx| e.cancel(w, cx));
                    false
                })
        });
        cx.notify();
    }
    fn review_editor(
        &mut self,
        editor: WeakEntity<Editor>,
        group: bool,
        selected_items: Option<Vec<Uuid>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending {
            return;
        }
        self.pending = true;
        let query = self.accepted_table_query.clone();
        let selected_items = selected_items.or_else(|| {
            (query.is_some() && !group).then(|| {
                editor
                    .read_with(cx, |editor, _| {
                        editor.items.iter().map(|(id, _)| *id).collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
        });
        let windowed = (query.is_some() || group || selected_items.is_some())
            && self.read.is_structure()
            && self.view_filters == ViewFilters::default();
        let search = self.window_search().to_owned();
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |t, cx| {
            let result = async {
                if !windowed {
                    let read = session::table(&binding, board, &executor).await?;
                    return Ok((
                        Review {
                            read,
                            selected_rows: None,
                        },
                        None,
                    ));
                }
                let (read, columns) = if let Some(query) = &query {
                    session::read_table_structure(&binding, board, query).await?
                } else {
                    row_windows::refresh_structure(&binding, board, &search).await?
                };
                let Some(ids) = selected_items else {
                    return Ok((
                        Review {
                            read,
                            selected_rows: None,
                        },
                        columns,
                    ));
                };
                let binding = &binding;
                let selected_rows = futures::stream::iter(ids)
                    .map(|id| async move {
                        match session::table_item(binding, board, id).await {
                            Ok(row) => Ok(Some((id, row))),
                            Err(EditError::Missing) => Ok(None),
                            Err(error) => Err(error),
                        }
                    })
                    .buffer_unordered(8)
                    .try_filter_map(|row| async { Ok(row) })
                    .try_collect()
                    .await?;
                let (latest, columns) = if let Some(query) = &query {
                    session::read_table_structure(binding, board, query).await?
                } else {
                    row_windows::refresh_structure(binding, board, &search).await?
                };
                if (
                    latest.revision(),
                    latest.view_revision(),
                    latest.search_revision(),
                ) != (
                    read.revision(),
                    read.view_revision(),
                    read.search_revision(),
                ) {
                    return Err(EditError::Conflict);
                }
                Ok((
                    Review {
                        read: latest,
                        selected_rows: Some(selected_rows),
                    },
                    columns,
                ))
            }
            .await;
            let _ = t.update_in(cx, |t, w, cx| {
                t.pending = false;
                match result {
                    Ok((review, columns)) => {
                        let retained_selection = review.selected_rows.as_ref().and_then(|rows| {
                            review.read.is_editable().then(|| {
                                t.selection.retain(|id| rows.contains_key(id));
                                let records = t
                                    .selection
                                    .iter()
                                    .map(|id| (*id, rows[id].clone()))
                                    .collect();
                                let anchor = t.anchor.take().filter(|id| rows.contains_key(id));
                                (std::mem::take(&mut t.selection), records, anchor)
                            })
                        });
                        let accepted = review.read.clone();
                        if query.is_none() {
                            t.read = accepted.clone();
                        }
                        let _ = editor.update(cx, move |e, cx| {
                            let read = &review.read;
                            let mut summary = vec![format!("Board revision {}", read.revision())];
                            if e.kind.is_group() {
                                for group in read
                                    .groups()
                                    .iter()
                                    .filter(|g| e.group_revision.is_none() || g.id() == e.id)
                                {
                                    summary.push(format!(
                                        "{}: {} / {} revision {}",
                                        group.id(),
                                        group.name(),
                                        group.colour(),
                                        group.revision()
                                    ));
                                }
                            }
                            for ((id, _), name) in e.items.iter().zip(&e.names) {
                                let current = review.item(*id);
                                summary.push(if e.kind.is_batch() {
                                    current.map_or_else(
                                        || format!("{name}: unavailable"),
                                        |r| format!("{} revision {}", r.title, r.revision),
                                    )
                                } else {
                                    current.map_or_else(
                                        || format!("{id}: unavailable"),
                                        |r| format!("{id}: {} revision {}", r.title, r.revision),
                                    )
                                });
                            }
                            if let Some(problem) = e.review_problem(&review, cx) {
                                summary.push(problem.to_owned());
                            }
                            e.message = summary.join(" · ").into();
                            e.review = Some(review);
                            e.phase = Phase::Reviewed;
                            cx.notify();
                        });
                        if let Some(query) = &query {
                            if let Some(columns) = columns {
                                t.accept_table_view(accepted, columns, None, query, w, cx);
                            }
                        } else {
                            t.mount_snapshot(columns.map(|columns| (columns, None)), None, w, cx);
                        }
                        if let Some((selection, records, anchor)) = retained_selection {
                            t.selection = selection;
                            t.selection_records = records;
                            t.anchor = anchor;
                        }
                        t.reconcile = false;
                    }
                    Err(e) => {
                        if matches!(e, EditError::PermissionDenied | EditError::Missing) {
                            cx.emit(AccessLost(e.clone()));
                        }
                        t.report(&e, cx);
                        let _ = editor.update(cx, |e, cx| {
                            e.message = t.message.into();
                            e.phase = Phase::Conflict;
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
impl Render for Editor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = matches!(self.phase, Phase::Saving | Phase::Reading);
        let touch = self.presentation.is_touch();
        let group = matches!(self.kind, Kind::Group(_));
        let delete_group = matches!(self.kind, Kind::DeleteGroup(_));
        let move_selection = matches!(self.kind, Kind::MoveSelection);
        let batch = self.kind.is_batch();
        let mut body = div()
            .id("board-editor-body")
            .flex()
            .flex_col()
            .gap_3()
            .when(batch, |body| {
                body.max_h(
                    (w.viewport_size().height - gpui_kit::px(if touch { 220. } else { 152. }))
                        .max(gpui_kit::px(80.)),
                )
                .overflow_y_scroll()
            });
        if batch && !self.message.is_empty() && !pending {
            body = body.child(
                div()
                    .id("selection-dialog-error")
                    .role(if self.phase == Phase::Reviewed {
                        Role::Status
                    } else {
                        Role::Alert
                    })
                    .aria_label(self.message.clone())
                    .test_support()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .p_2()
                    .child(self.message.clone()),
            );
        }
        if group {
            let current = self.colour_picker.read(cx).value();
            let palette = div()
                .flex()
                .flex_wrap()
                .gap(gpui_kit::rems(0.5625))
                .children(GROUP_COLOURS.into_iter().map(|colour| {
                    let fill = Hsla::parse_hex(colour).unwrap();
                    let selected = self.colour.eq_ignore_ascii_case(colour);
                    Button::new(key(format!("group-use-colour-{colour}")))
                        .accessibility_label(format!("Use colour {colour}"))
                        .toggled(selected)
                        .disabled(pending)
                        .size(gpui_kit::rems(1.625))
                        .min_w(gpui_kit::rems(1.625))
                        .p_0()
                        .rounded_full()
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .color(fill)
                                .hover(fill.darken(0.08))
                                .active(fill.darken(0.15)),
                        )
                        .bg(fill)
                        .when(selected, |button| {
                            button.border_2().border_color(cx.theme().foreground)
                        })
                        .on_click(cx.listener(move |e, _, w, cx| {
                            e.colour = colour.into();
                            e.colour_picker
                                .update(cx, |picker, cx| picker.set_value(fill, w, cx));
                            cx.notify();
                        }))
                }));
            body = body
                .child("Group name")
                .child(
                    Input::new(&self.name)
                        .id("group-name")
                        .aria_label("Group name")
                        .disabled(pending),
                )
                .child("Group colour")
                .when_else(
                    pending,
                    |body| {
                        body.child(
                            Button::new("group-colour-pending")
                                .accessibility_label("Group colour")
                                .disabled(true)
                                .when_some(current, |button, colour| button.bg(colour)),
                        )
                    },
                    |body| {
                        body.child(
                            ColorPicker::new(&self.colour_picker)
                                .accessibility_label("Group colour"),
                        )
                    },
                )
                .child(palette);
        }
        if delete_group {
            let name = self.names.first().cloned().unwrap_or_default();
            let description = format!(
                "{name} will be hidden. Its items stay with the group unless you choose a destination below. Restore it from Archived & deleted content."
            );
            body = body
                .child(
                    div()
                        .id("delete-group-description")
                        .role(Role::Status)
                        .aria_label(description)
                        .test_support()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(div().font_semibold().child(name))
                                .child(
                                    "will be hidden. Its items stay with the group unless you choose a destination below.",
                                ),
                        )
                        .child("Restore it from Archived & deleted content."),
                )
                .child("Contained items")
                .child(
                    Select::new(&self.target)
                        .id("delete-group-destination")
                        .accessibility_label("Contained items")
                        .disabled(pending),
                );
        }
        if !self.items.is_empty() {
            let count = self.items.len();
            // The reference groups every batch action behind this same summary
            // and keeps the names as compact chips rather than revision rows.
            let summary = format!(
                "{count} selected item{}. Any subitems move with their parent.",
                if count == 1 { "" } else { "s" }
            );
            body = body
                .child(
                    div()
                        .id("batch-summary")
                        .role(Role::Status)
                        .aria_label(summary.clone())
                        .test_support()
                        .child(summary),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(gpui_kit::px(6.))
                        .children(self.names.iter().take(6).map(|name| {
                            div()
                                .max_w_full()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().group_box)
                                .text_xs()
                                .child(name.clone())
                        }))
                        .when(count > 6, |chips| {
                            chips.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .bg(cx.theme().group_box)
                                    .text_xs()
                                    .child(format!("and {} more", count - 6)),
                            )
                        }),
                );
        }
        if let Some(destination) = &self.destination {
            body = body
                .child("Destination board")
                .child(
                    Select::new(&destination.state)
                        .id("move-destination-board")
                        .accessibility_label("Destination board")
                        .disabled(pending || !destination.can_move),
                )
                .when(!destination.can_move, |body| {
                    body.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("An Owner can move items between boards."),
                    )
                });
        } else if matches!(self.kind, Kind::Move(_)) {
            body = body.child("Destination board").child(
                Button::new("current-board")
                    .label("Current board")
                    .disabled(true),
            );
        }
        if self.chooses_group() {
            let loading = self
                .destination
                .as_ref()
                .is_some_and(|destination| destination.loading);
            body = body.child("Destination group").child(
                Select::new(&self.target)
                    .when(move_selection, |select| select.id("move-destination-group"))
                    .when(matches!(self.kind, Kind::ConvertSelection), |select| {
                        select.id("convert-destination-group")
                    })
                    .accessibility_label("Destination group")
                    .disabled(pending || loading),
            );
        }
        if matches!(self.kind, Kind::ConvertSelection) && !self.convert_to_item {
            body = body.child("Parent item")
                .child(Select::new(&self.target)
                    .id("convert-parent-item")
                    .placeholder("Choose a parent item")
                    .accessibility_label("Parent item")
                    .disabled(pending))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child("Choose from loaded items. Load more items on the board if the intended parent is not shown. One subitem level is supported."));
        }
        if matches!(self.kind, Kind::DuplicateSelection) {
            const NOTE: &str = "The copies include column values and subitems. Updates and files stay on the original items. Duplication does not replay automations.";
            body = body.child(
                div()
                    .id("batch-duplicate-note")
                    .role(Role::Status)
                    .aria_label(NOTE)
                    .test_support()
                    .child(NOTE),
            );
        }
        if matches!(
            self.kind,
            Kind::ArchiveRoot(_) | Kind::ArchiveSelection | Kind::DeleteSelection
        ) {
            body = body.child(
                div()
                    .id("batch-restore-note")
                    .role(Role::Status)
                    .aria_label("These items and their subitems will be hidden. Restore them from Archived & deleted content on this board.")
                    .test_support()
                    .child("These items and their subitems will be hidden. Restore them from Archived & deleted content on this board."),
            );
        }
        if let Some(destination) = self
            .destination
            .as_ref()
            .filter(|destination| destination.is_cross_board())
        {
            if destination.loading {
                body = body.child(status("Loading destination…"));
            } else if destination.failed {
                let board = destination.board;
                body = body.child(
                    Button::new("retry-destination-board")
                        .label("Retry destination")
                        .on_click(
                            cx.listener(move |editor, _, w, cx| editor.select_board(board, w, cx)),
                        ),
                );
            } else {
                body = body.child(
                    div().id("preserve-column-values")
                        .role(Role::Heading)
                        .aria_label("Preserve column values")
                        .test_support()
                        .text_lg()
                        .font_semibold()
                        .child("Preserve column values"),
                ).child("Each source column can become an equivalent new column, or map to a compatible destination column. Existing destination values are preserved.")
                    .children(destination.columns.iter().map(|column| {
                        div().flex().flex_col().gap_1()
                            .child(column.name.clone())
                            .child(Select::new(&column.target)
                                .id(key(format!("move-column-{}", column.source)))
                                .accessibility_label(column.name.clone())
                                .disabled(pending))
                    }))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground)
                        .child("The server validates label compatibility before moving anything. A rejected mapping leaves the source items intact."));
            }
        }
        if !batch
            && ((!group && !delete_group && !move_selection)
                || (!self.message.is_empty() && self.phase != Phase::Saving))
        {
            body = body.child(status(self.message.clone()));
        }
        if matches!(
            self.phase,
            Phase::Conflict | Phase::Uncertain | Phase::Reviewed
        ) || (batch
            && self.phase == Phase::Ready
            && !self.message.is_empty()
            && !self
                .destination
                .as_ref()
                .is_some_and(|destination| destination.failed))
        {
            body = body.child(
                Button::new("review")
                    .label(if batch {
                        "Review latest items"
                    } else {
                        "Review latest board"
                    })
                    .on_click(cx.listener(|e, _, w, cx| {
                        e.phase = Phase::Reading;
                        let group = e.kind.is_group();
                        let selected_items = e
                            .kind
                            .is_batch()
                            .then(|| e.items.iter().map(|(id, _)| *id).collect());
                        let weak = cx.weak_entity();
                        let _ = e.owner.update(cx, |t, cx| {
                            t.review_editor(weak, group, selected_items, w, cx)
                        });
                    })),
            );
        }
        if self.phase == Phase::Reviewed {
            body = body.child(
                Button::new("adopt")
                    .label(if batch {
                        "Use these revisions and keep my choices"
                    } else {
                        "Keep my choices and use these revisions"
                    })
                    .disabled(
                        !self
                            .review
                            .as_ref()
                            .is_some_and(|r| self.review_problem(r, cx).is_none()),
                    )
                    .on_click(cx.listener(|e, _, w, cx| e.adopt(w, cx))),
            );
        }
        let label = match self.kind {
            Kind::Group(_) => "Save group",
            Kind::DeleteGroup(_) => "Delete group",
            Kind::Move(_) => {
                if pending {
                    "Saving…"
                } else {
                    "Confirm move"
                }
            }
            Kind::MoveSelection
            | Kind::DuplicateSelection
            | Kind::ConvertSelection
            | Kind::ArchiveSelection
            | Kind::DeleteSelection
            | Kind::ArchiveRoot(_) => {
                if pending {
                    "Saving…"
                } else {
                    "Confirm"
                }
            }
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .capture_key_down(cx.listener(|e, event: &gpui_kit::KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" {
                    if e.colour_picker.read(cx).is_open() {
                        e.colour_picker
                            .update(cx, |picker, cx| picker.set_open(false, cx));
                    } else {
                        e.cancel(w, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .child(body)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(group || delete_group || batch, |row| row.justify_end())
                    .child(
                        Button::new("cancel")
                            .label("Cancel")
                            .when(group || delete_group || batch, |button| button.ghost())
                            .when(touch, |button| button.large().min_h(gpui_kit::rems(2.75)))
                            .disabled(pending)
                            .on_click(cx.listener(|e, _, w, cx| e.cancel(w, cx))),
                    )
                    .child(
                        Button::new("confirm")
                            .track_focus(&self.confirm_focus)
                            .label(label)
                            .primary()
                            .when(touch, |button| button.large().min_h(gpui_kit::rems(2.75)))
                            .disabled(pending || self.command(cx).is_none())
                            .on_click(cx.listener(|e, _, w, cx| e.save(w, cx))),
                    ),
            )
    }
}
