//! Selection Status keeps each captured item baseline and independent failures.
use super::*;
use boardcraft_client::{TableWindow, TypedCell};
use futures::StreamExt;
use gpui_kit::BackgroundExecutor;
use gpui_kit::component::radio::{Radio, RadioGroup};
use serde::{Deserialize, Serialize};

pub(super) struct BulkStatus {
    chosen: Option<Uuid>,
    chooser: FocusHandle,
    trigger: FocusHandle,
    pub(super) initial: FocusHandle,
    pub(super) open: Rc<Cell<bool>>,
    baseline: Rc<RefCell<Option<SelectionTarget>>>,
    active: Option<Uuid>,
    batch: Uuid,
    pub(super) pending: HashSet<Uuid>,
    failures: Vec<Failure>,
    journal_key: Option<String>,
    journal_raw: Option<String>,
    journal_loaded: bool,
    journal_pending: bool,
    journal_dirty: bool,
    journal_unavailable: bool,
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::groups::status_column::tests::{large_status_structure_with_counts, status_window};
    use crate::groups::tests::{visit_session_titles, visit_titles};
    use gpui_kit::{
        TestAppContext,
        test::{TestEventExt, TestQueryExt, TestWindowExt},
    };

    fn accepted(value: Option<&str>, revision: i64) -> StatusTable {
        StatusTable {
            column_id: Uuid::from_u128(500),
            title: "Status".into(),
            choices: [
                ("working", "Working on it", "#fdab3d"),
                ("done", "Done", "#00c875"),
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

    #[gpui_kit::test]
    fn chooser_palette_keyboard_clear_noop_and_readonly(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| table.status.accept(accepted(None, 1), cx));
            w.render_frame(cx);
            w.click(format!("check-{}", Uuid::from_u128(59)), cx);
            let bar = w.find("board-selection-bar").bounds();
            let chooser = w.find("bulk-status-column").bounds();
            assert_eq!(chooser.size.height, bar.size.height - gpui_kit::px(2.));
            assert_eq!(chooser.top(), bar.top() + gpui_kit::px(1.));
            assert_eq!(chooser.bottom(), bar.bottom() - gpui_kit::px(1.));
            assert!(w.try_find("bulk-status-label").is_none());
            w.click("bulk-status-column", cx);
            let status = w.find_by_label("Status").bounds().center();
            w.pointer_down(status, MouseButton::Left, cx);
            w.pointer_up(status, MouseButton::Left, cx);
            assert!(table.read(cx).status.bulk.chosen.is_some());
            assert_eq!(w.find("bulk-status-label").label(), Some("Choose label"));
            w.click("bulk-status-label", cx);
            assert_eq!(w.find("bulk-status-choice-working").focused(), Some(true));
            assert_ne!(
                w.find("bulk-status-empty").checked(),
                Some(true),
                "a bulk prompt has no selected label"
            );
            w.press("down", cx);
            assert_eq!(w.find("bulk-status-choice-done").focused(), Some(true));
            w.press("escape", cx);
            assert_eq!(w.find("bulk-status-label").focused(), Some(true));
            w.click("bulk-status-label", cx);
            w.click("bulk-status-clear", cx);
            assert!(!table.read(cx).pending);
            assert!(
                table.read(cx).status.request.is_none(),
                "clearing already-empty cells is a no-op"
            );
            assert_eq!(table.read(cx).selection, [Uuid::from_u128(59)]);
            w.click("clear-selected", cx);
            assert!(table.read(cx).status.bulk.chosen.is_none());
        })
        .unwrap();
        let (handle, table) = visit_titles(cx, false, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| table.status.accept(accepted(None, 1), cx));
            w.render_frame(cx);
            w.click(format!("check-{}", Uuid::from_u128(59)), cx);
            assert_eq!(w.find("bulk-status-column").disabled(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn bulk_chooser_updates_only_loaded_rows_without_reloading(cx: &mut TestAppContext) {
        windowed_bulk_chooser(cx, false);
    }

    #[gpui_kit::test]
    fn bulk_chooser_reviews_one_uncertain_write_without_reloading_or_replay(
        cx: &mut TestAppContext,
    ) {
        windowed_bulk_chooser(cx, true);
    }

    #[gpui_kit::test]
    fn bulk_status_reconnect_accepts_a_committed_row_without_a_duplicate_write(
        cx: &mut TestAppContext,
    ) {
        check_interrupted_bulk_status(cx, InterruptedStatus::Committed);
    }

    #[gpui_kit::test]
    fn bulk_status_reconnect_retries_an_unsaved_row_from_its_current_revision(
        cx: &mut TestAppContext,
    ) {
        check_interrupted_bulk_status(cx, InterruptedStatus::RolledBack);
    }

    #[gpui_kit::test]
    fn bulk_status_reconnect_keeps_an_automated_label_using_the_original_operation(
        cx: &mut TestAppContext,
    ) {
        check_interrupted_bulk_status(cx, InterruptedStatus::Rewritten);
    }

    #[gpui_kit::test]
    fn bulk_chooser_saves_and_clears_secondary_status_without_changing_primary(
        cx: &mut TestAppContext,
    ) {
        secondary_bulk_chooser(cx, false);
    }

    #[gpui_kit::test]
    fn touch_bulk_chooser_uses_the_radio_list_for_secondary_status(cx: &mut TestAppContext) {
        secondary_bulk_chooser(cx, true);
    }

    fn secondary_bulk_chooser(cx: &mut TestAppContext, touch: bool) {
        let [first, second, priority] = [59, 61, 503].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let layout = large_status_structure_with_counts(2, 0);
        let writes = Rc::new(Cell::new(0));
        let steps = [(1, Some("high")), (2, None)]
            .into_iter()
            .flat_map(|(revision, value)| {
                [(59, "Ink"), (61, "Sketch")].into_iter().enumerate().map(
                    move |(offset, (id, title))| {
                        let item = Uuid::from_u128(id);
                        let value = value.map(str::to_owned);
                        let mut window =
                            status_window(offset, &[(id, revision + 1, title)], "working", "high");
                        window
                            .columns
                            .cells
                            .iter_mut()
                            .find(|cell| cell.column_id == priority)
                            .unwrap()
                            .value = CellValue::Status(value.clone());
                        let result = Ok(StatusCell {
                            item_id: item,
                            revision: revision + 1,
                            value: value.clone(),
                        });
                        (
                            (
                                priority,
                                item,
                                StatusEdit {
                                    revision,
                                    value,
                                    operation_id: None,
                                },
                            ),
                            result,
                            window,
                        )
                    },
                )
            })
            .collect();
        cx.update_window(handle, |_, w, cx| {
            cx.set_reduce_motion(true);
            table.update(cx, |board, cx| {
                let initial =
                    status_window(0, &[(59, 1, "Ink"), (61, 1, "Sketch")], "working", "low");
                board.read = layout.clone();
                board.mount_snapshot(Some((initial.columns.clone(), None)), Some(initial), w, cx);
                if touch {
                    board.set_presentation(crate::UiPresentation::Mobile, cx);
                }
                board.status.secondary_palettes.insert(
                    priority,
                    vec![StatusChoice {
                        key: "high".into(),
                        label: "High".into(),
                        color: "#e2445c".into(),
                        state: 0,
                    }],
                );
                board.binding = session::Session::with_windowed_status_steps_for_tests(
                    layout,
                    steps,
                    None,
                    writes.clone(),
                    None,
                );
            });
            w.render_frame(cx);
            w.click(format!("check-{first}"), cx);
            w.click(format!("check-{second}"), cx);
            w.click("bulk-status-column", cx);
            if touch {
                // The phone chooser keeps the full "Change label…" caption and
                // its chevron inside the bar instead of truncating mid-word.
                let chooser = w.find("bulk-status-column");
                assert!(
                    chooser.bounds().size.width >= gpui_kit::px(128.),
                    "the compact chooser keeps its full caption: {:?}",
                    chooser.bounds().size.width
                );
                let list = w.within("bulk-status-column-choices");
                let default = list.find_by_label("Change label…");
                assert_eq!(default.checked(), Some(true));
                let priority = list.find_by_label("Priority").bounds();
                assert!(priority.size.height >= gpui_kit::px(44.));
                assert_eq!(priority.size.height, default.bounds().size.height);
                let choice = priority.center();
                w.pointer_down(choice, MouseButton::Left, cx);
                w.pointer_up(choice, MouseButton::Left, cx);
            } else {
                let menu = w.within("popup-menu");
                let primary = menu.find_by_label("Status").bounds();
                let secondary = menu.find_by_label("Priority").bounds();
                assert!(primary.top() < secondary.top());
                w.pointer_down(secondary.center(), MouseButton::Left, cx);
                w.pointer_up(secondary.center(), MouseButton::Left, cx);
            }
            w.click("bulk-status-label", cx);
            assert!(w.try_find("bulk-status-choice-working").is_none());
            w.click("bulk-status-choice-high", cx);
            let board = table.read(cx);
            assert!(board.status.bulk.is_pending(priority, first));
            assert!(!board.status.bulk.is_pending(Uuid::from_u128(500), first));
        })
        .unwrap();
        cx.run_until_parked();

        for (revision, value) in [(2, Some("high")), (3, None)] {
            cx.update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                let board = table.read(cx);
                assert!(!board.pending && !board.reconcile && board.request.is_none());
                assert_eq!(board.selection, [first, second]);
                for item in [first, second] {
                    assert_eq!(
                        board.status.cell(item).unwrap().value.as_deref(),
                        Some("working")
                    );
                    let saved = board.selection_status_cell(priority, item).unwrap();
                    assert_eq!((saved.revision, saved.value.as_deref()), (revision, value));
                }
                if value.is_some() {
                    w.click("bulk-status-label", cx);
                    w.click("bulk-status-clear", cx);
                }
            })
            .unwrap();
            cx.run_until_parked();
        }
        assert_eq!(writes.get(), 4);
    }

    fn windowed_bulk_chooser(cx: &mut TestAppContext, uncertain: bool) {
        let [first, second, sibling, column] = [59, 61, 63, 500].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let layout = large_status_structure_with_counts(3, 0);
        let rows = [(59, 1, "Ink"), (61, 1, "Sketch"), (63, 1, "Paper")];
        let writes = Rc::new(Cell::new(0));
        let before = cx
            .update_window(handle, |_, w, cx| {
                cx.set_reduce_motion(true);
                table.update(cx, |board, cx| {
                    let initial = status_window(0, &rows, "working", "working");
                    board.read = layout.clone();
                    board.mount_snapshot(
                        Some((initial.columns.clone(), None)),
                        Some(initial),
                        w,
                        cx,
                    );
                    let outcomes = [(59, 2, "Ink"), (61, 2, "Sketch")]
                        .into_iter()
                        .enumerate()
                        .map(|(offset, row)| {
                            let item = Uuid::from_u128(row.0);
                            let edit = StatusEdit {
                                revision: 1,
                                value: Some("done".into()),
                                operation_id: None,
                            };
                            let (result, label) = if uncertain && item == second {
                                (Err(EditError::Transport), "working")
                            } else {
                                (
                                    Ok(StatusCell {
                                        item_id: item,
                                        revision: 2,
                                        value: edit.value.clone(),
                                    }),
                                    "done",
                                )
                            };
                            (
                                (column, item, edit),
                                result,
                                status_window(offset, &[row], label, "working"),
                            )
                        })
                        .collect();
                    board.binding = session::Session::with_windowed_status_steps_for_tests(
                        layout,
                        outcomes,
                        None,
                        writes.clone(),
                        None,
                    );
                });
                w.render_frame(cx);
                w.click(format!("check-{first}"), cx);
                w.click(format!("check-{second}"), cx);
                w.click("add-input-g-b", cx);
                w.input("Draft stays", cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-24.),
                    )),
                    cx,
                );
                let board = table.read(cx);
                let before = (
                    board.rows[&sibling].entity_id(),
                    board.scroll.offset(),
                    w.find(format!("row-{sibling}")).bounds().origin
                        - w.find("content-scroll").bounds().origin,
                );
                assert!(before.1.y < gpui_kit::px(0.));
                assert!(board.request.is_none());
                w.click("bulk-status-column", cx);
                let choose_column = w
                    .within("popup-menu")
                    .find_by_label("Status")
                    .bounds()
                    .center();
                w.pointer_down(choose_column, MouseButton::Left, cx);
                w.pointer_up(choose_column, MouseButton::Left, cx);
                w.click("bulk-status-label", cx);
                w.click("bulk-status-choice-done", cx);
                assert!(table.read(cx).status.bulk.active());
                before
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 2);
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(!board.pending && !board.reconcile && !board.status.failed);
            assert!(board.request.is_none());
            assert_eq!(board.selection, [first, second]);
            assert_eq!(board.rows[&sibling].entity_id(), before.0);
            assert_eq!(board.scroll.offset(), before.1);
            assert_eq!(
                w.find(format!("row-{sibling}")).bounds().origin
                    - w.find("content-scroll").bounds().origin,
                before.2
            );
            assert_eq!(w.find("add-input-g-b").value(), Some("Draft stays"));
            assert_eq!(board.status.cell(first).unwrap().revision, 2);
            assert_eq!(
                board.status.cell(first).unwrap().value.as_deref(),
                Some("done")
            );
            assert_eq!(board.status.cell(second).unwrap().revision, 2);
            assert_eq!(
                board.status.cell(second).unwrap().value.as_deref(),
                Some(if uncertain { "working" } else { "done" })
            );
            assert_eq!(board.status.cell(sibling).unwrap().revision, 1);
            if uncertain {
                assert_eq!(board.status.bulk.failures.len(), 1);
                assert_eq!(board.status.bulk.failures[0].item, second);
                assert!(board.status.bulk.failures[0].reviewed);
                assert_ne!(
                    w.find(format!("bulk-status-retry-{second}")).disabled(),
                    Some(true)
                );
            } else {
                assert!(board.status.bulk.failures.is_empty());
                assert!(board.status.notice.is_none());
                w.click("bulk-status-label", cx);
                w.click("bulk-status-choice-done", cx);
                assert!(!table.read(cx).pending);
            }
        })
        .unwrap();
        assert_eq!(writes.get(), 2);
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum InterruptedStatus {
        Committed,
        RolledBack,
        Rewritten,
    }

    fn check_interrupted_bulk_status(cx: &mut TestAppContext, outcome: InterruptedStatus) {
        let [first, second, sibling, column] = [59, 61, 63, 500].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let layout = large_status_structure_with_counts(3, 0);
        let mut rows = vec![(59, 1, "Ink"), (61, 1, "Sketch"), (63, 1, "Paper")];
        rows.extend((200..245).map(|id| (id, 1, "Later item")));
        let writes = Rc::new(Cell::new(0));
        let last_operation = Rc::new(Cell::new(None));
        let edit = |revision| StatusEdit {
            revision,
            value: Some("done".into()),
            operation_id: None,
        };
        let saved = |item_id, revision| StatusCell {
            item_id,
            revision,
            value: Some("done".into()),
        };
        let retry = format!("bulk-status-retry-{second}");
        let before = cx
            .update_window(handle, |_, w, cx| {
                cx.set_reduce_motion(true);
                table.update(cx, |board, cx| {
                    let initial = status_window(0, &rows, "working", "working");
                    board.read = layout.clone();
                    board.mount_snapshot(
                        Some((initial.columns.clone(), None)),
                        Some(initial),
                        w,
                        cx,
                    );
                    board.binding = session::Session::with_windowed_status_steps_for_tests(
                        layout,
                        vec![
                            (
                                (column, first, edit(1)),
                                Ok(saved(first, 2)),
                                status_window(0, &[(59, 2, "Ink")], "done", "working"),
                            ),
                            (
                                (column, second, edit(1)),
                                Err(EditError::Transport),
                                status_window(99, &[(61, 1, "Sketch")], "working", "working"),
                            ),
                        ],
                        None,
                        writes.clone(),
                        Some(last_operation.clone()),
                    );
                });
                w.render_frame(cx);
                w.click(format!("check-{first}"), cx);
                w.click(format!("check-{second}"), cx);
                w.click("add-input-g-b", cx);
                w.input("Draft stays", cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-24.),
                    )),
                    cx,
                );
                let board = table.read(cx);
                let before = (board.rows[&sibling].entity_id(), board.scroll.offset());
                assert!(before.1.y < gpui_kit::px(0.));
                w.click("bulk-status-column", cx);
                let column = w
                    .within("popup-menu")
                    .find_by_label("Status")
                    .bounds()
                    .center();
                w.pointer_down(column, MouseButton::Left, cx);
                w.pointer_up(column, MouseButton::Left, cx);
                w.click("bulk-status-label", cx);
                w.click("bulk-status-choice-done", cx);
                before
            })
            .unwrap();
        cx.run_until_parked();
        let original_operation = last_operation.get().expect("tracked bulk write");
        assert!(!original_operation.is_nil());
        let committed = outcome != InterruptedStatus::RolledBack;
        let label = match outcome {
            InterruptedStatus::Committed => "done",
            InterruptedStatus::RolledBack => "working",
            InterruptedStatus::Rewritten => "stuck",
        };
        let final_label = if committed { label } else { "done" };
        let final_revision = if committed { 2 } else { 3 };
        let final_cell = StatusCell {
            item_id: second,
            revision: final_revision,
            value: Some(final_label.into()),
        };
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(!board.pending && !board.reconcile && !board.status.failed);
            assert!(!board.status.bulk.failures[0].reviewed);
            assert_eq!(
                board.status.bulk.failures[0].operation_id,
                original_operation
            );
            assert_eq!(board.status.cell(first).unwrap(), &saved(first, 2));
            assert_ne!(w.find(retry.clone()).disabled(), Some(true));
            w.click(retry.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 2);
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert_eq!(
                board.status.notice.as_deref(),
                Some("Could not review the current Status. Try again.")
            );
            assert_ne!(w.find(retry.clone()).disabled(), Some(true));
            table.update(cx, |board, _| {
                rows[0].1 = 2;
                rows[1].1 = 2;
                if committed {
                    rows.swap(1, 2);
                }
                let offset = if committed { 2 } else { 1 };
                let mut window = status_window(0, &rows, "working", "working");
                fixture_status(&mut window, first, "done");
                fixture_status(&mut window, second, label);
                let exact = status_window(offset, &rows[offset..=offset], label, "working");
                let groups = if committed {
                    vec![GroupSelection {
                        group_id: "g-b".into(),
                        board_revision: exact.board_revision,
                        view_revision: exact.view_revision,
                        search_revision: exact.search_revision,
                        items: exact.items.clone(),
                    }]
                } else {
                    Vec::new()
                };
                board.binding = session::Session::with_reconnected_status_for_tests(
                    if committed {
                        large_status_structure_with_counts(2, 1)
                    } else {
                        large_status_structure_with_counts(3, 0)
                    },
                    exact,
                    window,
                    groups,
                    (
                        (
                            column,
                            second,
                            StatusEdit {
                                operation_id: Some(original_operation),
                                ..edit(2)
                            },
                        ),
                        Ok(final_cell.clone()),
                        status_window(
                            offset,
                            &[(61, final_revision, "Sketch")],
                            final_label,
                            "working",
                        ),
                    ),
                    writes.clone(),
                );
            });
            w.click(retry.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            writes.get(),
            if outcome == InterruptedStatus::Committed {
                2
            } else {
                3
            }
        );
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(!board.pending && !board.reconcile && !board.status.failed);
            assert!(board.request.is_none());
            assert_eq!(board.selection, [first, second]);
            assert_eq!(board.selection_records[&second].revision, final_revision);
            assert_eq!(board.rows[&sibling].entity_id(), before.0);
            assert_eq!(board.scroll.offset(), before.1);
            assert_eq!(board.entries["g-b"].input.read(cx).value(), "Draft stays");
            assert_eq!(board.status.cell(first).unwrap(), &saved(first, 2));
            assert_eq!(board.status.cell(second).unwrap(), &final_cell);
            assert!(board.status.bulk.failures.is_empty());
            assert!(w.try_find(retry).is_none());
            if committed {
                assert_eq!(board.read.groups()[1].items()[0].id, second);
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn bulk_status_journal_survives_a_cold_restart_and_clears_after_retry(cx: &mut TestAppContext) {
        let [_, second, column] = [59, 61, 500].map(Uuid::from_u128);
        let layout = large_status_structure_with_counts(2, 0);
        let writes = Rc::new(Cell::new(0));
        let last_operation = Rc::new(Cell::new(None));
        let initial = status_window(
            0,
            &[(59, 1, "Ink"), (61, 1, "Sketch")],
            "working",
            "working",
        );
        let exact = status_window(0, &[(61, 1, "Sketch")], "working", "working");
        let edit = |revision, operation_id| StatusEdit {
            revision,
            value: Some("done".into()),
            operation_id,
        };
        let saved = StatusCell {
            item_id: second,
            revision: 2,
            value: Some("done".into()),
        };
        let session = session::Session::with_windowed_status_steps_for_tests(
            layout.clone(),
            vec![
                (
                    (column, second, edit(1, None)),
                    Err(EditError::Transport),
                    initial.clone(),
                ),
                (
                    (column, second, edit(1, None)),
                    Ok(saved.clone()),
                    status_window(0, &[(61, 2, "Sketch")], "done", "working"),
                ),
            ],
            Some(exact),
            writes.clone(),
            Some(last_operation.clone()),
        );
        let (handle, table) = visit_session_titles(cx, true, ["Ink", "Sketch"], session.clone());
        cx.update_window(handle, |_, w, cx| {
            cx.set_reduce_motion(true);
            table.update(cx, |board, cx| {
                board.mount_snapshot(
                    Some((initial.columns.clone(), initial.status.clone())),
                    Some(initial.clone()),
                    w,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            table.update(cx, |board, cx| {
                board.selection = vec![second];
                let target = board
                    .capture_selection_status(column)
                    .expect("selected status target");
                board.set_selection_status(target, Some("done".into()), w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        let operation = cx.update(|cx| {
            let board = table.read(cx);
            assert_eq!(board.status.bulk.failures.len(), 1);
            board.status.bulk.failures[0].operation_id
        });

        let (restarted, restarted_table) =
            visit_session_titles(cx, true, ["Ink", "Sketch"], session.clone());
        cx.update_window(restarted, |_, w, cx| {
            restarted_table.update(cx, |board, cx| {
                board.mount_snapshot(
                    Some((initial.columns.clone(), initial.status.clone())),
                    Some(initial.clone()),
                    w,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        let retry = format!("bulk-status-retry-{second}");
        cx.update_window(restarted, |_, w, cx| {
            w.render_frame(cx);
            let board = restarted_table.read(cx);
            assert_eq!(board.status.bulk.failures.len(), 1);
            assert_eq!(board.status.bulk.failures[0].item, second);
            assert_eq!(board.status.bulk.failures[0].column, column);
            assert_eq!(board.status.bulk.failures[0].value.as_deref(), Some("done"));
            assert_eq!(board.status.bulk.failures[0].operation_id, operation);
            assert!(board.selection.is_empty());
            assert_eq!(
                board.status.notice.as_deref(),
                Some("1 Status changes need review. Selection is kept.")
            );
            assert_ne!(w.find(retry.clone()).disabled(), Some(true));
            w.click(retry.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 2);
        cx.update_window(restarted, |_, w, cx| {
            w.render_frame(cx);
            let board = restarted_table.read(cx);
            assert!(board.status.bulk.failures.is_empty());
            assert!(w.try_find(retry).is_none());
            let accepted = board.status.cell(second).expect("accepted status cell");
            assert_eq!(accepted.value.as_deref(), Some("done"));
            assert_eq!(accepted.revision, 2);
        })
        .unwrap();

        let (fresh, fresh_table) = visit_session_titles(cx, true, ["Ink", "Sketch"], session);
        cx.update_window(fresh, |_, w, cx| {
            fresh_table.update(cx, |board, cx| {
                board.mount_snapshot(
                    Some((initial.columns.clone(), initial.status.clone())),
                    Some(initial),
                    w,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(fresh, |_, w, cx| {
            w.render_frame(cx);
            let board = fresh_table.read(cx);
            assert!(board.status.bulk.failures.is_empty());
            assert!(board.status.notice.is_none());
            assert!(w.try_find(format!("bulk-status-retry-{second}")).is_none());
            assert!(board.selection.is_empty());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn bulk_chooser_keeps_a_group_selected_across_an_unloaded_page(cx: &mut TestAppContext) {
        unloaded_bulk_chooser(cx, false);
    }

    #[gpui_kit::test]
    fn bulk_chooser_reviews_an_uncertain_unloaded_row_by_id(cx: &mut TestAppContext) {
        unloaded_bulk_chooser(cx, true);
    }

    #[gpui_kit::test]
    fn bulk_chooser_keeps_unloaded_rows_selected_after_an_automatic_group_move(
        cx: &mut TestAppContext,
    ) {
        bulk_chooser_moves_unloaded_rows(cx, false);
    }

    #[gpui_kit::test]
    fn bulk_chooser_checks_a_filtered_destination_before_its_later_rows_load(
        cx: &mut TestAppContext,
    ) {
        bulk_chooser_moves_unloaded_rows(cx, true);
    }

    fn bulk_chooser_moves_unloaded_rows(cx: &mut TestAppContext, whole_group: bool) {
        let [left, moved, column] = [59, 109, 500].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let search = if whole_group { "Source" } else { "" };
        let before_search = whole_group.then(|| Uuid::from_u128(1000));
        let after_search = whole_group.then(|| Uuid::from_u128(1001));
        let source_retained = usize::from(!whole_group);
        let destination_initial = 2 * source_retained;
        let renamed = "Renamed Source item";
        let before_rows: Vec<_> = (59..110).map(|id| (id, 1, "Source item")).collect();
        let mut first_page = status_window(0, &before_rows[..48], "working", "working");
        first_page.search_revision = before_search;
        if !whole_group {
            fixture_status(&mut first_page, left, "done");
        }
        let mut source = GroupSelection {
            group_id: "g-a".into(),
            board_revision: 7,
            view_revision: 1,
            search_revision: before_search,
            items: status_window(0, &before_rows, "working", "working").items,
        };
        let selected: Vec<_> = source.items.iter().map(|row| row.id).collect();
        cx.update_window(handle, |_, w, cx| {
            cx.set_reduce_motion(true);
            table.update(cx, |board, cx| {
                board.read = large_status_structure_with_counts(51, destination_initial)
                    .with_search_revision(before_search);
                board.result_search = search.into();
                board.mount_snapshot(
                    Some((first_page.columns.clone(), None)),
                    Some(first_page),
                    w,
                    cx,
                );
                board.binding =
                    session::Session::with_group_selection_for_tests(Ok(source.clone()));
                board.entries["g-b"]
                    .input
                    .update(cx, |input, cx| input.set_value("Draft stays", w, cx));
            });
            w.render_frame(cx);
            w.click("check-group-g-a", cx);
        })
        .unwrap();
        cx.run_until_parked();

        source.items.truncate(source_retained);
        source.search_revision = after_search;
        let destination_first = (201, 1, "Destination first");
        let destination_last = (202, 1, "Destination last");
        let mut after_rows = Vec::new();
        if !whole_group {
            after_rows.extend([before_rows[0], destination_first]);
        }
        let moved_start = after_rows.len();
        after_rows.extend((59 + source_retained as u128..109).map(|id| (id, 2, "Source item")));
        let moved_last = after_rows.len();
        after_rows.push((109, 3, renamed));
        if !whole_group {
            after_rows.push(destination_last);
        }
        let window = |offset, rows: &[(u128, i64, &str)]| {
            let mut read = status_window(offset, rows, "done", "working");
            read.search_revision = after_search;
            read
        };
        let steps = after_rows[moved_start..=moved_last]
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let item_id = Uuid::from_u128(row.0);
                (
                    (
                        column,
                        item_id,
                        StatusEdit {
                            revision: 1,
                            value: Some("done".into()),
                            operation_id: None,
                        },
                    ),
                    Ok(StatusCell {
                        item_id,
                        revision: row.1,
                        value: Some("done".into()),
                    }),
                    window(i + moved_start, &[*row]),
                )
            })
            .collect();
        let later_rows: Vec<_> = after_rows[48..]
            .iter()
            .copied()
            .chain((300..).map(|id| (id, 1, "Later Source item")))
            .take(48)
            .collect();
        let destination = GroupSelection {
            group_id: "g-b".into(),
            items: window(source_retained, &after_rows[source_retained..]).items,
            ..source.clone()
        };
        let destination_count = destination.items.len();
        let writes = Rc::new(Cell::new(0));
        let before = cx
            .update_window(handle, |_, w, cx| {
                assert_eq!(table.read(cx).selection, selected);
                assert_eq!(table.read(cx).loaded_item(moved_last), None);
                table.update(cx, |board, _| {
                    board.binding = session::Session::with_group_bulk_status_for_tests(
                        large_status_structure_with_counts(source_retained, destination_count)
                            .with_search_revision(after_search),
                        steps,
                        vec![source, destination],
                        vec![window(0, &after_rows[..48]), window(48, &later_rows)],
                        writes.clone(),
                        search,
                    );
                    board.request = None;
                });
                w.render_frame(cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-24.),
                    )),
                    cx,
                );
                let board = table.read(cx);
                let before = (board.rows[&left].entity_id(), board.scroll.offset());
                assert!(before.1.y < gpui_kit::px(0.));
                w.click("bulk-status-column", cx);
                let choose_column = w
                    .within("popup-menu")
                    .find_by_label("Status")
                    .bounds()
                    .center();
                w.pointer_down(choose_column, MouseButton::Left, cx);
                w.pointer_up(choose_column, MouseButton::Left, cx);
                w.click("bulk-status-label", cx);
                w.click("bulk-status-choice-done", cx);
                assert!(table.read(cx).status.bulk.active());
                before
            })
            .unwrap();
        cx.run_until_parked();

        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(!board.pending && !board.reconcile && !board.status.failed);
            assert!(board.request.is_none());
            assert_eq!(board.selection, selected);
            assert_eq!(board.read.groups()[0].item_count(), source_retained);
            assert_eq!(board.read.groups()[1].item_count(), destination_count);
            assert_eq!(board.loaded_item(0), Some(left));
            assert_eq!(board.loaded_item(1), Some(Uuid::from_u128(after_rows[1].0)));
            assert_eq!(
                board.loaded_item(47),
                Some(Uuid::from_u128(after_rows[47].0))
            );
            assert_eq!(board.loaded_item(moved_last), Some(moved));
            assert_eq!(board.rows[&left].entity_id(), before.0);
            assert_eq!(board.scroll.offset(), before.1);
            assert_eq!(board.entries["g-b"].input.read(cx).value(), "Draft stays");
            assert_eq!(board.selection_records[&moved].revision, 3);
            assert_eq!(board.selection_records[&moved].title, renamed);
            assert_eq!(
                board.status.cell(moved).unwrap().value.as_deref(),
                Some("done")
            );
            let checkbox = w.find("check-group-g-b");
            assert_eq!(checkbox.checked(), Some(whole_group));
            assert_eq!(checkbox.indeterminate(), Some(!whole_group));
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
        cx.update_window(handle, |_, _, cx| {
            let board = table.read(cx);
            assert_eq!(board.loaded_item(moved_last), Some(moved));
            if !whole_group {
                assert_eq!(
                    board.loaded_item(moved_last + 1),
                    Some(Uuid::from_u128(destination_last.0))
                );
            }
            assert_eq!(board.selection, selected);
        })
        .unwrap();
        assert_eq!(writes.get(), 51 - source_retained);
    }

    fn fixture_status(window: &mut TableWindow, item: Uuid, label: &str) {
        let status = window.status.as_mut().unwrap();
        status
            .cells
            .iter_mut()
            .find(|cell| cell.item_id == item)
            .unwrap()
            .value = Some(label.into());
        window
            .columns
            .cells
            .iter_mut()
            .find(|cell| (cell.column_id, cell.item_id) == (status.column_id, item))
            .unwrap()
            .value = CellValue::Status(Some(label.into()));
    }

    fn unloaded_bulk_chooser(cx: &mut TestAppContext, uncertain: bool) {
        let [first, sibling, unloaded, column] = [59, 60, 107, 500].map(Uuid::from_u128);
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let layout = large_status_structure_with_counts(49, 0);
        let mut rows: Vec<_> = (59..108).map(|id| (id, 1, "Group item")).collect();
        let mut initial = status_window(0, &rows[..48], "done", "working");
        fixture_status(&mut initial, first, "working");
        let mut group = GroupSelection {
            group_id: "g-a".into(),
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: status_window(0, &rows, "done", "working").items,
        };
        cx.update_window(handle, |_, w, cx| {
            cx.set_reduce_motion(true);
            table.update(cx, |board, cx| {
                board.read = layout.clone();
                board.mount_snapshot(Some((initial.columns.clone(), None)), Some(initial), w, cx);
                board.binding = session::Session::with_group_selection_for_tests(Ok(group.clone()));
                board.entries["g-b"]
                    .input
                    .update(cx, |input, cx| input.set_value("Draft stays", w, cx));
            });
            w.render_frame(cx);
            w.click("check-group-g-a", cx);
        })
        .unwrap();
        cx.run_until_parked();

        let selection: Vec<_> = group.items.iter().map(|row| row.id).collect();
        rows[0].1 = 2;
        rows[48].1 = 2;
        group.items[0].revision = 2;
        group.items[48].revision = 2;
        let later_rows: Vec<_> = std::iter::once(rows[48])
            .chain((200..247).map(|id| (id, 1, "Later item")))
            .collect();
        let mut later = status_window(48, &later_rows, "working", "working");
        if !uncertain {
            fixture_status(&mut later, unloaded, "done");
        }
        let writes = Rc::new(Cell::new(0));
        let before = cx
            .update_window(handle, |_, w, cx| {
                assert_eq!(table.read(cx).selection, selection);
                assert_eq!(table.read(cx).loaded_item(48), None);
                assert!(table.read(cx).status.cell(unloaded).is_none());
                table.update(cx, |board, _| {
                    let steps = [(first, 0), (unloaded, 48)]
                        .into_iter()
                        .map(|(item, offset)| {
                            let edit = StatusEdit {
                                revision: 1,
                                value: Some("done".into()),
                                operation_id: None,
                            };
                            let (outcome, label) = if uncertain && item == unloaded {
                                (Err(EditError::Transport), "working")
                            } else {
                                (
                                    Ok(StatusCell {
                                        item_id: item,
                                        revision: 2,
                                        value: edit.value.clone(),
                                    }),
                                    "done",
                                )
                            };
                            (
                                (column, item, edit),
                                outcome,
                                status_window(offset, &rows[offset..=offset], label, "working"),
                            )
                        })
                        .collect();
                    board.binding = session::Session::with_group_bulk_status_for_tests(
                        layout,
                        steps,
                        vec![group],
                        vec![status_window(0, &rows[..48], "done", "working"), later],
                        writes.clone(),
                        "",
                    );
                    board.request = None;
                });
                w.render_frame(cx);
                assert_eq!(w.find("check-group-g-a").checked(), Some(true));
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-24.),
                    )),
                    cx,
                );
                let board = table.read(cx);
                let before = (board.rows[&sibling].entity_id(), board.scroll.offset());
                assert!(before.1.y < gpui_kit::px(0.));
                w.click("bulk-status-column", cx);
                let choose_column = w
                    .within("popup-menu")
                    .find_by_label("Status")
                    .bounds()
                    .center();
                w.pointer_down(choose_column, MouseButton::Left, cx);
                w.pointer_up(choose_column, MouseButton::Left, cx);
                w.click("bulk-status-label", cx);
                w.click("bulk-status-choice-done", cx);
                assert!(table.read(cx).status.bulk.active());
                before
            })
            .unwrap();
        cx.run_until_parked();

        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let board = table.read(cx);
            assert!(!board.pending && !board.reconcile && !board.status.failed);
            assert!(board.request.is_none());
            assert_eq!(board.selection, selection);
            assert_eq!(board.loaded_item(48), Some(unloaded));
            assert_eq!(board.selection_records[&unloaded].revision, 2);
            assert_eq!(board.rows[&sibling].entity_id(), before.0);
            assert_eq!(board.scroll.offset(), before.1);
            assert_eq!(board.entries["g-b"].input.read(cx).value(), "Draft stays");
            assert_eq!(w.find("check-group-g-a").checked(), Some(true));
            assert_eq!(board.status.cell(first).unwrap().revision, 2);
            let cell = board.status.cell(unloaded).unwrap();
            assert_eq!(cell.revision, 2);
            assert_eq!(
                cell.value.as_deref(),
                Some(if uncertain { "working" } else { "done" })
            );
            if uncertain {
                assert!(board.status.bulk.failures[0].reviewed);
                assert_eq!(board.status.bulk.failures[0].name, "Group item");
                assert_ne!(
                    w.find(format!("bulk-status-retry-{unloaded}")).disabled(),
                    Some(true)
                );
            } else {
                assert!(board.status.bulk.failures.is_empty());
                w.click("bulk-status-label", cx);
                w.click("bulk-status-choice-done", cx);
                assert!(!table.read(cx).pending);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-1680.),
                    )),
                    cx,
                );
                w.render_frame(cx);
            }
        })
        .unwrap();
        if !uncertain {
            cx.run_until_parked();
            cx.update_window(handle, |_, _, cx| {
                let board = table.read(cx);
                assert_eq!(board.loaded_item(48), Some(unloaded));
                assert_eq!(
                    board.status.cell(unloaded).unwrap().value.as_deref(),
                    Some("done")
                );
                assert_eq!(board.selection, selection);
            })
            .unwrap();
        }
        assert_eq!(writes.get(), 2);
    }

    #[gpui_kit::test]
    fn pending_bulk_cells_keep_table_geometry_and_independent_progress(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(accepted(None, 1), cx);
                table.selection = vec![Uuid::from_u128(59), Uuid::from_u128(61)];
                table.status.bulk.chosen = Some(Uuid::from_u128(500));
            });
            w.render_frame(cx);
            let scroll = w.find("content-scroll").bounds();
            let row = w.find(format!("row-{}", Uuid::from_u128(59))).bounds();
            let (batch, targets, generation) = table.update(cx, |table, cx| {
                let capture = table
                    .capture_selection_status(Uuid::from_u128(500))
                    .unwrap();
                let (batch, targets) = table
                    .begin_selection_status(&capture, &Some("done".into()), cx)
                    .unwrap();
                (batch, targets, capture.generation)
            });
            w.render_frame(cx);
            assert_eq!(w.find("content-scroll").bounds(), scroll);
            assert_eq!(w.find(format!("row-{}", Uuid::from_u128(59))).bounds(), row);
            assert_eq!(w.find("bulk-status-label").label(), Some("Choose label"));
            assert!(w.try_find("status-notice").is_none());
            assert!(table.read(cx).status.is_saving());
            assert!(
                !w.find(format!("status-{}", targets[0].item))
                    .label()
                    .unwrap()
                    .contains("Saving")
            );
            table.update(cx, |table, cx| {
                table.finish_selection_status_item(
                    batch,
                    targets[0],
                    Some("done".into()),
                    Ok(StatusCell {
                        item_id: targets[0].item,
                        revision: 2,
                        value: Some("done".into()),
                    }),
                    batch,
                    cx,
                );
            });
            w.render_frame(cx);
            assert!(
                !w.find(format!("status-{}", targets[0].item))
                    .label()
                    .unwrap()
                    .contains("Saving")
            );
            assert!(
                !w.find(format!("status-{}", targets[1].item))
                    .label()
                    .unwrap()
                    .contains("Saving")
            );
            table.update(cx, |table, cx| {
                table.finish_selection_status_item(
                    batch,
                    targets[1],
                    Some("done".into()),
                    Ok(StatusCell {
                        item_id: targets[1].item,
                        revision: 2,
                        value: Some("done".into()),
                    }),
                    batch,
                    cx,
                );
                table.finish_selection_status(batch, generation, None, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find("bulk-status-label").label(), Some("Choose label"));
            assert_eq!(table.read(cx).selection.len(), 2);
            assert!(table.read(cx).status.bulk.failures.is_empty());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn hidden_selection_uses_known_item_baselines_and_partial_success_retains_failure(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| table.status.accept(accepted(None, 1), cx));
            w.render_frame(cx);
            w.click(format!("check-{}", Uuid::from_u128(59)), cx);
            w.click(format!("check-{}", Uuid::from_u128(61)), cx);
            w.click("add-input-g-b", cx);
            w.input("Draft stays", cx);
            let original_rows = table
                .read(cx)
                .rows
                .iter()
                .map(|(id, row)| (*id, row.entity_id()))
                .collect::<HashMap<_, _>>();
            table.update(cx, |table, cx| {
                table.result_search = "ink".into();
                table.view_filters.status_values = vec!["working".into()];
                let captured = table
                    .capture_selection_status(Uuid::from_u128(500))
                    .unwrap();
                assert_eq!(captured.cells.len(), 2);
                table.status.accept(accepted(Some("working"), 2), cx);
                let (batch, changed) = table
                    .begin_selection_status(&captured, &Some("done".into()), cx)
                    .unwrap();
                assert_eq!(
                    changed
                        .iter()
                        .map(|target| target.revision)
                        .collect::<Vec<_>>(),
                    [1, 1]
                );
                table.finish_selection_status_item(
                    batch,
                    changed[0],
                    Some("done".into()),
                    Ok(StatusCell {
                        item_id: changed[0].item,
                        revision: 3,
                        value: Some("done".into()),
                    }),
                    batch,
                    cx,
                );
                assert!(
                    !table
                        .status
                        .bulk
                        .is_pending(changed[0].column, changed[0].item)
                );
                assert!(
                    table
                        .status
                        .bulk
                        .is_pending(changed[1].column, changed[1].item)
                );
                table.finish_selection_status_item(
                    batch,
                    changed[1],
                    Some("done".into()),
                    Err(EditError::Transport),
                    batch,
                    cx,
                );
                table.finish_selection_status(
                    batch,
                    captured.generation,
                    Some(Ok(accepted(Some("working"), 2))),
                    cx,
                );
                assert_eq!(
                    table.status.accepted.as_ref().unwrap().cells[0]
                        .value
                        .as_deref(),
                    Some("done")
                );
                assert_eq!(table.status.bulk.failures.len(), 1);
                assert_eq!(table.status.bulk.failures[0].item, Uuid::from_u128(61));
                assert!(table.status.bulk.failures[0].reviewed);
                assert!(!table.status.failed);
            });
            w.render_frame(cx);
            assert!(
                w.try_find(format!("item-{}", Uuid::from_u128(61)))
                    .is_none()
            );
            assert_eq!(table.read(cx).selection.len(), 2);
            assert_eq!(
                table.read(cx).entries["g-b"].input.read(cx).value(),
                "Draft stays"
            );
            assert!(
                table
                    .read(cx)
                    .rows
                    .iter()
                    .all(|(id, row)| original_rows[id] == row.entity_id())
            );
            assert_ne!(
                w.find(format!("bulk-status-retry-{}", Uuid::from_u128(61)))
                    .disabled(),
                Some(true)
            );
            assert!(
                table.read(cx).status.request.is_none(),
                "recovery does not replay writes"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn failed_recovery_can_be_reviewed_and_stale_completions_do_not_apply(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(accepted(None, 1), cx);
                table.selection = vec![item];
                let captured = table
                    .capture_selection_status(Uuid::from_u128(500))
                    .unwrap();
                let (batch, changed) = table
                    .begin_selection_status(&captured, &Some("done".into()), cx)
                    .unwrap();
                table.finish_selection_status_item(
                    Uuid::new_v4(),
                    changed[0],
                    Some("done".into()),
                    Ok(StatusCell {
                        item_id: item,
                        revision: 9,
                        value: Some("done".into()),
                    }),
                    batch,
                    cx,
                );
                assert_eq!(table.status.accepted.as_ref().unwrap().cells[0].revision, 1);
                table.finish_selection_status_item(
                    batch,
                    changed[0],
                    Some("done".into()),
                    Err(EditError::Transport),
                    batch,
                    cx,
                );
                table.finish_selection_status(
                    batch,
                    captured.generation,
                    Some(Err(EditError::Transport)),
                    cx,
                );
                assert!(!table.status.failed);
                assert!(!table.status.bulk.failures[0].reviewed);
            });
            w.render_frame(cx);
            assert_ne!(
                w.find(format!("bulk-status-retry-{item}")).disabled(),
                Some(true)
            );
            assert!(w.try_find("reload-status").is_none());
            table.update(cx, |table, cx| {
                table.finish_status_read(
                    table.status.generation,
                    Ok(accepted(Some("working"), 2)),
                    cx,
                );
                assert!(table.status.bulk.failures[0].reviewed);
                assert!(table.status.request.is_none());
                let mut stale = table
                    .capture_selection_status(Uuid::from_u128(500))
                    .unwrap();
                stale.generation = Uuid::new_v4();
                assert!(table.begin_selection_status(&stale, &None, cx).is_none());
            });
            w.render_frame(cx);
            assert_ne!(
                w.find(format!("bulk-status-retry-{item}")).disabled(),
                Some(true)
            );
        })
        .unwrap();
    }
}

#[derive(Clone)]
struct SelectionTarget {
    generation: Uuid,
    column: Uuid,
    cells: Vec<SelectionCell>,
    operation_id: Option<Uuid>,
}

#[derive(Clone)]
enum SelectionCell {
    Known(StatusCell),
    Uncached { item: Uuid, revision: i64 },
}

struct Failure {
    column: Uuid,
    item: Uuid,
    revision: i64,
    operation_id: Uuid,
    name: String,
    value: Option<String>,
    label: String,
    error: EditError,
    reviewed: bool,
}

/// One unresolved bulk Status write survives a client restart until it is
/// reviewed. The original operation id is retained so a retry remains idempotent.
#[derive(Serialize, Deserialize)]
struct StoredFailure {
    column: Uuid,
    item: Uuid,
    revision: i64,
    operation_id: Uuid,
    name: String,
    value: Option<String>,
    label: String,
    conflict: bool,
}

impl StoredFailure {
    fn valid(&self) -> bool {
        !self.column.is_nil()
            && !self.item.is_nil()
            && self.revision >= 1
            && !self.operation_id.is_nil()
            && !self.label.is_empty()
    }
}

async fn write_selection_status(
    binding: &session::Session,
    board: Uuid,
    target: Target,
    value: Option<String>,
    operation_id: Uuid,
    executor: &BackgroundExecutor,
) -> Result<StatusCell, EditError> {
    session::set_status(
        binding,
        board,
        target.column,
        target.item,
        &StatusEdit {
            revision: target.revision,
            value,
            operation_id: Some(operation_id),
        },
        executor,
    )
    .await
}

fn typed_status(cell: &TypedCell) -> Option<StatusCell> {
    let CellValue::Status(value) = &cell.value else {
        return None;
    };
    Some(StatusCell {
        item_id: cell.item_id,
        revision: cell.revision,
        value: value.clone(),
    })
}

async fn read_selection_status(
    binding: &session::Session,
    board: Uuid,
    target: Target,
    query: Option<&boardcraft_client::TableViewQuery>,
) -> Result<(StatusCell, SavedItem), EditError> {
    let window = if let Some(query) = query {
        let proof = boardcraft_client::TableViewQuery::preview(
            query.view_id,
            boardcraft_client::ViewSettings::default(),
        );
        session::read_projected_table_item(binding, board, &proof, target.item).await?
    } else {
        session::projected_table_item(binding, board, target.item, "", &ViewFilters::default())
            .await?
    };
    selection_status_proof(&window, target).ok_or(EditError::Conflict)
}

fn selection_status_proof(window: &TableWindow, target: Target) -> Option<(StatusCell, SavedItem)> {
    let [row] = window.items.as_slice() else {
        return None;
    };
    let cell = window
        .status
        .as_ref()
        .filter(|status| status.column_id == target.column)
        .and_then(|status| {
            status
                .cells
                .iter()
                .find(|cell| cell.item_id == row.id)
                .cloned()
        })
        .or_else(|| {
            window
                .columns
                .cells
                .iter()
                .find(|cell| cell.column_id == target.column && cell.item_id == row.id)
                .and_then(typed_status)
        });
    let cell = cell.filter(|cell| {
        row.id == target.item && cell.revision == row.revision && cell.revision >= target.revision
    })?;
    Some((cell, row.clone()))
}

impl BulkStatus {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            chosen: None,
            chooser: cx.focus_handle().tab_stop(true),
            trigger: cx.focus_handle().tab_stop(true),
            initial: cx.focus_handle().tab_stop(true),
            open: Rc::new(Cell::new(false)),
            baseline: Rc::new(RefCell::new(None)),
            active: None,
            batch: Uuid::new_v4(),
            pending: HashSet::new(),
            failures: Vec::new(),
            journal_key: None,
            journal_raw: None,
            journal_loaded: false,
            journal_pending: false,
            journal_dirty: false,
            journal_unavailable: false,
        }
    }

    fn stored_failures(&self) -> Vec<StoredFailure> {
        let mut stored = self
            .failures
            .iter()
            .map(|failure| StoredFailure {
                column: failure.column,
                item: failure.item,
                revision: failure.revision,
                operation_id: failure.operation_id,
                name: failure.name.clone(),
                value: failure.value.clone(),
                label: failure.label.clone(),
                conflict: failure.error == EditError::Conflict,
            })
            .collect::<Vec<_>>();
        stored.sort_by_key(|failure| (failure.column, failure.item));
        stored
    }

    fn journal_value(&self) -> Option<String> {
        (!self.failures.is_empty())
            .then(|| serde_json::to_string(&self.stored_failures()).ok())
            .flatten()
    }

    fn restore_journal(&mut self, raw: &str) -> Result<(), ()> {
        let stored: Vec<StoredFailure> = serde_json::from_str(raw).map_err(|_| ())?;
        let mut seen = HashSet::new();
        let mut restored = Vec::with_capacity(stored.len());
        for failure in stored {
            if !failure.valid() || !seen.insert((failure.column, failure.item)) {
                return Err(());
            }
            if self
                .failures
                .iter()
                .any(|current| (current.column, current.item) == (failure.column, failure.item))
            {
                continue;
            }
            restored.push(Failure {
                column: failure.column,
                item: failure.item,
                revision: failure.revision,
                operation_id: failure.operation_id,
                name: failure.name,
                value: failure.value,
                label: failure.label,
                error: if failure.conflict {
                    EditError::Conflict
                } else {
                    EditError::Transport
                },
                reviewed: false,
            });
        }
        self.failures.extend(restored);
        Ok(())
    }

    pub(super) fn active(&self) -> bool {
        self.active.is_some()
    }
    #[cfg(test)]
    pub(super) fn is_pending(&self, column: Uuid, item: Uuid) -> bool {
        self.active == Some(column) && self.pending.contains(&item)
    }
    pub(super) fn notice(&self) -> Option<String> {
        (!self.failures.is_empty()).then(|| {
            format!(
                "{} Status changes need review. Selection is kept.",
                self.failures.len()
            )
        })
    }
    pub(super) fn review(&mut self, read: &StatusTable) {
        self.failures.retain_mut(|failure| {
            if failure.column != read.column_id {
                return true;
            }
            if let Some(cell) = read
                .cells
                .iter()
                .find(|cell| cell.item_id == failure.item && cell.revision >= failure.revision)
            {
                failure.reviewed = true;
                return cell.value != failure.value;
            }
            failure.reviewed = false;
            true
        });
    }
    fn review_cell(&mut self, column: Uuid, cell: &StatusCell) {
        if let Some(failure) = self.failures.iter_mut().find(|failure| {
            (failure.column, failure.item) == (column, cell.item_id)
                && cell.revision >= failure.revision
        }) {
            failure.reviewed = true;
            if cell.value == failure.value {
                self.clear_failure(column, cell.item_id);
            }
        }
    }
    pub(super) fn clear_failure(&mut self, column: Uuid, item: Uuid) {
        self.failures
            .retain(|failure| (failure.column, failure.item) != (column, item));
    }
}

impl Table {
    pub(in crate::groups) fn reset_bulk_status_choice(&mut self) {
        self.status.bulk.chosen = None;
        self.status.bulk.open.set(false);
        self.status.bulk.baseline.replace(None);
    }

    fn bulk_status_journal_key(&self) -> Option<String> {
        let actor = self.columns.accepted.as_ref()?.actor_id;
        (!actor.is_nil()).then(|| format!("bulk-status:{actor}:{}", self.board))
    }

    /// Read the retained bulk write before the board offers its Retry controls.
    pub(in crate::groups) fn discover_bulk_status_journal(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.bulk_status_journal_key() else {
            return;
        };
        if self.status.bulk.journal_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.status.bulk.journal_key = Some(key.clone());
        self.status.bulk.journal_raw = None;
        self.status.bulk.journal_loaded = false;
        self.status.bulk.journal_pending = false;
        self.status.bulk.journal_dirty = false;
        self.status.bulk.journal_unavailable = false;
        self.status.bulk.failures.clear();
        self.status.notice = None;
        let binding = self.binding.clone();
        cx.spawn(async move |table, cx| {
            let result = binding.read_cell_draft(key.clone()).await;
            let _ = table.update(cx, |table, cx| {
                if table.status.bulk.journal_key.as_deref() != Some(key.as_str()) {
                    return;
                }
                table.status.bulk.journal_loaded = true;
                match result {
                    Ok(raw) => {
                        if let Some(raw) = raw.as_deref()
                            && table.status.bulk.restore_journal(raw).is_err()
                        {
                            table.status.bulk.journal_unavailable = true;
                        }
                        table.status.bulk.journal_raw = raw;
                    }
                    Err(()) => table.status.bulk.journal_unavailable = true,
                }
                table.status.notice = table.status.bulk.notice();
                table.sync_bulk_status_journal(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A batch that fails after an accepted write stays on this device until it
    /// has been reviewed, even when the client is closed and reopened.
    pub(in crate::groups) fn sync_bulk_status_journal(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.bulk_status_journal_key() else {
            return;
        };
        if self.status.bulk.journal_key.as_deref() != Some(key.as_str())
            || !self.status.bulk.journal_loaded
            || self.status.bulk.journal_unavailable
        {
            return;
        }
        if self.status.bulk.journal_pending {
            self.status.bulk.journal_dirty = true;
            return;
        }
        let wanted = self.status.bulk.journal_value();
        if wanted == self.status.bulk.journal_raw {
            return;
        }
        let expected = self.status.bulk.journal_raw.clone();
        let binding = self.binding.clone();
        self.status.bulk.journal_pending = true;
        cx.spawn(async move |table, cx| {
            let result = binding
                .update_cell_draft(key.clone(), expected, wanted.clone())
                .await;
            let _ = table.update(cx, |table, cx| {
                if table.status.bulk.journal_key.as_deref() != Some(key.as_str()) {
                    return;
                }
                table.status.bulk.journal_pending = false;
                match result {
                    Ok(true) => {
                        table.status.bulk.journal_raw = wanted;
                        table.status.bulk.journal_unavailable = false;
                    }
                    _ => table.status.bulk.journal_unavailable = true,
                }
                if table.status.bulk.journal_dirty {
                    table.status.bulk.journal_dirty = false;
                    table.sync_bulk_status_journal(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn bulk_status_is_primary(&self, column: Uuid) -> bool {
        self.status
            .snapshot()
            .is_some_and(|status| status.column_id == column)
    }

    fn bulk_status_column(&self, column: Uuid) -> bool {
        self.columns.accepted.as_ref().map_or_else(
            || self.bulk_status_is_primary(column),
            |read| {
                read.columns
                    .iter()
                    .any(|entry| entry.id == column && entry.kind == ColumnKind::Status)
            },
        )
    }

    fn selection_status_cell(&self, column: Uuid, item: Uuid) -> Option<StatusCell> {
        if self.bulk_status_is_primary(column) {
            self.status.cell(item).cloned()
        } else {
            self.accepted_value(column, item).and_then(typed_status)
        }
    }

    fn capture_selection_status(&self, column: Uuid) -> Option<SelectionTarget> {
        let windowed = self.read.is_structure();
        let cells: Option<Vec<_>> = self
            .selection
            .iter()
            .map(|id| {
                let recorded = self.selection_records.get(id).filter(|_| windowed);
                self.selection_status_cell(column, *id)
                    .filter(|cell| recorded.is_none_or(|row| cell.revision >= row.revision))
                    .map(SelectionCell::Known)
                    .or_else(|| {
                        recorded.map(|row| SelectionCell::Uncached {
                            item: row.id,
                            revision: row.revision,
                        })
                    })
            })
            .collect();
        Some(SelectionTarget {
            generation: self.status.generation,
            column,
            cells: cells?,
            operation_id: None,
        })
    }

    fn choose_bulk_status_column(
        &mut self,
        column: Option<Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || !self.read.is_editable()
            || column.is_some_and(|id| !self.bulk_status_column(id))
        {
            return;
        }
        self.status.bulk.chosen = column;
        self.status.bulk.open.set(false);
        self.status.bulk.baseline.replace(None);
        if let Some(column) = column {
            if self.status.choices(column).is_none() {
                self.load_secondary_status_palettes(w, cx);
            }
            self.status.bulk.trigger.focus(w, cx);
        } else {
            self.status.bulk.chooser.focus(w, cx);
        }
        cx.notify();
    }

    fn open_bulk_status_columns(
        &mut self,
        columns: Vec<(Uuid, String)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = self.status.bulk.chosen;
        let owner = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let owner = owner.clone();
            let column_ids = columns.iter().map(|(id, _)| *id).collect::<Vec<_>>();
            let selected = column_ids
                .iter()
                .position(|id| Some(*id) == chosen)
                .map_or(0, |index| index + 1);
            let options =
                std::iter::once((key("bulk-status-column-default"), "Change label…".into())).chain(
                    columns.iter().map(|(id, title)| {
                        (key(format!("bulk-status-column-{id}")), title.clone())
                    }),
                );
            let choices = RadioGroup::new("bulk-status-column-choices")
                .children(options.map(|(id, title)| {
                    Radio::new(id)
                        .label(title)
                        .w_full()
                        .min_h(rems(2.875))
                        .flex_row_reverse()
                        .items_center()
                }))
                .selected_index(Some(selected))
                .on_change(move |index, w, cx| {
                    let column = index
                        .checked_sub(1)
                        .and_then(|index| column_ids.get(index))
                        .copied();
                    w.close_dialog(cx);
                    _ = owner.update(cx, |table, cx| {
                        table.choose_bulk_status_column(column, w, cx)
                    });
                });
            dialog
                .centered()
                .w(gpui_kit::px(320.))
                .close_button(false)
                .overlay_closable(true)
                .child(
                    div()
                        .id("bulk-status-column-list")
                        .max_h(rems(19.))
                        .overflow_y_scroll()
                        .child(choices),
                )
        });
    }

    pub(in crate::groups) fn bulk_status_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let columns: Vec<_> = self.columns.accepted.as_ref().map_or_else(
            || {
                self.status
                    .snapshot()
                    .into_iter()
                    .map(|status| (status.column_id, status.title.clone()))
                    .collect()
            },
            |read| {
                read.columns
                    .iter()
                    .filter(|column| column.kind == ColumnKind::Status)
                    .map(|column| (column.id, column.title.clone()))
                    .collect()
            },
        );
        let selected = columns
            .iter()
            .find(|(id, _)| self.status.bulk.chosen == Some(*id));
        let chosen = selected.map(|(id, _)| *id);
        let title = selected
            .map_or("Change label…", |(_, title)| title.as_str())
            .to_owned();
        let disabled = self.busy()
            || self.status.bulk.active()
            || !self.read.is_editable()
            || self.status.loading
            || self.status.failed
            || columns.is_empty();
        let view = cx.weak_entity();
        let chooser = Button::new("bulk-status-column")
            .label(title)
            .accessibility_label("Bulk edit status column")
            .track_focus(&self.status.bulk.chooser)
            .small()
            .w(rems(if self.presentation.is_touch() {
                8.
            } else {
                9.5
            }))
            // DropdownMenu's Popover wrapper is intrinsically sized; a percent
            // height resolves against its text, not the selection bar. Fill the
            // shared 70px bar's inner height explicitly (one border pixel each side).
            .h(rems(4.25))
            .rounded_none()
            .disabled(disabled);
        let chooser = if self.presentation.is_touch() {
            chooser
                .on_click(cx.listener(move |table, _, w, cx| {
                    table.open_bulk_status_columns(columns.clone(), w, cx);
                }))
                .into_any_element()
        } else {
            let owner = view.clone();
            chooser
                .icon(IconName::ChevronDown)
                .dropdown_menu(move |mut menu, _, _| {
                    let options = std::iter::once((None, "Change label…".to_owned()))
                        .chain(columns.iter().map(|(id, title)| (Some(*id), title.clone())));
                    for (column, title) in options {
                        let owner = owner.clone();
                        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                            _ = owner.update(cx, |table, cx| {
                                table.choose_bulk_status_column(column, w, cx)
                            });
                        }));
                    }
                    menu
                })
                .into_any_element()
        };
        let mut controls = div()
            .flex()
            .items_start()
            .h_full()
            .flex_shrink_0()
            .child(chooser);
        let Some(column) = chosen else {
            return controls.into_any_element();
        };
        let prompt = Button::new("bulk-status-label")
            .label(if self.status.secondary_loading.contains(&column) {
                "Loading labels…"
            } else {
                "Choose label"
            })
            .track_focus(&self.status.bulk.trigger)
            .w(rems(7.5))
            .h(rems(if self.presentation.is_touch() {
                2.75
            } else {
                2.125
            }))
            .rounded_none()
            .custom(tile_style(gpui_kit::rgb(0x757575).into(), cx))
            .bg(gpui_kit::rgb(0x757575))
            .text_color(gpui_kit::white());
        if disabled && !self.status.bulk_labels_active() {
            return controls.child(prompt.disabled(true)).into_any_element();
        }
        if self.status.choices(column).is_none() {
            return controls
                .child(prompt.on_click(cx.listener(|table, _, w, cx| {
                    table.load_secondary_status_palettes(w, cx);
                })))
                .into_any_element();
        };
        let Some(target) = self.capture_selection_status(column) else {
            return controls.child(prompt.disabled(true)).into_any_element();
        };
        let baseline = self.status.bulk.baseline.clone();
        let capture = baseline.clone();
        let open = self.status.bulk.open.clone();
        let opening_view = view.clone();
        let initial = self.status.bulk.initial.clone();
        let trigger = self.status.bulk.trigger.clone();
        let manageable = self.read.is_manageable();
        let presentation = self.presentation;
        controls = controls.child(
            Popover::new("bulk-status-popup")
                .open(open.get())
                .track_focus(&initial)
                .on_open_change(move |is_open, w, cx| {
                    if *is_open {
                        capture.replace(Some(target.clone()));
                    }
                    _ = opening_view.update(cx, |table, cx| {
                        open.set(
                            *is_open
                                || table.keep_status_label_picker_open(LabelPicker::Bulk, w, cx),
                        );
                        cx.notify();
                    });
                })
                .trigger(
                    prompt.on_mouse_down(MouseButton::Left, move |_, w, cx| trigger.focus(w, cx)),
                )
                .content(move |_, w, cx| {
                    let popup = cx.weak_entity();
                    if let Ok(Some(editor)) = view.update(cx, |table, cx| {
                        table.status_labels_content(LabelPicker::Bulk, popup.clone(), w, cx)
                    }) {
                        return editor;
                    }
                    let choices = view
                        .read_with(cx, |table, _| {
                            table.status.choices(column).unwrap_or_default().to_vec()
                        })
                        .unwrap_or_default();
                    let baseline = baseline.clone();
                    let choose_view = view.clone();
                    let mut palette = crate::StatusPalette::new(choices, &initial)
                        .presentation(presentation)
                        .namespace("bulk-status")
                        .on_change(move |value, w, cx| {
                            let target = baseline.borrow().clone();
                            _ = popup.update(cx, |p: &mut PopoverState, cx| p.dismiss(w, cx));
                            if let Some(target) = target {
                                _ = choose_view.update(cx, |table, cx| {
                                    table.set_selection_status(target, value, w, cx)
                                });
                            }
                        });
                    if manageable {
                        let view = view.clone();
                        palette = palette.edit_labels(
                            Button::new("bulk-status-edit-labels").on_click(move |_, w, cx| {
                                _ = view.update(cx, |table, cx| {
                                    if table.status.bulk.chosen == Some(column) {
                                        table.open_status_labels(LabelPicker::Bulk, column, w, cx);
                                    }
                                });
                            }),
                        );
                    }
                    palette.into_any_element()
                }),
        );
        controls.into_any_element()
    }

    fn begin_selection_status(
        &mut self,
        target: &SelectionTarget,
        value: &Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<(Uuid, Vec<Target>)> {
        if target.generation != self.status.generation
            || self.busy()
            || self.status.is_saving()
            || !self.read.is_editable()
            || self.status.loading
            || self.status.failed
        {
            return None;
        }
        let choices = self.status.choices(target.column)?;
        if !self.bulk_status_column(target.column)
            || value
                .as_ref()
                .is_some_and(|key| !choices.iter().any(|choice| &choice.key == key))
        {
            return None;
        }
        let mut changed = Vec::new();
        for cell in &target.cells {
            let (item, revision, needs_write) = match cell {
                SelectionCell::Known(cell) => (cell.item_id, cell.revision, cell.value != *value),
                // The selected row supplies the revision. The store skips a same-value write.
                SelectionCell::Uncached { item, revision } => (*item, *revision, true),
            };
            self.status.bulk.clear_failure(target.column, item);
            if needs_write {
                changed.push(Target {
                    generation: target.generation,
                    column: target.column,
                    item,
                    revision,
                });
            }
        }
        self.status.notice = self.status.bulk.notice();
        self.sync_bulk_status_journal(cx);
        if changed.is_empty() {
            cx.notify();
            return None;
        }
        self.status.bulk.active = Some(target.column);
        self.status.bulk.batch = Uuid::new_v4();
        self.status.bulk.pending = changed.iter().map(|target| target.item).collect();
        cx.notify();
        Some((self.status.bulk.batch, changed))
    }

    fn set_selection_status(
        &mut self,
        target: SelectionTarget,
        value: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status.bulk.trigger.focus(w, cx);
        let Some((batch, changed)) = self.begin_selection_status(&target, &value, cx) else {
            return;
        };
        let operation_id = target.operation_id.unwrap_or(batch);
        let primary = self.bulk_status_is_primary(target.column);
        if self.accepted_table_query.is_none()
            && changed
                .iter()
                .all(|target| self.status_row_query(target.item).is_some())
        {
            self.row_windows.invalidate();
            self.save_windowed_selection_status(batch, target, changed, value, w, cx);
            return;
        }
        let binding = self.binding.clone();
        let board = self.board;
        let executor = cx.background_executor().clone();
        let projection = self.bulk_status_projection_query();
        let table_query = self.accepted_table_query.clone();
        if projection.is_some() {
            self.row_windows.invalidate();
        }
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let mut requests = futures::stream::iter(changed.into_iter().map(|target| {
                let binding = binding.clone();
                let executor = executor.clone();
                let value = value.clone();
                async move {
                    let result = write_selection_status(
                        &binding,
                        board,
                        target,
                        value,
                        operation_id,
                        &executor,
                    )
                    .await;
                    (target, result)
                }
            }))
            .buffer_unordered(4);
            let mut failed = Vec::new();
            let mut denied = false;
            let mut saved_cells = Vec::new();
            while let Some((item, result)) = requests.next().await {
                match &result {
                    Ok(saved) if projection.is_some() => saved_cells.push(saved.clone()),
                    Err(_) => failed.push(item),
                    _ => {}
                }
                denied |= matches!(
                    result,
                    Err(EditError::SessionRejected | EditError::PermissionDenied)
                );
                let _ = table.update(cx, |table, cx| {
                    table.finish_selection_status_item(
                        batch,
                        item,
                        value.clone(),
                        result,
                        operation_id,
                        cx,
                    )
                });
                if denied && (projection.is_some() || !primary) {
                    break;
                }
            }
            drop(requests);
            if projection.is_some() || !primary || !failed.is_empty() {
                if denied {
                    let _ = table.update(cx, |table, cx| {
                        table.finish_selection_status(batch, target.generation, None, cx);
                    });
                    return;
                }
                let checked = futures::stream::iter(failed.into_iter().map(|item| {
                    read_selection_status(&binding, board, item, table_query.as_ref())
                }))
                .buffer_unordered(4)
                .collect::<Vec<_>>()
                .await;
                let mut reviewed = Vec::new();
                let mut checked_rows = Vec::new();
                let mut access_error = None;
                for result in checked {
                    match result {
                        Ok((cell, row)) => {
                            saved_cells.push(cell.clone());
                            reviewed.push(cell);
                            checked_rows.push(row);
                        }
                        Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                            access_error = Some(error);
                        }
                        Err(_) => {}
                    }
                }
                let projection = if let Some(query) = projection {
                    if access_error.is_none() {
                        query.read(&binding, board, &saved_cells).await.map(Some)
                    } else {
                        Ok(None)
                    }
                } else {
                    Ok(None)
                };
                let _ = table.update_in(cx, |table, w, cx| {
                    if !table.selection_status_is_current(batch, target.generation) {
                        return;
                    }
                    if primary
                        && let Some(accepted) = table.status.accepted.as_ref()
                        && !saved_cells.is_empty()
                    {
                        table.status.extend(
                            StatusTable {
                                column_id: accepted.column_id,
                                title: accepted.title.clone(),
                                choices: accepted.choices.clone(),
                                cells: saved_cells,
                            },
                            cx,
                        );
                    } else if !primary {
                        for cell in saved_cells {
                            table.cache_secondary_selection_status(target.column, cell);
                        }
                    }
                    let projected = match projection {
                        Ok(Some(projection)) if access_error.is_none() => {
                            table.accept_bulk_status_projection(projection, checked_rows, w, cx)
                        }
                        Ok(None) => access_error.is_none(),
                        Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                            access_error = Some(error);
                            false
                        }
                        _ => false,
                    };
                    if projected {
                        for cell in reviewed {
                            table.review_cached_selection_status(target.column, &cell);
                        }
                    } else if access_error.is_none() && table.status.bulk.failures.is_empty() {
                        table.reconcile = true;
                        table.message = "Reload the board to review the current Status changes.";
                    }
                    table.finish_selection_status(
                        batch,
                        target.generation,
                        access_error.map(Err),
                        cx,
                    );
                });
                return;
            }
            let _ = table.update_in(cx, |table, w, cx| {
                table.finish_selection_status(batch, target.generation, None, cx);
                if !denied && table.status.generation == target.generation {
                    table.refresh_after_status(w, cx);
                }
            });
        }));
    }

    fn save_windowed_selection_status(
        &mut self,
        batch: Uuid,
        selection: SelectionTarget,
        changed: Vec<Target>,
        value: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let binding = self.binding.clone();
        let board = self.board;
        let filters = self.view_filters.clone();
        let table_query = self.accepted_table_query.clone();
        let executor = cx.background_executor().clone();
        let generation = selection.generation;
        let operation_id = selection.operation_id.unwrap_or(batch);
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let mut unplaced = Vec::new();
            let mut needs_projection = false;
            let mut denied = false;
            for target in changed {
                // A previous save can move or remove a row. Resolve the next
                // ordinal after applying that row's accepted projection.
                let Ok(Some(query)) = table.update(cx, |table, _| {
                    table
                        .selection_status_is_current(batch, generation)
                        .then(|| {
                            (!needs_projection)
                                .then(|| table.status_row_query(target.item))
                                .flatten()
                        })
                }) else {
                    return;
                };
                let saved = write_selection_status(
                    &binding,
                    board,
                    target,
                    value.clone(),
                    operation_id,
                    &executor,
                )
                .await;
                denied = matches!(
                    saved,
                    Err(EditError::SessionRejected | EditError::PermissionDenied)
                );
                let read = if let Some((ordinal, search)) = query
                    && !denied
                {
                    Some(
                        row_windows::read_projected_saved_row(
                            &binding,
                            board,
                            target.item,
                            ordinal,
                            &search,
                            &filters,
                            table_query.as_ref(),
                        )
                        .await,
                    )
                } else {
                    None
                };
                let saved = match read.as_ref() {
                    Some(Err(
                        error @ (EditError::SessionRejected | EditError::PermissionDenied),
                    )) => {
                        denied = true;
                        Err(*error)
                    }
                    _ => saved,
                };
                let minimum = saved.as_ref().map_or(target.revision, |cell| cell.revision);
                let acknowledged = saved.as_ref().ok().cloned();
                let proof = match &read {
                    Some(Ok(row_windows::StatusRowRead::Present(_, row))) => {
                        selection_status_proof(row, target).map(|(cell, _)| cell)
                    }
                    _ => None,
                };
                let Ok(Some(accepted)) = table.update_in(cx, |table, w, cx| {
                    if !table.selection_status_is_current(batch, generation) {
                        return None;
                    }
                    let accepted = match read {
                        Some(Ok(row_windows::StatusRowRead::Present(layout, row))) => {
                            table.accept_changed_row(target.item, minimum, layout, *row, w, cx)
                        }
                        Some(Ok(row_windows::StatusRowRead::Removed(layout, columns, row))) => {
                            // The removed row has no projected Status cell. Use
                            // the accepted write only if it matches the proven row revision.
                            let status_confirmed = saved
                                .as_ref()
                                .is_ok_and(|cell| cell.revision == row.revision);
                            table.accept_status_removal(
                                target.item,
                                minimum,
                                layout,
                                columns,
                                row,
                                w,
                                cx,
                            ) && status_confirmed
                        }
                        _ => false,
                    };
                    table.finish_selection_status_item(
                        batch,
                        target,
                        value.clone(),
                        saved,
                        operation_id,
                        cx,
                    );
                    if accepted && let Some(cell) = proof {
                        table.review_cached_selection_status(target.column, &cell);
                    }
                    Some(accepted)
                }) else {
                    return;
                };
                if !accepted {
                    needs_projection = true;
                    if let Some(cell) = acknowledged {
                        unplaced.push((target, cell));
                    }
                }
                if denied {
                    break;
                }
            }
            let projection = if needs_projection && !denied {
                let Ok(Some(query)) =
                    table.update(cx, |table, _| table.bulk_status_projection_query())
                else {
                    return;
                };
                let cells = unplaced
                    .iter()
                    .map(|(_, cell)| cell.clone())
                    .collect::<Vec<_>>();
                Some(query.read(&binding, board, &cells).await)
            } else {
                None
            };
            let _ = table.update_in(cx, |table, w, cx| {
                if !table.selection_status_is_current(batch, generation) {
                    return;
                }
                let (projected, access_error) = match projection {
                    Some(Ok(projection)) => (
                        table.accept_bulk_status_projection(projection, Vec::new(), w, cx),
                        None,
                    ),
                    Some(Err(
                        error @ (EditError::PermissionDenied | EditError::SessionRejected),
                    )) => (false, Some(error)),
                    Some(Err(_)) => (false, None),
                    None => (true, None),
                };
                if !projected && access_error.is_none() {
                    for (target, cell) in unplaced {
                        table.finish_selection_status_item(
                            batch,
                            Target {
                                revision: cell.revision,
                                ..target
                            },
                            value.clone(),
                            Err(EditError::Transport),
                            operation_id,
                            cx,
                        );
                    }
                }
                table.finish_selection_status(batch, generation, access_error.map(Err), cx);
            });
        }));
    }

    fn selection_status_is_current(&self, batch: Uuid, generation: Uuid) -> bool {
        self.status.generation == generation
            && self.status.bulk.batch == batch
            && self.status.bulk.active()
    }

    fn cache_secondary_selection_status(&mut self, column: Uuid, cell: StatusCell) {
        self.cache_bulk_status_cell(TypedCell {
            column_id: column,
            item_id: cell.item_id,
            revision: cell.revision,
            value: CellValue::Status(cell.value),
        });
    }

    fn review_cached_selection_status(&mut self, column: Uuid, cell: &StatusCell) {
        let latest = self
            .selection_status_cell(column, cell.item_id)
            .filter(|accepted| accepted.revision >= cell.revision);
        self.status
            .bulk
            .review_cell(column, latest.as_ref().unwrap_or(cell));
    }

    fn finish_selection_status_item(
        &mut self,
        batch: Uuid,
        target: Target,
        value: Option<String>,
        result: Result<StatusCell, EditError>,
        operation_id: Uuid,
        cx: &mut Context<Self>,
    ) {
        if !self.selection_status_is_current(batch, target.generation) {
            return;
        }
        self.status.bulk.pending.remove(&target.item);
        match result {
            Ok(saved) => {
                if !self.bulk_status_is_primary(target.column) && saved.item_id == target.item {
                    self.cache_secondary_selection_status(target.column, saved);
                } else if let Some(focus) = self.status.cells.get(&target.item)
                    && let Some(accepted) = &mut self.status.accepted
                    && let Some(cell) = accepted.cells.get_mut(focus.index)
                    && saved.item_id == target.item
                    && saved.revision >= cell.revision
                {
                    *cell = saved;
                }
            }
            Err(error) => {
                if matches!(
                    error,
                    EditError::SessionRejected | EditError::PermissionDenied
                ) {
                    self.status.failed = true;
                    cx.emit(AccessLost(error));
                }
                let name = self.rows.get(&target.item).map_or_else(
                    || {
                        self.selection_records
                            .get(&target.item)
                            .map_or_else(|| "Unavailable item".into(), |row| row.title.clone())
                    },
                    |row| row.read(cx).accepted_title().to_owned(),
                );
                let label = self
                    .status
                    .choices(target.column)
                    .and_then(|choices| {
                        choices
                            .iter()
                            .find(|choice| Some(&choice.key) == value.as_ref())
                    })
                    .map_or("Empty", |choice| choice.label.as_str())
                    .to_owned();
                self.status.bulk.failures.push(Failure {
                    column: target.column,
                    item: target.item,
                    revision: target.revision,
                    operation_id,
                    name,
                    value,
                    label,
                    error,
                    reviewed: false,
                });
            }
        }
        self.status.notice = self.status.bulk.notice();
        self.sync_bulk_status_journal(cx);
        cx.notify();
    }

    fn finish_selection_status(
        &mut self,
        batch: Uuid,
        generation: Uuid,
        reread: Option<Result<StatusTable, EditError>>,
        cx: &mut Context<Self>,
    ) {
        if !self.selection_status_is_current(batch, generation) {
            return;
        }
        self.status.bulk.active = None;
        self.status.bulk.pending.clear();
        match reread {
            Some(Ok(read)) => {
                self.status.bulk.review(&read);
                self.status.accept(read, cx);
            }
            Some(Err(error @ (EditError::SessionRejected | EditError::PermissionDenied))) => {
                self.status.failed = true;
                cx.emit(AccessLost(error));
            }
            _ => {}
        }
        self.status.notice = self.status.bulk.notice();
        self.sync_bulk_status_journal(cx);
        cx.notify();
    }

    fn apply_reviewed_selection_status(
        &mut self,
        column: Uuid,
        item: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((value, operation_id)) = self
            .status
            .bulk
            .failures
            .iter()
            .find(|failure| (failure.column, failure.item) == (column, item) && failure.reviewed)
            .map(|failure| (failure.value.clone(), failure.operation_id))
        else {
            return;
        };
        let Some(cell) = self.selection_status_cell(column, item) else {
            return;
        };
        let target = SelectionTarget {
            generation: self.status.generation,
            column,
            cells: vec![SelectionCell::Known(cell)],
            operation_id: Some(operation_id),
        };
        self.set_selection_status(target, value, w, cx);
    }

    fn retry_selection_status(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.read.is_editable() || !self.bulk_status_column(target.column) {
            return;
        }
        self.pending = true;
        let (binding, board) = (self.binding.clone(), self.board);
        let projection = self.bulk_status_projection_query();
        let table_query = self.accepted_table_query.clone();
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let result = async {
                let (cell, row) =
                    read_selection_status(&binding, board, target, table_query.as_ref()).await?;
                let projection = if let Some(query) = projection {
                    Some(
                        query
                            .read(&binding, board, std::slice::from_ref(&cell))
                            .await?,
                    )
                } else {
                    None
                };
                Ok((cell, row, projection))
            }
            .await;
            let _ = table.update_in(cx, |table, w, cx| {
                if table.status.generation != target.generation {
                    return;
                }
                table.pending = false;
                let result = result.and_then(|(cell, row, projection)| {
                    if let Some(projection) = projection
                        && !table.accept_bulk_status_projection(projection, vec![row], w, cx)
                    {
                        return Err(EditError::Conflict);
                    }
                    Ok(cell)
                });
                match result {
                    Ok(cell) => {
                        if table.bulk_status_is_primary(target.column) {
                            if let Some(accepted) = table.status.accepted.as_ref() {
                                table.status.extend(
                                    StatusTable {
                                        column_id: accepted.column_id,
                                        title: accepted.title.clone(),
                                        choices: accepted.choices.clone(),
                                        cells: vec![cell.clone()],
                                    },
                                    cx,
                                );
                            }
                        } else {
                            table.cache_secondary_selection_status(target.column, cell.clone());
                        }
                        table.review_cached_selection_status(target.column, &cell);
                        table.status.notice = table.status.bulk.notice();
                        table.sync_bulk_status_journal(cx);
                        table.apply_reviewed_selection_status(target.column, target.item, w, cx);
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                        table.status.failed = true;
                        cx.emit(AccessLost(error));
                    }
                    Err(_) => {
                        table.status.notice =
                            Some("Could not review the current Status. Try again.".into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn bulk_status_failures(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.status
            .bulk
            .failures
            .iter()
            .map(|failure| {
                let item = failure.item;
                let column = failure.column;
                let primary = self.bulk_status_is_primary(column);
                let target = Target {
                    generation: self.status.generation,
                    column,
                    item,
                    revision: failure.revision,
                };
                let column_title = self.columns.accepted.as_ref().and_then(|read| {
                    read.columns.iter().find(|entry| entry.id == column)
                }).map_or("Status", |entry| entry.title.as_str());
                let identity = if primary { item.to_string() } else { format!("{column}-{item}") };
                let reason = if failure.error == EditError::Conflict {
                    "Status changed elsewhere"
                } else {
                    "Status save not confirmed"
                };
                div()
                    .id(key(format!("bulk-status-failure-{identity}")))
                    .role(Role::Status)
                    .test_support()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .whitespace_normal()
                            .child(format!(
                                "{} · {column_title}: {reason}. Retry to check the current value and apply {} if needed.",
                                failure.name, failure.label,
                            )),
                    )
                    .child(
                        Button::new(key(format!("bulk-status-retry-{identity}")))
                            .small()
                            .label("Retry change")
                            .disabled(
                                self.busy()
                                    || !self.read.is_editable()
                                    || self.status.loading
                                    || self.status.failed
                                    || !self.bulk_status_column(column),
                            )
                            .on_click(cx.listener(move |table, _, w, cx| {
                                table.retry_selection_status(target, w, cx);
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    }
}
