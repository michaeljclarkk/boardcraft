//! Shared archive and trash dialog for the selected board.
use super::*;
use boardcraft_mobile_edit_client::{
    ArchivedGroup, ArchivedItem, ColumnKind, ColumnState, RecoveryColumn, RecoveryRequest,
    SetColumnState,
};
use gpui_kit::{
    AnyElement, FontWeight, ListSizingBehavior, Pixels, Size, Window,
    base::StyledExt as _,
    component::{Selectable, VirtualListScrollHandle, scroll::Scrollbar, v_virtual_list},
    px, rems, size,
};

const TITLE: &str = "Archived & deleted content";
const PAGE_SIZE: i32 = 100;

#[derive(Clone, PartialEq, Eq)]
enum Restore {
    Item {
        id: Uuid,
        revision: i64,
        deleted: bool,
    },
    Group(String),
    Column(Uuid),
}

pub(super) struct RecoveryDialog {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    touch: bool,
    search: Entity<InputState>,
    target: Option<Uuid>,
    query: RecoveryRequest,
    page: Option<ArchiveRead>,
    group_pages: Vec<ArchiveRead>,
    generation: u64,
    loading: bool,
    read_error: Option<EditError>,
    restore_error: Option<EditError>,
    restoring: Option<Restore>,
    debounce: Option<Task<()>>,
    request: Option<Task<()>>,
    scroll: VirtualListScrollHandle,
    _search: Subscription,
}

impl Table {
    pub(crate) fn open_archived_content(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_archived_item(None, w, cx);
    }

    pub(crate) fn open_archived_item(
        &mut self,
        item: Option<Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending || self.reconcile || self.editor.is_some() || self.recovery.is_some() {
            return;
        }
        let owner = cx.weak_entity();
        let dialog = cx.new(|cx| {
            RecoveryDialog::new(
                owner.clone(),
                self.binding.clone(),
                self.board,
                self.presentation.is_touch(),
                w,
                cx,
            )
        });
        self.recovery = Some(dialog.clone());
        dialog.update(cx, |dialog, cx| {
            dialog.target = item;
            dialog.load(None, w, cx);
        });
        let touch = self.presentation.is_touch();
        let initial = std::cell::Cell::new(!touch);
        w.open_dialog(cx, move |shell, w, cx| {
            if initial.replace(false) {
                let input = dialog.read(cx).search.clone();
                input.update(cx, |input, cx| input.focus(w, cx));
            }
            let owner = owner.clone();
            let shell = if touch {
                // Keep the search field stationary when results shrink to zero.
                shell.margin_top(w.rem_size() * 2.5)
            } else {
                shell.centered()
            };
            shell
                .title(TITLE)
                .width(w.rem_size() * 35.)
                .child(dialog.clone())
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |table, cx| {
                        table.recovery = None;
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }
}

impl RecoveryDialog {
    fn new(
        owner: WeakEntity<Table>,
        binding: session::Session,
        board: Uuid,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Search items or source IDs")
                .validate(|value, _| value.encode_utf16().count() <= 240)
        });
        let search_events = cx.subscribe_in(&search, w, |dialog, _, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::Change) {
                dialog.queue_search(w, cx);
            }
        });
        Self {
            owner,
            binding,
            board,
            touch,
            search,
            target: None,
            query: RecoveryRequest::default(),
            page: None,
            group_pages: Vec::new(),
            generation: 0,
            loading: false,
            read_error: None,
            restore_error: None,
            restoring: None,
            debounce: None,
            request: None,
            scroll: VirtualListScrollHandle::new(),
            _search: search_events,
        }
    }

    fn queue_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.debounce = Some(cx.spawn_in(w, async move |dialog, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = dialog.update_in(cx, |dialog, w, cx| {
                let query = dialog.search.read(cx).value().trim().to_owned();
                if query != dialog.query.search {
                    dialog.target = None;
                    dialog.query.search = query;
                    dialog.query.item_offset = 0;
                    dialog.load(None, w, cx);
                }
            });
        }));
    }

    fn load(&mut self, cursor: Option<(i64, i64)>, w: &mut Window, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let mut request = self.query.clone();
        if let Some(target) = self.target {
            request.search = target.to_string();
        }
        request.group_cursor = cursor;
        self.loading = true;
        self.read_error = None;
        self.restore_error = None;
        if cursor.is_none() {
            // A new query replaces the visible inventory; only a group
            // continuation appends to the current one.
            self.page = None;
            self.group_pages.clear();
        }
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |dialog, cx| {
            let result = session::recovery(&binding, board, request, &executor).await;
            let _ = dialog.update(cx, |dialog, cx| {
                if dialog.generation != generation {
                    return;
                }
                dialog.loading = false;
                match result {
                    Ok(page)
                        if dialog.owner.upgrade().is_some_and(|table| {
                            table.read(cx).read.revision() > page.revision()
                        }) =>
                    {
                        dialog.read_error = Some(EditError::Conflict);
                    }
                    Ok(page) if cursor.is_none() => {
                        dialog.page = Some(page);
                        dialog.group_pages.clear();
                    }
                    Ok(page) => dialog.group_pages.push(page),
                    Err(error) => dialog.read_error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn restore(&mut self, target: Restore, w: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.restoring.is_some() || self.read_error.is_some() {
            return;
        }
        let Some(page) = &self.page else {
            return;
        };
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let table = owner.read(cx);
        if table.pending
            || table.text_pending(cx)
            || table.rows.values().any(|row| row.read(cx).has_request())
        {
            return;
        }
        let board_revision = page.revision();
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        let table = self.owner.clone();
        self.restoring = Some(target.clone());
        self.restore_error = None;
        let task = cx.spawn_in(w, async move |dialog, cx| {
            let result = match target {
                Restore::Item {
                    id,
                    revision,
                    deleted,
                } => {
                    session::command(
                        &binding,
                        board,
                        &TableCommand::Root {
                            id,
                            revision,
                            board_revision,
                            operation: Uuid::new_v4(),
                            action: if deleted {
                                RootAction::RestoreDeleted
                            } else {
                                RootAction::Restore
                            },
                        },
                        &executor,
                    )
                    .await
                }
                Restore::Group(id) => {
                    session::command(
                        &binding,
                        board,
                        &TableCommand::Group {
                            id,
                            board_revision,
                            restore: true,
                            delete: false,
                            move_items_to_group_id: None,
                        },
                        &executor,
                    )
                    .await
                }
                Restore::Column(id) => session::set_column_state(
                    &binding,
                    board,
                    id,
                    &SetColumnState {
                        board_revision,
                        state: ColumnState::Active,
                    },
                    &executor,
                )
                .await
                .map(|_| ()),
            };
            let _ = table.update_in(cx, |table, w, cx| {
                table.pending = false;
                if result.is_ok() {
                    table.undo_group = None;
                    table.reconcile = true;
                    table.reload(w, cx);
                }
                if let Err(error @ EditError::SessionRejected) = &result {
                    cx.emit(AccessLost(*error));
                }
                cx.notify();
            });
            let _ = dialog.update_in(cx, |dialog, w, cx| {
                dialog.restoring = None;
                match result {
                    Ok(()) => {
                        dialog.query.item_offset = 0;
                        dialog.load(None, w, cx);
                    }
                    Err(error) => dialog.restore_error = Some(error),
                }
                cx.notify();
            });
        });
        owner.update(cx, |owner, cx| {
            // The board owns the write so closing the dialog leaves a committed restore visible.
            owner.pending = true;
            owner.saves.retain(|task| !task.is_ready());
            owner.saves.push(task);
            cx.notify();
        });
        cx.notify();
    }
}

fn column_state_label(state: i32) -> &'static str {
    if state == 1 { "archived" } else { "deleted" }
}

fn item_metadata(item: &ArchivedItem) -> String {
    let parent = item
        .parent_name()
        .map(|parent| format!("Subitem of {parent} · "))
        .unwrap_or_default();
    let source = item
        .source_id()
        .map(|source| format!(" · Monday ID {source}"))
        .unwrap_or_default();
    format!("{parent}{}{source}", item.group_name())
}

fn recovery_row(
    title: &str,
    metadata: String,
    reason: Option<&str>,
    action: Button,
    cx: &App,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().font_semibold().child(title.to_owned()))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(metadata),
                )
                .when_some(reason, |row, reason| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(reason.to_owned()),
                    )
                }),
        )
        .child(action.flex_shrink_0())
}

#[derive(Clone, Copy)]
enum RecoveryRow {
    Intro,
    EmptyGroups,
    Group(usize),
    Column(usize),
    MoreGroups,
    Heading,
    TargetNotice,
    Filters,
    Error,
    Reload,
    Loading,
    Count,
    Item(usize),
    EmptyItems,
    Pager,
}

const RECOVERY_GAP: f32 = 12.;

fn recovery_line_height(font_size: f32) -> f32 {
    (font_size * std::f32::consts::GOLDEN_RATIO).round()
}

fn recovery_text_lines(
    window: &Window,
    text: &str,
    font_size: f32,
    weight: FontWeight,
    width: f32,
    clamp: Option<usize>,
) -> usize {
    if text.is_empty() {
        return 1;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            Some(px(width.max(1.))),
            clamp,
        )
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.wrap_boundaries.len() + 1)
                .sum::<usize>()
                .max(1)
        })
        .unwrap_or(1)
}

fn recovery_text_width(window: &Window, text: &str, font_size: f32, weight: FontWeight) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    f32::from(
        window
            .text_system()
            .shape_line(
                SharedString::from(text.to_owned()),
                px(font_size),
                &[run],
                None,
            )
            .width,
    )
}

fn recovery_flow_height(items: &[(f32, f32)], width: f32, gap: f32) -> f32 {
    let mut lines: Vec<f32> = Vec::new();
    let mut current_width = 0f32;
    let mut current_height = 0f32;
    let mut has_item = false;
    for (item_width, item_height) in items {
        if has_item && current_width + gap + item_width > width {
            lines.push(current_height);
            current_width = *item_width;
            current_height = *item_height;
        } else {
            if has_item {
                current_width += gap;
            }
            current_width += item_width;
            current_height = current_height.max(*item_height);
        }
        has_item = true;
    }
    if has_item {
        lines.push(current_height);
    }
    lines.iter().sum::<f32>() + gap * lines.len().saturating_sub(1) as f32
}

fn recovery_row_height(
    window: &Window,
    inner_width: f32,
    title: &str,
    metadata: &str,
    reason: Option<&str>,
    action_label: &str,
) -> f32 {
    let gap = 12.;
    let button_width = 20. + recovery_text_width(window, action_label, 14., FontWeight::NORMAL);
    let column_width = (inner_width - button_width - gap).max(20.);
    let mut left = recovery_text_lines(window, title, 14., FontWeight::SEMIBOLD, column_width, None)
        as f32
        * recovery_line_height(14.);
    left += 4.
        + recovery_text_lines(
            window,
            metadata,
            12.,
            FontWeight::NORMAL,
            column_width,
            None,
        ) as f32
            * recovery_line_height(12.);
    if let Some(reason) = reason {
        left += 4.
            + recovery_text_lines(window, reason, 12., FontWeight::NORMAL, column_width, None)
                as f32
                * recovery_line_height(12.);
    }
    left.max(32.) + 16. + 1.
}

fn recovery_column_kind(column: &RecoveryColumn) -> String {
    serde_json::from_value::<ColumnKind>(serde_json::Value::String(column.kind.clone()))
        .map_or_else(
            |_| column.kind.clone(),
            |kind| super::columns::kind_name(kind).to_owned(),
        )
}

impl RecoveryDialog {
    fn recovery_error_message(&self) -> Option<String> {
        let error = self.read_error.as_ref().or(self.restore_error.as_ref())?;
        Some(match (self.read_error.is_some(), error) {
            (_, EditError::Conflict) => {
                "The board changed. Reload the recovery list and try again.".into()
            }
            (true, error) => format!(
                "Could not load the recovery list. {}",
                crate::home::reason(error)
            ),
            (false, error) => format!(
                "Could not restore this entry. {}",
                crate::home::reason(error)
            ),
        })
    }

    fn recovery_caption(&self, page: &ArchiveRead, deleted: bool) -> String {
        let state = if deleted { "deleted" } else { "archived" };
        let count = page.total();
        let noun = if count == 1 { "item" } else { "items" };
        let mut caption = format!("{count} {state} {noun}");
        if !page.items().is_empty() {
            let offset = page.item_offset();
            caption.push_str(&format!(
                " · {}–{}",
                offset + 1,
                offset + page.items().len() as i32
            ));
        }
        caption
    }

    fn recovery_action_label(&self, restoring: Restore) -> &'static str {
        if self.restoring.as_ref() == Some(&restoring) {
            "Restoring…"
        } else {
            "Restore"
        }
    }

    fn recovery_item_label(&self, item: &ArchivedItem, deleted: bool) -> &'static str {
        let target = Restore::Item {
            id: item.id(),
            revision: item.revision(),
            deleted,
        };
        if self.restoring.as_ref() == Some(&target) {
            "Restoring…"
        } else if item.parent_name().is_some() {
            "Restore subitem"
        } else {
            "Restore item"
        }
    }

    fn render_recovery_row(&self, row: RecoveryRow, cx: &Context<Self>) -> AnyElement {
        let busy = self.restoring.is_some();
        let blocked = self.loading || self.read_error.is_some() || busy;
        let deleted = self.query.trash;
        match row {
            RecoveryRow::Intro => div()
                .child("Restored groups include their retained items. Restored columns include their retained values. Review affected automations before enabling them again.")
                .into_any_element(),
            RecoveryRow::EmptyGroups => div()
                .text_color(cx.theme().muted_foreground)
                .child("No archived or deleted groups or columns.")
                .into_any_element(),
            RecoveryRow::Group(ordinal) => {
                let Some(page) = &self.page else {
                    return div().into_any_element();
                };
                let groups: Vec<&ArchivedGroup> = std::iter::once(page)
                    .chain(&self.group_pages)
                    .flat_map(ArchiveRead::groups)
                    .collect();
                let Some(group) = groups.get(ordinal) else {
                    return div().into_any_element();
                };
                let manageable = page.is_manageable();
                let action = Restore::Group(group.id().to_owned());
                let label = self.recovery_action_label(action.clone());
                let button = Button::new(key(format!("restore-group-{}", group.id())))
                    .label(label)
                    .disabled(!manageable || blocked)
                    .on_click(
                        cx.listener(move |dialog, _, w, cx| dialog.restore(action.clone(), w, cx)),
                    );
                let state = if group.is_deleted() {
                    "deleted"
                } else {
                    "archived"
                };
                recovery_row(
                    group.name(),
                    format!("Group · {state}"),
                    None,
                    button,
                    cx,
                )
                .into_any_element()
            }
            RecoveryRow::Column(index) => {
                let Some(page) = &self.page else {
                    return div().into_any_element();
                };
                let Some(column) = page.columns().get(index) else {
                    return div().into_any_element();
                };
                let manageable = page.is_manageable();
                let action = Restore::Column(column.id);
                let label = self.recovery_action_label(action.clone());
                let button = Button::new(key(format!("restore-column-{}", column.id)))
                    .label(label)
                    .disabled(!manageable || blocked)
                    .on_click(
                        cx.listener(move |dialog, _, w, cx| dialog.restore(action.clone(), w, cx)),
                    );
                let kind = recovery_column_kind(column);
                recovery_row(
                    &column.title,
                    format!("{kind} column · {}", column_state_label(column.state)),
                    None,
                    button,
                    cx,
                )
                .into_any_element()
            }
            RecoveryRow::MoreGroups => {
                let Some(page) = &self.page else {
                    return div().into_any_element();
                };
                let last_groups = self.group_pages.last().unwrap_or(page);
                let Some(offset) = last_groups.next_group_offset() else {
                    return div().into_any_element();
                };
                let cursor = (last_groups.revision(), offset);
                Button::new("more-groups")
                    .label("More archived or deleted groups")
                    .self_start()
                    .disabled(blocked)
                    .on_click(
                        cx.listener(move |dialog, _, w, cx| dialog.load(Some(cursor), w, cx)),
                    )
                    .into_any_element()
            }
            RecoveryRow::Heading => div()
                .id("recovery-items-heading")
                .role(Role::Heading)
                .font_semibold()
                .text_base()
                .child("Items")
                .into_any_element(),
            RecoveryRow::TargetNotice => div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child("Showing the item selected from search.")
                .child(
                    Button::new("recovery-show-all-items")
                        .label("Show all items")
                        .disabled(busy)
                        .on_click(cx.listener(|dialog, _, w, cx| {
                            dialog.target = None;
                            dialog.query.item_offset = 0;
                            dialog.load(None, w, cx);
                        })),
                )
                .into_any_element(),
            RecoveryRow::Filters => div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(
                    [(false, "archive", "Archive"), (true, "trash", "Trash")].map(
                        |(trash, id, label)| {
                            Button::new(id)
                                .label(label)
                                .selected(deleted == trash)
                                .toggled(deleted == trash)
                                .disabled(busy)
                                .on_click(cx.listener(move |dialog, _, w, cx| {
                                    if dialog.query.trash != trash && dialog.restoring.is_none() {
                                        dialog.query.trash = trash;
                                        dialog.target = None;
                                        dialog.query.item_offset = 0;
                                        dialog.load(None, w, cx);
                                    }
                                }))
                        },
                    ),
                )
                .child(
                    Input::new(&self.search)
                        .id("recovery-search")
                        .aria_label("Search archived or deleted items")
                        .min_w(rems(10.))
                        .flex_1()
                        .when(self.touch, |input| input.large()),
                )
                .into_any_element(),
            RecoveryRow::Error => {
                let Some(message) = self.recovery_error_message() else {
                    return div().into_any_element();
                };
                div()
                    .id("recovery-error")
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .test_support()
                    .text_color(cx.theme().danger)
                    .child(message)
                    .into_any_element()
            }
            RecoveryRow::Reload => Button::new("reload-inventory")
                .label("Reload recovery list")
                .self_start()
                .disabled(self.loading || busy)
                .on_click(cx.listener(|dialog, _, w, cx| dialog.load(None, w, cx)))
                .into_any_element(),
            RecoveryRow::Loading => div()
                .id("recovery-loading")
                .role(Role::Status)
                .child(if deleted {
                    "Loading trash…"
                } else {
                    "Loading archive…"
                })
                .into_any_element(),
            RecoveryRow::Count => {
                let Some(page) = &self.page else {
                    return div().into_any_element();
                };
                let caption = self.recovery_caption(page, deleted);
                div()
                    .id("recovery-count")
                    .role(Role::Status)
                    .aria_label(caption.clone())
                    .test_support()
                    .text_color(cx.theme().muted_foreground)
                    .child(caption)
                    .into_any_element()
            }
            RecoveryRow::Item(index) => {
                let Some(page) = &self.page else {
                    return div().into_any_element();
                };
                let Some(item) = page.items().get(index) else {
                    return div().into_any_element();
                };
                let id = item.id();
                let target = Restore::Item {
                    id,
                    revision: item.revision(),
                    deleted,
                };
                let label = self.recovery_item_label(item, deleted);
                let metadata = item_metadata(item);
                let button = Button::new(key(format!("restore-{id}")))
                    .label(label)
                    .accessibility_id(id.to_string())
                    .disabled(!item.is_restorable() || busy)
                    .on_click(
                        cx.listener(move |dialog, _, w, cx| dialog.restore(target.clone(), w, cx)),
                    );
                recovery_row(
                    item.title(),
                    metadata,
                    item.restore_block_reason(),
                    button,
                    cx,
                )
                .into_any_element()
            }
            RecoveryRow::EmptyItems => {
                let state = if deleted { "deleted" } else { "archived" };
                let reason = if self.query.search.is_empty() {
                    "on this board"
                } else {
                    "match this search"
                };
                let caption = format!("No {state} items {reason}.");
                div()
                    .id("recovery-empty")
                    .aria_label(caption.clone())
                    .test_support()
                    .child(caption)
                    .into_any_element()
            }
            RecoveryRow::Pager => {
                let Some(page) = &self.page else {
                    return div().into_any_element();
                };
                div()
                    .flex()
                    .gap_2()
                    .when(self.query.item_offset > 0, |row| {
                        row.child(
                            Button::new("recovery-previous")
                                .label("Previous page")
                                .disabled(busy)
                                .on_click(cx.listener(|dialog, _, w, cx| {
                                    dialog.query.item_offset =
                                        (dialog.query.item_offset - PAGE_SIZE).max(0);
                                    dialog.load(None, w, cx);
                                })),
                        )
                    })
                    .when(page.has_more(), |row| {
                        row.child(
                            Button::new("recovery-next")
                                .label("Next page")
                                .disabled(busy)
                                .on_click(cx.listener(|dialog, _, w, cx| {
                                    dialog.query.item_offset =
                                        dialog.query.item_offset.saturating_add(PAGE_SIZE);
                                    dialog.load(None, w, cx);
                                })),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}

impl Render for RecoveryDialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let deleted = self.query.trash;
        let inset = if self.touch {
            self.owner
                .upgrade()
                .map(|table| table.read(cx).safe_bottom)
                .unwrap_or_default()
        } else {
            px(0.)
        };
        let max_height = (w.viewport_size().height - w.rem_size() * 9. - inset).max(px(0.));
        let margin = cx.theme().spacing_tokens().lg;
        let dialog_width =
            (w.rem_size() * 35.).min((w.viewport_size().width - margin * 2.).max(px(0.)));
        let inner_width = (f32::from(dialog_width) - 34.).max(80.);
        let mut built: Vec<(RecoveryRow, f32)> = Vec::new();
        let line14 = recovery_line_height(14.);

        let intro = "Restored groups include their retained items. Restored columns include their retained values. Review affected automations before enabling them again.";
        built.push((
            RecoveryRow::Intro,
            recovery_text_lines(w, intro, 14., FontWeight::NORMAL, inner_width, None) as f32
                * line14,
        ));
        if let Some(page) = &self.page {
            let groups: Vec<&ArchivedGroup> = std::iter::once(page)
                .chain(&self.group_pages)
                .flat_map(ArchiveRead::groups)
                .collect();
            if groups.is_empty() && page.columns().is_empty() {
                let text = "No archived or deleted groups or columns.";
                built.push((
                    RecoveryRow::EmptyGroups,
                    recovery_text_lines(w, text, 14., FontWeight::NORMAL, inner_width, None) as f32
                        * line14,
                ));
            }
            for (ordinal, group) in groups.iter().enumerate() {
                let state = if group.is_deleted() {
                    "deleted"
                } else {
                    "archived"
                };
                let metadata = format!("Group · {state}");
                let action = Restore::Group(group.id().to_owned());
                let label = self.recovery_action_label(action);
                built.push((
                    RecoveryRow::Group(ordinal),
                    recovery_row_height(w, inner_width, group.name(), &metadata, None, label),
                ));
            }
            for (index, column) in page.columns().iter().enumerate() {
                let action = Restore::Column(column.id);
                let label = self.recovery_action_label(action);
                let kind = recovery_column_kind(column);
                let metadata = format!("{kind} column · {}", column_state_label(column.state));
                built.push((
                    RecoveryRow::Column(index),
                    recovery_row_height(w, inner_width, &column.title, &metadata, None, label),
                ));
            }
            let last_groups = self.group_pages.last().unwrap_or(page);
            if last_groups.next_group_offset().is_some() {
                built.push((RecoveryRow::MoreGroups, 32.));
            }
        }
        built.push((RecoveryRow::Heading, 26.));
        if self.target.is_some() {
            let text = "Showing the item selected from search.";
            let text_width = recovery_text_width(w, text, 14., FontWeight::NORMAL);
            let button_width =
                20. + recovery_text_width(w, "Show all items", 14., FontWeight::NORMAL);
            let items = [(text_width, 23.), (button_width, 32.)];
            built.push((
                RecoveryRow::TargetNotice,
                recovery_flow_height(&items, inner_width, 8.),
            ));
        }
        {
            let archive = 20. + recovery_text_width(w, "Archive", 14., FontWeight::NORMAL);
            let trash = 20. + recovery_text_width(w, "Trash", 14., FontWeight::NORMAL);
            let input_height = if self.touch { 44. } else { 32. };
            let input_width = f32::from(w.rem_size()) * 10.;
            let items = [(archive, 32.), (trash, 32.), (input_width, input_height)];
            built.push((
                RecoveryRow::Filters,
                recovery_flow_height(&items, inner_width, 8.),
            ));
        }
        if let Some(message) = self.recovery_error_message() {
            built.push((
                RecoveryRow::Error,
                recovery_text_lines(w, &message, 14., FontWeight::NORMAL, inner_width, None) as f32
                    * line14,
            ));
            built.push((RecoveryRow::Reload, 32.));
        }
        if self.loading {
            built.push((RecoveryRow::Loading, line14));
        } else if self.read_error.is_none()
            && let Some(page) = &self.page
        {
            let caption = self.recovery_caption(page, deleted);
            built.push((
                RecoveryRow::Count,
                recovery_text_lines(w, &caption, 14., FontWeight::NORMAL, inner_width, None) as f32
                    * line14,
            ));
            for (index, item) in page.items().iter().enumerate() {
                if self.target.is_some_and(|target| target != item.id()) {
                    continue;
                }
                let metadata = item_metadata(item);
                let label = self.recovery_item_label(item, deleted);
                built.push((
                    RecoveryRow::Item(index),
                    recovery_row_height(
                        w,
                        inner_width,
                        item.title(),
                        &metadata,
                        item.restore_block_reason(),
                        label,
                    ),
                ));
            }
            if page.items().is_empty() {
                let state = if deleted { "deleted" } else { "archived" };
                let reason = if self.query.search.is_empty() {
                    "on this board"
                } else {
                    "match this search"
                };
                let caption = format!("No {state} items {reason}.");
                built.push((
                    RecoveryRow::EmptyItems,
                    recovery_text_lines(w, &caption, 14., FontWeight::NORMAL, inner_width, None)
                        as f32
                        * line14,
                ));
            }
            let pager = self.query.item_offset > 0 || page.has_more();
            built.push((RecoveryRow::Pager, if pager { 32. } else { 0. }));
        }
        let row_count = built.len();
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            built
                .iter()
                .enumerate()
                .map(|(index, (_, height))| {
                    let gap = if index + 1 < row_count {
                        RECOVERY_GAP
                    } else {
                        0.
                    };
                    size(px(0.), px(height + gap))
                })
                .collect(),
        );
        let total: Pixels = sizes.iter().map(|size| size.height).sum();
        let list_height = total.min(max_height);
        let kinds: Rc<Vec<RecoveryRow>> = Rc::new(built.iter().map(|(row, _)| *row).collect());
        let row_sizes = sizes.clone();
        let list = v_virtual_list(
            cx.entity(),
            "recovery-list",
            sizes,
            move |dialog, visible, _window, cx| {
                visible
                    .filter_map(|index| {
                        let row = *kinds.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let gap = if index + 1 < row_count {
                            RECOVERY_GAP
                        } else {
                            0.
                        };
                        Some(
                            div()
                                .w_full()
                                .h(height)
                                .pb(px(gap))
                                .child(dialog.render_recovery_row(row, cx))
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .w_full()
        .h(list_height);
        div()
            .id("recovery-content")
            .test_support()
            .relative()
            .min_h_0()
            .max_h(max_height)
            .text_sm()
            .child(list)
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(&self.scroll)
                        .id("recovery-scrollbar")
                        .viewport_from_layout(),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{ArchiveRead, column_state_label, item_metadata};
    use uuid::Uuid;

    #[test]
    fn recovery_column_states_are_named_like_the_reference() {
        assert_eq!(column_state_label(1), "archived");
        assert_eq!(column_state_label(2), "deleted");
    }

    #[test]
    fn recovery_item_metadata_shows_the_monday_source_id() {
        let page = serde_json::from_value::<ArchiveRead>(serde_json::json!({
            "board_revision":4,"can_manage":true,"total":2,"has_more":false,
            "items":[
                {"id":Uuid::from_u128(1),"title":"Parent","group_name":"Work",
                 "revision":2,"state":1,"effective_state":1,"restorable":true,
                 "group_active":true,"source_id":"monday-7"},
                {"id":Uuid::from_u128(2),"title":"Child","group_name":"Work",
                 "parent_name":"Parent","revision":2,"state":1,"effective_state":1,
                 "restorable":true,"group_active":true,"source_id":"monday-8"}
            ],
            "groups":[],"next_group_offset":null
        }))
        .unwrap()
        .checked(false, None)
        .unwrap();
        assert_eq!(item_metadata(&page.items()[0]), "Work · Monday ID monday-7");
        assert_eq!(
            item_metadata(&page.items()[1]),
            "Subitem of Parent · Work · Monday ID monday-8"
        );
    }
}
