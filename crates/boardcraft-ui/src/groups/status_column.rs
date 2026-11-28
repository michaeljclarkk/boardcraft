//! Status snapshots carry the owning item's shared revision.
//! An uncertain write is followed by a read; choosing again is always deliberate.
use super::*;
use boardcraft_mobile_edit_client::{StatusCell, StatusChoice, StatusEdit, StatusTable};
use gpui_kit::{
    AnyElement, Hsla, MouseButton, StyleRefinement,
    component::{
        Colorize,
        button::{ButtonCustomVariant, ButtonVariants},
        popover::{Popover, PopoverState},
    },
    rems,
};
use std::cell::Cell;
mod bulk;
mod labels;

pub(super) struct StatusColumn {
    generation: Uuid,
    accepted: Option<StatusTable>,
    cells: HashMap<Uuid, CellFocus>,
    loading: bool,
    failed: bool,
    notice: Option<String>,
    pending: Option<Uuid>,
    request: Option<Task<()>>,
    bulk: bulk::BulkStatus,
    labels: labels::LabelManagement,
}

struct CellFocus {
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

impl StatusColumn {
    pub(super) fn picker_open(&self) -> bool {
        self.cells.values().any(|cell| cell.open.get())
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
            request: None,
            bulk: bulk::BulkStatus::new(cx),
            labels: labels::LabelManagement::new(),
        }
    }

    pub(super) fn accept(&mut self, mut read: StatusTable, cx: &mut App) {
        if let Some(accepted) = &self.accepted
            && accepted.column_id == read.column_id
        {
            for cell in &mut read.cells {
                if let Some(newer) = accepted
                    .cells
                    .iter()
                    .find(|old| old.item_id == cell.item_id && old.revision > cell.revision)
                {
                    *cell = newer.clone();
                }
            }
        }
        self.cells
            .retain(|id, _| read.cells.iter().any(|cell| cell.item_id == *id));
        for cell in &read.cells {
            self.cells.entry(cell.item_id).or_insert_with(|| CellFocus {
                trigger: cx.focus_handle().tab_stop(true),
                selected: cx.focus_handle().tab_stop(true),
                baseline: Rc::new(Cell::new(None)),
                open: Rc::new(Cell::new(false)),
            });
        }
        self.accepted = Some(read);
        self.loading = false;
        self.failed = false;
    }

    pub(super) fn is_saving(&self) -> bool {
        self.pending.is_some() || self.bulk.active()
    }

    pub(super) fn snapshot(&self) -> Option<&StatusTable> {
        self.accepted.as_ref()
    }

    pub(super) fn labels_active(&self) -> bool {
        self.labels.item.is_some()
    }
}

fn lane() -> gpui_kit::Div {
    div().w_40().h_full().flex().items_center().justify_center()
}

fn color(choice: Option<&StatusChoice>, cx: &App) -> Hsla {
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

impl Table {
    pub(super) fn status_header(&self) -> impl IntoElement {
        lane().child(
            self.status
                .accepted
                .as_ref()
                .map_or("Status", |table| &table.title)
                .to_owned(),
        )
    }

    pub(super) fn status_cell(&self, item: Uuid, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(table) = &self.status.accepted else {
            return lane()
                .text_sm()
                .child(if self.status.loading {
                    "Loading…"
                } else {
                    "Unavailable"
                })
                .into_any_element();
        };
        let Some(cell) = table.cells.iter().find(|cell| cell.item_id == item) else {
            return lane().text_sm().child("Reload statuses").into_any_element();
        };
        let Some(focus) = self.status.cells.get(&item) else {
            return lane().into_any_element();
        };
        let selected = table
            .choices
            .iter()
            .find(|choice| choice.value() == cell.value);
        let saving = self.status.pending == Some(item) || self.status.bulk.is_pending(item);
        let bg = if saving {
            gpui_kit::rgb(0x757575).into()
        } else {
            color(selected, cx)
        };
        let label = if saving {
            "Saving…"
        } else {
            selected
                .filter(|choice| !choice.label.is_empty())
                .map_or("Empty", |choice| choice.label.as_str())
        };
        let trigger = Button::new(key(format!("status-{item}")))
            .track_focus(&focus.trigger)
            .custom(tile_style(bg, cx))
            .rounded_none()
            .bg(bg)
            .text_color(gpui_kit::white())
            .w_40()
            .h_full()
            .min_h(if self.presentation.is_touch() {
                rems(2.75)
            } else {
                rems(2.)
            })
            .label(
                if saving {
                    "Saving…"
                } else {
                    selected.map_or(" ", |choice| choice.label.as_str())
                }
                .to_owned(),
            )
            .accessibility_label(format!("{} for {name}: {label}", table.title));
        let editing_here = self.status.labels.item == Some(item);
        if (self.busy() && !editing_here)
            || !self.read.is_editable()
            || self.status.loading
            || self.status.failed
        {
            return lane().child(trigger.disabled(true)).into_any_element();
        }
        let target = Target {
            generation: self.status.generation,
            column: table.column_id,
            item,
            revision: cell.revision,
        };
        let view = cx.weak_entity();
        let choices = table.choices.clone();
        let value = cell.value.clone();
        let initial = focus.selected.clone();
        let return_focus = focus.trigger.clone();
        let baseline = focus.baseline.clone();
        let open_baseline = baseline.clone();
        let open = focus.open.clone();
        let open_change = open.clone();
        let opening_view = view.clone();
        let manageable = self.read.is_manageable();
        let presentation = self.presentation;
        let picker = Popover::new(key(format!("status-popup-{item}")))
            .open(open.get())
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
                    let blocked = !*is_open
                        && table.status.labels.item == Some(item)
                        && table.status.labels.blocked(cx);
                    open_change.set(*is_open || blocked);
                    if blocked {
                        table.status.labels.close_requested = true;
                    } else if !*is_open && table.status.labels.item == Some(item) {
                        table.status.labels.item = None;
                    }
                    if blocked {
                        table.status.labels.focus(w, cx);
                    }
                    cx.notify();
                });
            })
            .trigger(
                trigger.on_mouse_down(MouseButton::Left, move |_, w, cx| return_focus.focus(w, cx)),
            )
            .content(move |_, w, cx| {
                let popup = cx.weak_entity();
                if let Ok(Some(editor)) = view.update(cx, |table, cx| {
                    table.status_labels_content(item, popup.clone(), w, cx)
                }) {
                    return editor;
                }
                let choose_owner = view.clone();
                let choose_popup = popup.clone();
                let choose_baseline = baseline.clone();
                let mut palette = crate::StatusPalette::new(choices.to_vec(), &initial)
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
                                table.open_status_labels(item, target.column, w, cx)
                            });
                        },
                    ));
                }
                palette.into_any_element()
            });
        lane().child(picker).into_any_element()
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
                .child(notice.clone())
                .children(self.bulk_status_failures(cx))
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
            }
            Err(error) => {
                self.status.failed = true;
                self.status.notice =
                    Some("Could not load statuses. Reload statuses to try again.".into());
                if matches!(
                    error,
                    EditError::SessionRejected | EditError::PermissionDenied
                ) {
                    cx.emit(AccessLost(error.clone()));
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
        let Some(cell) = table.cells.iter().find(|cell| cell.item_id == target.item) else {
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
        self.pending = true;
        self.status.pending = Some(target.item);
        self.status.notice = None;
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
        match result {
            Ok(saved) => {
                self.status.bulk.clear_failure(target.item);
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
                cx.emit(AccessLost(error.clone()));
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
        TestAppContext,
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
    fn saving_status_keeps_table_geometry_and_shows_progress_only_in_target_cell(
        cx: &mut TestAppContext,
    ) {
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
                table.status.pending = Some(item);
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(format!("row-{item}")).bounds(), before);
            assert_eq!(w.find(format!("row-{other}")).bounds(), other_before);
            assert_eq!(
                w.find(format!("status-{item}")).label(),
                Some("Status for Ink: Saving…")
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
            // reply here; headless fixtures suppress mount's network request.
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
