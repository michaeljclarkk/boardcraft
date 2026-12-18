//! Shared archive and trash dialog for the selected board.
use super::*;
use boardcraft_mobile_edit_client::{
    ArchivedItem, ColumnKind, ColumnState, RecoveryRequest, SetColumnState,
};
use gpui_kit::{
    base::StyledExt as _,
    component::{Selectable, scroll::ScrollableElement},
    rems,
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

impl Render for RecoveryDialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.restoring.is_some();
        let blocked = self.loading || self.read_error.is_some() || busy;
        let deleted = self.query.trash;
        let inset = if self.touch {
            self.owner.upgrade().map(|table| table.read(cx).safe_bottom).unwrap_or_default()
        } else {
            gpui_kit::px(0.)
        };
        let mut content = div().id("recovery-content").test_support().min_h_0()
            .max_h((w.viewport_size().height - w.rem_size() * 9. - inset).max(gpui_kit::px(0.)))
            .overflow_y_scrollbar().flex().flex_col().gap_3().text_sm()
            .child("Restored groups include their retained items. Restored columns include their retained values. Review affected automations before enabling them again.");

        if let Some(page) = &self.page {
            let manageable = page.is_manageable();
            let groups = std::iter::once(page)
                .chain(&self.group_pages)
                .flat_map(ArchiveRead::groups);
            content = content.when(
                groups.clone().next().is_none() && page.columns().is_empty(),
                |content| {
                    content.child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child("No archived or deleted groups or columns."),
                    )
                },
            );
            for group in groups {
                let action = Restore::Group(group.id().to_owned());
                let button = Button::new(key(format!("restore-group-{}", group.id())))
                    .label(if self.restoring.as_ref() == Some(&action) {
                        "Restoring…"
                    } else {
                        "Restore"
                    })
                    .disabled(!manageable || blocked)
                    .on_click(
                        cx.listener(move |dialog, _, w, cx| dialog.restore(action.clone(), w, cx)),
                    );
                let state = if group.is_deleted() {
                    "deleted"
                } else {
                    "archived"
                };
                content = content.child(recovery_row(
                    group.name(),
                    format!("Group · {state}"),
                    None,
                    button,
                    cx,
                ));
            }
            for column in page.columns() {
                let action = Restore::Column(column.id);
                let button = Button::new(key(format!("restore-column-{}", column.id)))
                    .label(if self.restoring.as_ref() == Some(&action) {
                        "Restoring…"
                    } else {
                        "Restore"
                    })
                    .disabled(!manageable || blocked)
                    .on_click(
                        cx.listener(move |dialog, _, w, cx| dialog.restore(action.clone(), w, cx)),
                    );
                let kind = serde_json::from_value::<ColumnKind>(serde_json::Value::String(
                    column.kind.clone(),
                ))
                .map_or_else(
                    |_| column.kind.clone(),
                    |kind| super::columns::kind_name(kind).to_owned(),
                );
                content = content.child(recovery_row(
                    &column.title,
                    format!("{kind} column · {}", column_state_label(column.state)),
                    None,
                    button,
                    cx,
                ));
            }
            let last_groups = self.group_pages.last().unwrap_or(page);
            if let Some(offset) = last_groups.next_group_offset() {
                let cursor = (last_groups.revision(), offset);
                content = content.child(
                    Button::new("more-groups")
                        .label("More archived or deleted groups")
                        .self_start()
                        .disabled(blocked)
                        .on_click(
                            cx.listener(move |dialog, _, w, cx| dialog.load(Some(cursor), w, cx)),
                        ),
                );
            }
        }

        content = content
            .child(
                div()
                    .id("recovery-items-heading")
                    .role(Role::Heading)
                    .font_semibold()
                    .text_base()
                    .child("Items"),
            )
            .when(self.target.is_some(), |content| {
                content.child(
                    div().flex().flex_wrap().items_center().gap_2()
                        .child("Showing the item selected from search.")
                        .child(Button::new("recovery-show-all-items")
                            .label("Show all items")
                            .disabled(busy)
                            .on_click(cx.listener(|dialog, _, w, cx| {
                                dialog.target = None;
                                dialog.query.item_offset = 0;
                                dialog.load(None, w, cx);
                            })))
                )
            })
            .child(
                div()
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
                                        if dialog.query.trash != trash && dialog.restoring.is_none()
                                        {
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
                    ),
            );

        if let Some(error) = self.read_error.as_ref().or(self.restore_error.as_ref()) {
            let message = match (self.read_error.is_some(), error) {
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
            };
            content = content
                .child(
                    div()
                        .id("recovery-error")
                        .role(Role::Alert)
                        .aria_label(message.clone())
                        .test_support()
                        .text_color(cx.theme().danger)
                        .child(message),
                )
                .child(
                    Button::new("reload-inventory")
                        .label("Reload recovery list")
                        .self_start()
                        .disabled(self.loading || busy)
                        .on_click(cx.listener(|dialog, _, w, cx| dialog.load(None, w, cx))),
                );
        }
        if self.loading {
            let loading = if deleted {
                "Loading trash…"
            } else {
                "Loading archive…"
            };
            return content.child(
                div()
                    .id("recovery-loading")
                    .role(Role::Status)
                    .child(loading),
            );
        }
        let Some(page) = self.page.as_ref().filter(|_| self.read_error.is_none()) else {
            return content;
        };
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
        content = content.child(
            div()
                .id("recovery-count")
                .role(Role::Status)
                .aria_label(caption.clone())
                .test_support()
                .text_color(cx.theme().muted_foreground)
                .child(caption),
        );
        for item in page.items() {
            let id = item.id();
            if self.target.is_some_and(|target| target != id) {
                continue;
            }
            let target = Restore::Item {
                id,
                revision: item.revision(),
                deleted,
            };
            let is_subitem = item.parent_name().is_some();
            let label = if self.restoring.as_ref() == Some(&target) {
                "Restoring…"
            } else if is_subitem {
                "Restore subitem"
            } else {
                "Restore item"
            };
            let metadata = item_metadata(item);
            let button = Button::new(key(format!("restore-{id}")))
                .label(label)
                .accessibility_id(id.to_string())
                .disabled(!item.is_restorable() || busy)
                .on_click(
                    cx.listener(move |dialog, _, w, cx| dialog.restore(target.clone(), w, cx)),
                );
            content = content.child(recovery_row(
                item.title(),
                metadata,
                item.restore_block_reason(),
                button,
                cx,
            ));
        }
        content
            .when(page.items().is_empty(), |content| {
                let reason = if self.query.search.is_empty() {
                    "on this board"
                } else {
                    "match this search"
                };
                let caption = format!("No {state} items {reason}.");
                content.child(
                    div()
                        .id("recovery-empty")
                        .aria_label(caption.clone())
                        .test_support()
                        .child(caption),
                )
            })
            .child(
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
                    }),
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
