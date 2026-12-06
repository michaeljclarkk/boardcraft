//! The Status cell dialog's label picker around the shared retained label workflow.
use super::*;
use crate::groups::labels::{Host as _, Workflow};
#[cfg(all(test, not(target_family = "wasm")))]
use boardcraft_mobile_edit_client::{SavedStatusLabel, StatusLabelEdit};
use boardcraft_mobile_edit_client::{StatusChoice, StatusLabelRevisions, StatusLabels};
use gpui_kit::base::actions::Cancel;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LabelPicker {
    Item(Uuid),
    Bulk,
}

pub(super) struct LabelManagement {
    pub(super) picker: Option<LabelPicker>,
    pub(super) close_requested: bool,
    pub(super) popup: Option<WeakEntity<PopoverState>>,
    pub(super) workflow: Workflow,
}

impl std::ops::Deref for LabelManagement {
    type Target = Workflow;

    fn deref(&self) -> &Workflow {
        &self.workflow
    }
}

impl std::ops::DerefMut for LabelManagement {
    fn deref_mut(&mut self) -> &mut Workflow {
        &mut self.workflow
    }
}

impl LabelManagement {
    pub(super) fn new() -> Self {
        Self {
            picker: None,
            close_requested: false,
            popup: None,
            workflow: Workflow::new(),
        }
    }
}

impl Table {
    pub(super) fn status_labels_content(
        &mut self,
        picker: LabelPicker,
        popup: WeakEntity<PopoverState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.status.labels.picker != Some(picker) {
            return None;
        }
        self.status.labels.popup = Some(popup);
        let content = self.labels_content(w, cx);
        Some(
            div()
                .id("status-label-management")
                .flex()
                .flex_col()
                .gap_2()
                .w(rems(21.))
                .child(content)
                .child(
                    div()
                        .w_full()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .pt_2()
                        .child(
                            Button::new("status-back-to-labels")
                                .ghost()
                                .w_full()
                                .label("Back to labels")
                                .on_click(
                                    cx.listener(|table, _, w, cx| table.leave_status_labels(w, cx)),
                                ),
                        ),
                )
                .on_action(cx.listener(|table, _: &Cancel, w, cx| {
                    if let Some(editor) = &table.status.labels.editor {
                        let closed = editor.update(cx, |editor, cx| editor.close_palette(w, cx));
                        if closed {
                            cx.stop_propagation();
                            return;
                        }
                    }
                    if table.status.labels.blocked(cx) {
                        table.status.labels.close_requested = true;
                        cx.stop_propagation();
                    }
                }))
                .into_any_element(),
        )
    }

    pub(super) fn open_status_labels(
        &mut self,
        picker: LabelPicker,
        column: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.read.is_manageable() || self.status.labels.blocked(cx) {
            return;
        }
        if !self.status.labels.column.is_nil() && self.status.labels.column != column {
            self.status.labels = LabelManagement::new();
        }
        self.status.labels.column = column;
        self.status.labels.picker = Some(picker);
        self.status.labels.close_requested = false;
        self.read_labels(w, cx);
    }

    pub(super) fn keep_status_label_picker_open(
        &mut self,
        picker: LabelPicker,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        if self.status.labels.picker != Some(picker) {
            return false;
        }
        if self.status.labels.blocked(cx) {
            self.status.labels.close_requested = true;
            self.status.labels.focus(w, cx);
            return true;
        }
        self.status.labels.picker = None;
        self.status.labels.close_requested = false;
        false
    }

    pub(in crate::groups) fn leave_status_labels(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.status.labels.blocked(cx) {
            return;
        }
        let picker = self.status.labels.picker.take();
        self.status.labels.close_requested = false;
        if let Some(popup) = self
            .status
            .labels
            .popup
            .as_ref()
            .and_then(WeakEntity::upgrade)
        {
            let focus = match picker {
                Some(LabelPicker::Item(item)) => {
                    self.status.cells.get(&item).map(|focus| &focus.selected)
                }
                Some(LabelPicker::Bulk) => Some(&self.status.bulk.initial),
                None => None,
            };
            if let Some(focus) = focus {
                focus.focus(w, cx);
            }
            popup.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    fn label_choices_mut(&mut self) -> &mut Vec<StatusChoice> {
        let column = self.status.labels.column;
        if let Some(table) = self
            .status
            .accepted
            .as_mut()
            .filter(|table| table.column_id == column)
        {
            &mut table.choices
        } else {
            self.status.secondary_palettes.entry(column).or_default()
        }
    }

    fn close_status_labels_when_saved(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.labels.close_requested && !self.status.labels.blocked(cx) {
            match self.status.labels.picker.take() {
                Some(LabelPicker::Item(item)) => {
                    if let Some(focus) = self.status.cells.get(&item) {
                        focus.open.set(false);
                    }
                }
                Some(LabelPicker::Bulk) => self.status.bulk.open.set(false),
                None => {}
            }
            self.status.labels.close_requested = false;
            if let Some(popup) = &self.status.labels.popup {
                let _ = popup.update(cx, |popup, cx| popup.dismiss(w, cx));
            }
        }
    }

    // Kept for the existing tests and the cell dialog's direct replies.
    #[cfg(all(test, not(target_family = "wasm")))]
    pub(super) fn finish_status_labels_read(
        &mut self,
        generation: Uuid,
        result: Result<StatusLabels, EditError>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_labels_read(generation, result, w, cx);
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(all(test, not(target_family = "wasm")))]
    pub(super) fn finish_status_label_save(
        &mut self,
        generation: Uuid,
        key: String,
        patch: StatusLabelEdit,
        result: Result<SavedStatusLabel, EditError>,
        reread: Option<Result<StatusLabels, EditError>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_label_save(generation, key, patch, result, reread, w, cx);
    }
}

impl crate::groups::labels::Host for Table {
    fn labels(&self) -> &Workflow {
        &self.status.labels.workflow
    }

    fn labels_mut(&mut self) -> &mut Workflow {
        &mut self.status.labels.workflow
    }

    fn labels_binding(&self) -> session::Session {
        self.binding.clone()
    }

    fn labels_board(&self) -> Uuid {
        self.board
    }

    fn labels_generation(&self) -> Uuid {
        self.status.generation
    }

    fn labels_picker_open(&self) -> bool {
        self.status.labels.picker.is_some()
    }

    fn accept_labels_read(&mut self, read: &StatusLabels, _: &mut Window, _: &mut Context<Self>) {
        self.label_choices_mut().clone_from(&read.choices);
    }

    fn accept_label_choice(
        &mut self,
        choice: &StatusChoice,
        revisions: Option<StatusLabelRevisions>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        let column = self.status.labels.column;
        if let Some(revisions) = revisions {
            self.accept_status_label_revisions(column, revisions);
        }
        let choices = self.label_choices_mut();
        if let Some(current) = choices.iter_mut().find(|current| current.key == choice.key) {
            *current = choice.clone();
        } else {
            choices.push(choice.clone());
        }
    }

    fn labels_updated(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.close_status_labels_when_saved(w, cx);
        cx.notify();
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::groups::labels::recover;
    use crate::groups::status_column::tests::{large_status_structure_with_counts, status_window};
    use crate::groups::tests::visit_titles;
    use boardcraft_mobile_edit_client::StatusLabelRevisions;
    use gpui_kit::{
        TestAppContext,
        test::{TestEventExt, TestQueryExt, TestWindowExt},
    };

    #[gpui_kit::test]
    fn odd_status_choice_keeps_equal_tracks_in_cell_and_bulk_pickers(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            let mut accepted = palette();
            accepted.choices.push(StatusChoice {
                key: "l-review".into(),
                label: "Needs review".into(),
                color: "#ffcb00".into(),
                state: 0,
            });
            table.update(cx, |table, cx| table.status.accept(accepted, cx));
            w.render_frame(cx);
            w.click(format!("status-{}", Uuid::from_u128(59)), cx);
            let first = w.find("status-choice-working").bounds();
            let last = w.find("status-choice-l-review").bounds();
            assert_eq!(first.size.width, last.size.width);
            assert_eq!(first.left(), last.left());
            w.press("escape", cx);
            w.click(format!("check-{}", Uuid::from_u128(59)), cx);
            w.click("bulk-status-column", cx);
            let status = w.find_by_label("Status").bounds().center();
            w.pointer_down(status, MouseButton::Left, cx);
            w.pointer_up(status, MouseButton::Left, cx);
            w.click("bulk-status-label", cx);
            let first = w.find("bulk-status-choice-working").bounds();
            let last = w.find("bulk-status-choice-l-review").bounds();
            assert_eq!(first.size.width, last.size.width);
            assert_eq!(first.left(), last.left());
        })
        .unwrap();
    }

    #[test]
    fn retained_label_patches_reject_corruption_without_replacing_the_bytes() {
        let raw =
            r##"[["working",{"label":"  Waiting  ","color":"#ffcb00"}],["empty",{"label":""}]]"##;
        let recovered = recover(Some(raw)).unwrap();
        assert_eq!(recovered[0].1.label.as_deref(), Some("  Waiting  "));
        assert_eq!(recovered[1].1.label.as_deref(), Some(""));
        let native = recover(Some(
            r##"[["working","  Waiting  ","#ffcb00"],["empty","",null]]"##,
        ))
        .unwrap();
        assert_eq!(native, recovered);
        for raw in [
            "broken",
            r##"[["done",{}]]"##,
            r##"[["done",{"label":"x"}],["done",{"color":"#123456"}]]"##,
            r##"[["done",{"color":"red"}]]"##,
            r##"[["done",{"revision":1}]]"##,
        ] {
            assert!(recover(Some(raw)).is_err(), "{raw}");
        }
    }

    fn palette() -> StatusTable {
        StatusTable {
            column_id: Uuid::from_u128(500),
            title: "Status".into(),
            choices: [
                ("working", "Working on it", "#579bfc"),
                ("done", "Done", "#00c875"),
                ("stuck", "Stuck", "#fdab3d"),
                ("empty", "Unassigned", "#a25ddc"),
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
                    revision: 7,
                    value: None,
                })
                .collect(),
        }
    }

    fn finish_open(table: &Entity<Table>, w: &mut Window, cx: &mut App) {
        table.update(cx, |table, cx| {
            // The platform UI requested its real transport; deliver the host's reply.
            table.status.labels.request = None;
            let generation = table.status.generation;
            table.finish_status_labels_read(
                generation,
                Ok(StatusLabels {
                    actor_id: Uuid::from_u128(700),
                    column_id: Uuid::from_u128(500),
                    choices: palette().choices,
                    can_edit: true,
                }),
                w,
                cx,
            );
        });
        w.render_frame(cx);
    }

    #[gpui_kit::test]
    fn recovered_label_journal_resumes_once_and_new_edit_autosaves_after_failure(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(palette(), cx);
                table.status.labels.recovered = vec![
                    (
                        "working".into(),
                        StatusLabelEdit {
                            label: Some("Recovered review".into()),
                            color: None,
                        },
                    ),
                    (
                        "done".into(),
                        StatusLabelEdit {
                            label: Some("Recovered done".into()),
                            color: None,
                        },
                    ),
                ];
            });
            w.render_frame(cx);
            w.click(format!("status-{}", Uuid::from_u128(59)), cx);
            w.click("status-edit-labels", cx);
            finish_open(&table, w, cx);
            assert_eq!(
                w.find("label-name-working").value(),
                Some("Recovered review")
            );
            assert_eq!(w.find("label-name-done").value(), Some("Recovered done"));
            assert!(w.try_find("status-label-retry").is_none());
            assert!(!table.read(cx).status.labels.blocked_save);
        })
        .unwrap();
        cx.update_window(handle, |_, w, cx| {
            assert!(
                table.read(cx).status.labels.saving,
                "authorized reopen resumes a retained journal without Retry"
            );
            assert_eq!(
                table.read(cx).status.labels.queued.len(),
                1,
                "one patch is in flight and the other remains queued"
            );
            assert_ne!(w.find("status-back-to-labels").disabled(), Some(true));
            w.click("status-back-to-labels", cx);
            assert!(
                table.read(cx).status.labels.picker.is_some(),
                "Back stays normal-looking but does not leave pending drafts"
            );
            assert_eq!(w.find("label-name-done").value(), Some("Recovered done"));
            table.update(cx, |table, cx| {
                table.status.labels.request = None;
                table.finish_status_label_save(
                    table.status.generation,
                    "working".into(),
                    StatusLabelEdit {
                        label: Some("Recovered review".into()),
                        color: None,
                    },
                    Err(EditError::Transport),
                    Some(Ok(StatusLabels {
                        actor_id: Uuid::from_u128(700),
                        column_id: Uuid::from_u128(500),
                        choices: palette().choices,
                        can_edit: true,
                    })),
                    w,
                    cx,
                );
            });
            w.render_frame(cx);
            assert!(w.find("status-label-retry").visible());
            assert!(table.read(cx).status.labels.blocked_save);
            assert!(!table.read(cx).status.labels.saving);
            w.click("label-name-working", cx);
            w.press("ctrl-a", cx);
            w.input("Corrected review", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.update_window(handle, |_, w, cx| {
            assert!(
                table.read(cx).status.labels.saving,
                "a new deliberate field edit resumes normal autosave"
            );
            assert!(!table.read(cx).status.labels.blocked_save);
            assert_eq!(
                w.find("label-name-working").value(),
                Some("Corrected review")
            );
            assert_eq!(w.find("label-name-done").value(), Some("Recovered done"));
            table.update(cx, |table, _| table.status.labels.request = None);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn confirmed_recovered_label_journal_clears_without_retry_or_write(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(palette(), cx);
                table.status.labels.recovered = vec![(
                    "working".into(),
                    StatusLabelEdit {
                        label: Some("Working on it".into()),
                        color: Some("#579bfc".into()),
                    },
                )];
            });
            w.render_frame(cx);
            w.click(format!("status-{}", Uuid::from_u128(59)), cx);
            w.click("status-edit-labels", cx);
            finish_open(&table, w, cx);
            assert!(!table.read(cx).status.labels.blocked_save);
            assert!(!table.read(cx).status.labels.saving);
            assert!(table.read(cx).status.labels.request.is_none());
            assert!(
                !table
                    .read(cx)
                    .status
                    .labels
                    .editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .has_drafts()
            );
            assert!(w.try_find("status-label-retry").is_none());
            assert_ne!(w.find("status-back-to-labels").disabled(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn configured_empty_uses_null_and_owner_edit_labels_returns_to_picker(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| table.status.accept(palette(), cx));
            w.render_frame(cx);
            let trigger = format!("status-{}", Uuid::from_u128(59));
            assert_eq!(
                w.find(trigger.clone()).label(),
                Some("Status for Ink: Unassigned")
            );
            w.click(trigger.clone(), cx);
            assert_eq!(w.find("status-empty").checked(), Some(true));
            assert!(w.try_find("status-choice-empty").is_none());
            w.click("status-empty", cx);
            assert!(!table.read(cx).pending);
            assert_eq!(
                table.read(cx).status.accepted.as_ref().unwrap().cells[0].revision,
                7
            );
            w.click(trigger.clone(), cx);
            w.click("status-edit-labels", cx);
            finish_open(&table, w, cx);
            assert_eq!(w.find("label-name-empty").value(), Some("Unassigned"));
            assert!(table.read(cx).busy());
            w.click("status-back-to-labels", cx);
            assert!(w.try_find("status-label-editor").is_none());
            assert!(w.find("status-edit-labels").visible());
            assert_eq!(w.find("status-empty").focused(), Some(true));
            w.press("escape", cx);
            assert_eq!(w.find(trigger).focused(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn bulk_edit_renames_only_the_chosen_column_and_returns_to_its_picker(cx: &mut TestAppContext) {
        let [ink, sketch, later_item, primary, priority, actor] =
            [59, 61, 200, 500, 503, 700].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut original_rows = None;
        cx.update_window(handle, |_, w, cx| {
            cx.set_reduce_motion(true);
            table.update(cx, |table, cx| {
                let initial = [(59, 1, "Ink"), (61, 1, "Sketch")]
                    .into_iter()
                    .chain((100..146).map(|id| (id, 1, "Loaded item")))
                    .collect::<Vec<_>>();
                let window = status_window(0, &initial, "working", "working");
                let later = (200..248)
                    .map(|id| (id, 1, "Later item"))
                    .collect::<Vec<_>>();
                let mut next_window = status_window(48, &later, "working", "working");
                next_window.board_revision = 8;
                next_window.columns.board_revision = 8;
                next_window.columns.columns[1].revision = 2;
                table.read = large_status_structure_with_counts(2, 0);
                table.mount_snapshot(Some((window.columns.clone(), None)), Some(window), w, cx);
                let priority_choices = vec![StatusChoice {
                    key: "working".into(),
                    label: "High".into(),
                    color: "#e2445c".into(),
                    state: 0,
                }];
                table
                    .status
                    .secondary_palettes
                    .insert(priority, priority_choices.clone());
                table.binding = session::Session::with_status_labels_for_tests(
                    vec![
                        StatusLabels {
                            actor_id: actor,
                            column_id: primary,
                            choices: palette().choices,
                            can_edit: true,
                        },
                        StatusLabels {
                            actor_id: actor,
                            column_id: priority,
                            choices: priority_choices,
                            can_edit: true,
                        },
                    ],
                    StatusLabelRevisions {
                        previous_board_revision: 7,
                        board_revision: 8,
                        previous_column_revision: 1,
                        column_revision: 2,
                    },
                    next_window,
                );
                original_rows = Some([ink, sketch].map(|item| table.rows[&item].entity_id()));
            });
            w.render_frame(cx);
            w.click("add-input-g-a", cx);
            w.input("Keep this entry", cx);
            w.click(format!("check-{ink}"), cx);
            w.click(format!("check-{sketch}"), cx);
            w.click("bulk-status-column", cx);
            let option = w
                .within("popup-menu")
                .find_by_label("Priority")
                .bounds()
                .center();
            w.pointer_down(option, MouseButton::Left, cx);
            w.pointer_up(option, MouseButton::Left, cx);
            w.click("bulk-status-label", cx);
            w.click("bulk-status-edit-labels", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("clear-selected").disabled(), Some(true));
            assert_eq!(w.find("bulk-status-column").disabled(), Some(true));
            assert_eq!(w.find("label-name-working").value(), Some("High"));
            assert_eq!(w.find("label-name-working").focused(), Some(true));
            w.click("label-name-working", cx);
            w.press("ctrl-a", cx);
            w.input("Urgent", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("label-name-working").value(), Some("Urgent"));
            assert_eq!(
                w.find(format!("status-{priority}-{ink}")).label(),
                Some("Priority for Ink: Urgent")
            );
            assert_eq!(
                w.find(format!("status-summary-g-a-{priority}-working"))
                    .label(),
                Some("Urgent · 2 (100%)")
            );
            assert_eq!(
                w.find(format!("status-{ink}")).label(),
                Some("Status for Ink: Working on it")
            );
            assert_eq!(w.find("add-input-g-a").value(), Some("Keep this entry"));
            let board = table.read(cx);
            assert_eq!(board.selection, [ink, sketch]);
            assert_eq!(board.read.revision(), 8);
            let columns = board.columns.accepted.as_ref().unwrap();
            assert_eq!(columns.board_revision, 8);
            assert_eq!(columns.columns[0].revision, 1);
            assert_eq!(columns.columns[1].revision, 2);
            assert_eq!(board.loaded_item(48), None);
            assert_eq!(
                original_rows,
                Some([ink, sketch].map(|item| board.rows[&item].entity_id()))
            );
            assert_eq!(board.status.cell(ink).unwrap().revision, 1);
            assert!(!board.pending && !board.reconcile && board.request.is_none());

            w.click("status-back-to-labels", cx);
            let choice = w.find("bulk-status-choice-working");
            assert_eq!(choice.label(), Some("Urgent"));
            assert_eq!(choice.focused(), Some(true));
            w.press("escape", cx);
            assert_eq!(w.find("bulk-status-label").focused(), Some(true));
            w.click("bulk-status-column", cx);
            let option = w
                .within("popup-menu")
                .find_by_label("Status")
                .bounds()
                .center();
            w.pointer_down(option, MouseButton::Left, cx);
            w.pointer_up(option, MouseButton::Left, cx);
            w.click("bulk-status-label", cx);
            w.click("bulk-status-edit-labels", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find("label-name-working").value(), Some("Working on it"));
            assert!(w.find("label-name-done").visible());
            w.click("status-back-to-labels", cx);
            assert_eq!(
                w.find("bulk-status-choice-working").label(),
                Some("Working on it")
            );
            w.press("escape", cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-1680.),
                )),
                cx,
            );
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert_eq!(board.loaded_item(48), Some(later_item));
            assert_eq!(board.selection, [ink, sketch]);
            assert_eq!(board.status.cell(later_item).unwrap().revision, 1);
            assert!(!board.pending && !board.reconcile && board.request.is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn pending_and_failed_color_keep_editor_selection_and_cell_revisions(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| table.status.accept(palette(), cx));
            w.render_frame(cx);
            w.click(format!("check-{}", Uuid::from_u128(61)), cx);
            w.click("add-input-g-b", cx);
            w.input("Retained entry", cx);
            w.click(format!("status-{}", Uuid::from_u128(59)), cx);
            w.click("status-edit-labels", cx);
            finish_open(&table, w, cx);
            w.click("label-color-working", cx);
            assert!(w.find("status-label-colors").visible());
            w.press("escape", cx);
            assert!(w.try_find("status-label-colors").is_none());
            assert!(w.find("status-label-editor").visible());
            w.click("label-color-working", cx);
            w.click("label-use-color-#ffcb00", cx);
        })
        .unwrap();
        cx.update_window(handle, |_, w, cx| {
            assert!(table.read(cx).status.labels.saving);
            assert_ne!(w.find("status-back-to-labels").disabled(), Some(true));
            w.click("status-back-to-labels", cx);
            assert!(table.read(cx).status.labels.picker.is_some());
            w.press("escape", cx);
            assert!(w.find("status-label-editor").visible());
            table.update(cx, |table, cx| {
                table.status.labels.request = None;
                let generation = table.status.generation;
                table.finish_status_label_save(
                    generation,
                    "working".into(),
                    StatusLabelEdit {
                        label: None,
                        color: Some("#ffcb00".into()),
                    },
                    Err(EditError::Transport),
                    Some(Ok(StatusLabels {
                        actor_id: Uuid::from_u128(700),
                        column_id: Uuid::from_u128(500),
                        choices: palette().choices,
                        can_edit: true,
                    })),
                    w,
                    cx,
                );
            });
            w.render_frame(cx);
            assert!(w.find("status-label-retry").visible());
            assert!(table.read(cx).status.labels.blocked_save);
            assert_eq!(table.read(cx).status.labels.queued.len(), 1);
            assert_eq!(w.find("add-input-g-b").value(), Some("Retained entry"));
            assert_eq!(table.read(cx).selection, [Uuid::from_u128(61)]);
            assert!(
                table
                    .read(cx)
                    .status
                    .accepted
                    .as_ref()
                    .unwrap()
                    .cells
                    .iter()
                    .all(|cell| cell.revision == 7 && cell.value.is_none())
            );
            assert!(
                table.read(cx).status.labels.request.is_none(),
                "failed saves never replay themselves"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn editable_member_can_choose_status_but_cannot_manage_labels(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                let groups = table.read.groups().to_vec();
                table.read = MainTableRead::from_response(groups, 7, 1, true, false).unwrap();
                table.status.accept(palette(), cx);
            });
            w.render_frame(cx);
            w.click(format!("status-{}", Uuid::from_u128(59)), cx);
            assert!(w.find("status-choice-working").visible());
            assert!(w.try_find("status-edit-labels").is_none());
            w.press("escape", cx);
            w.click(format!("check-{}", Uuid::from_u128(59)), cx);
            w.click("bulk-status-column", cx);
            let status = w
                .within("popup-menu")
                .find_by_label("Status")
                .bounds()
                .center();
            w.pointer_down(status, MouseButton::Left, cx);
            w.pointer_up(status, MouseButton::Left, cx);
            w.click("bulk-status-label", cx);
            assert!(w.find("bulk-status-choice-working").visible());
            assert!(w.try_find("bulk-status-edit-labels").is_none());
        })
        .unwrap();
    }
}
