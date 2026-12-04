//! Selection Status keeps each captured item baseline and independent failures.
use super::*;
use futures::StreamExt;
use gpui_kit::BackgroundExecutor;

pub(super) struct BulkStatus {
    chosen: bool,
    chooser: FocusHandle,
    trigger: FocusHandle,
    initial: FocusHandle,
    baseline: Rc<RefCell<Option<SelectionTarget>>>,
    active: bool,
    batch: Uuid,
    pending: HashSet<Uuid>,
    failures: Vec<Failure>,
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::groups::status_column::tests::{large_status_structure_with_counts, status_window};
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
                ("working", "Working on it", "#fdab3d"),
                ("done", "Done", "#00c875"),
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
            assert!(table.read(cx).status.bulk.chosen);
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
            assert!(!table.read(cx).status.bulk.chosen);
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

    #[gpui_kit::test]
    fn bulk_chooser_keeps_a_group_selected_across_an_unloaded_page(cx: &mut TestAppContext) {
        unloaded_bulk_chooser(cx, false);
    }

    #[gpui_kit::test]
    fn bulk_chooser_reviews_an_uncertain_unloaded_row_by_id(cx: &mut TestAppContext) {
        unloaded_bulk_chooser(cx, true);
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
                        group,
                        vec![status_window(0, &rows[..48], "done", "working"), later],
                        writes.clone(),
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
            assert_eq!(board.loaded_item(48), None);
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
                table.status.bulk.chosen = true;
            });
            w.render_frame(cx);
            let scroll = w.find("content-scroll").bounds();
            let row = w.find(format!("row-{}", Uuid::from_u128(59))).bounds();
            let (batch, targets, generation) = table.update(cx, |table, cx| {
                let capture = table.capture_selection_status().unwrap();
                let (batch, targets) = table
                    .begin_selection_status(&capture, &Some("done".into()), cx)
                    .unwrap();
                (batch, targets, capture.generation)
            });
            w.render_frame(cx);
            assert_eq!(w.find("content-scroll").bounds(), scroll);
            assert_eq!(w.find(format!("row-{}", Uuid::from_u128(59))).bounds(), row);
            assert_eq!(w.find("bulk-status-label").label(), Some("Saving…"));
            assert!(w.try_find("status-notice").is_none());
            assert!(table.read(cx).status.is_saving());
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
                w.find(format!("status-{}", targets[1].item))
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
                let captured = table.capture_selection_status().unwrap();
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
                    cx,
                );
                assert!(!table.status.bulk.is_pending(changed[0].item));
                assert!(table.status.bulk.is_pending(changed[1].item));
                table.finish_selection_status_item(
                    batch,
                    changed[1],
                    Some("done".into()),
                    Err(EditError::Transport),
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
    fn failed_recovery_blocks_retry_until_read_and_stale_completions_do_not_apply(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        let item = Uuid::from_u128(59);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.status.accept(accepted(None, 1), cx);
                table.selection = vec![item];
                let captured = table.capture_selection_status().unwrap();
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
                    cx,
                );
                assert_eq!(table.status.accepted.as_ref().unwrap().cells[0].revision, 1);
                table.finish_selection_status_item(
                    batch,
                    changed[0],
                    Some("done".into()),
                    Err(EditError::Transport),
                    cx,
                );
                table.finish_selection_status(
                    batch,
                    captured.generation,
                    Some(Err(EditError::Transport)),
                    cx,
                );
                assert!(table.status.failed);
                assert!(!table.status.bulk.failures[0].reviewed);
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("bulk-status-retry-{item}")).disabled(),
                Some(true)
            );
            assert!(w.find("reload-status").visible());
            table.update(cx, |table, cx| {
                table.finish_status_read(
                    table.status.generation,
                    Ok(accepted(Some("working"), 2)),
                    cx,
                );
                assert!(table.status.bulk.failures[0].reviewed);
                assert!(table.status.request.is_none());
                let mut stale = table.capture_selection_status().unwrap();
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
}

#[derive(Clone)]
enum SelectionCell {
    Known(StatusCell),
    Uncached { item: Uuid, revision: i64 },
}

struct Failure {
    item: Uuid,
    name: String,
    value: Option<String>,
    label: String,
    error: EditError,
    reviewed: bool,
}

async fn write_selection_status(
    binding: &session::Session,
    board: Uuid,
    target: Target,
    value: Option<String>,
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
        },
        executor,
    )
    .await
}

async fn read_selection_status(
    binding: &session::Session,
    board: Uuid,
    target: Target,
) -> Result<StatusCell, EditError> {
    let window =
        session::projected_table_item(binding, board, target.item, "", &ViewFilters::default())
            .await?;
    let [row] = window.items.as_slice() else {
        return Err(EditError::Missing);
    };
    window
        .status
        .filter(|status| status.column_id == target.column)
        .and_then(|status| {
            status.cells.into_iter().find(|cell| {
                row.id == target.item
                    && cell.item_id == row.id
                    && cell.revision == row.revision
                    && cell.revision >= target.revision
            })
        })
        .ok_or(EditError::Conflict)
}

impl BulkStatus {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            chosen: false,
            chooser: cx.focus_handle().tab_stop(true),
            trigger: cx.focus_handle().tab_stop(true),
            initial: cx.focus_handle().tab_stop(true),
            baseline: Rc::new(RefCell::new(None)),
            active: false,
            batch: Uuid::new_v4(),
            pending: HashSet::new(),
            failures: Vec::new(),
        }
    }

    pub(super) fn active(&self) -> bool {
        self.active
    }
    pub(super) fn is_pending(&self, item: Uuid) -> bool {
        self.pending.contains(&item)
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
        for failure in &mut self.failures {
            failure.reviewed = read.cells.iter().any(|cell| cell.item_id == failure.item);
        }
    }
    pub(super) fn clear_failure(&mut self, item: Uuid) {
        self.failures.retain(|failure| failure.item != item);
    }
}

impl Table {
    pub(in crate::groups) fn reset_bulk_status_choice(&mut self) {
        self.status.bulk.chosen = false;
        self.status.bulk.baseline.replace(None);
    }

    fn capture_selection_status(&self) -> Option<SelectionTarget> {
        let accepted = self.status.accepted.as_ref()?;
        let windowed = self.read.is_structure();
        let cells: Option<Vec<_>> = self
            .selection
            .iter()
            .map(|id| {
                let recorded = self.selection_records.get(id).filter(|_| windowed);
                self.status
                    .cell(*id)
                    .filter(|cell| recorded.is_none_or(|row| cell.revision >= row.revision))
                    .cloned()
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
            column: accepted.column_id,
            cells: cells?,
        })
    }

    pub(in crate::groups) fn bulk_status_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = self.busy()
            || !self.read.is_editable()
            || self.status.loading
            || self.status.failed
            || self.status.accepted.is_none();
        let view = cx.weak_entity();
        let title = self
            .status
            .accepted
            .as_ref()
            .map_or("Status", |table| table.title.as_str())
            .to_owned();
        let choose = view.clone();
        let reset = view.clone();
        let chooser = Button::new("bulk-status-column")
            .label(if self.status.bulk.chosen {
                title.clone()
            } else {
                "Change label…".into()
            })
            .accessibility_label("Bulk edit status column")
            .track_focus(&self.status.bulk.chooser)
            .when(!cfg!(target_os = "android"), |button| {
                button.icon(IconName::ChevronDown)
            })
            .small()
            .w(rems(9.5))
            // DropdownMenu's Popover wrapper is intrinsically sized; a percent
            // height resolves against its text, not the selection bar. Fill the
            // shared 70px bar's inner height explicitly (one border pixel each side).
            .h(rems(4.25))
            .rounded_none()
            .disabled(disabled)
            .dropdown_menu(move |menu, _, _| {
                let reset = reset.clone();
                let choose = choose.clone();
                menu.item(
                    PopupMenuItem::new("Change label…").on_click(move |_, _, cx| {
                        let _ = reset.update(cx, |table, cx| {
                            table.reset_bulk_status_choice();
                            cx.notify();
                        });
                    }),
                )
                .item(PopupMenuItem::new(title.clone()).on_click(move |_, w, cx| {
                    let _ = choose.update(cx, |table, cx| {
                        if table.busy() || !table.read.is_editable() {
                            return;
                        }
                        table.status.bulk.chosen = true;
                        table.status.bulk.trigger.focus(w, cx);
                        cx.notify();
                    });
                }))
            });
        let mut controls = div()
            .flex()
            .items_start()
            .h_full()
            .flex_shrink_0()
            .child(chooser);
        if !self.status.bulk.chosen {
            return controls.into_any_element();
        }
        let prompt = Button::new("bulk-status-label")
            .label(if self.status.bulk.active {
                "Saving…"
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
        if disabled {
            return controls.child(prompt.disabled(true)).into_any_element();
        }
        let Some(target) = self.capture_selection_status() else {
            return controls.child(prompt.disabled(true)).into_any_element();
        };
        let choices = self.status.accepted.as_ref().unwrap().choices.clone();
        let baseline = self.status.bulk.baseline.clone();
        let capture = baseline.clone();
        let initial = self.status.bulk.initial.clone();
        let trigger = self.status.bulk.trigger.clone();
        let presentation = self.presentation;
        controls = controls.child(
            Popover::new("bulk-status-popup")
                .track_focus(&initial)
                .on_open_change(move |open, _, _| {
                    if *open {
                        capture.replace(Some(target.clone()));
                    }
                })
                .trigger(
                    prompt.on_mouse_down(MouseButton::Left, move |_, w, cx| trigger.focus(w, cx)),
                )
                .content(move |_, _w, cx| {
                    let baseline = baseline.clone();
                    let view = view.clone();
                    let popup = cx.weak_entity();
                    crate::StatusPalette::new(choices.to_vec(), &initial)
                        .presentation(presentation)
                        .namespace("bulk-status")
                        .on_change(move |value, w, cx| {
                            let target = baseline.borrow().clone();
                            _ = popup.update(cx, |p: &mut PopoverState, cx| p.dismiss(w, cx));
                            if let Some(target) = target {
                                _ = view.update(cx, |table, cx| {
                                    table.set_selection_status(target, value, w, cx)
                                });
                            }
                        })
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
            || !self.read.is_editable()
            || self.status.loading
            || self.status.failed
        {
            return None;
        }
        let accepted = self.status.accepted.as_ref()?;
        if accepted.column_id != target.column
            || value
                .as_ref()
                .is_some_and(|key| !accepted.choices.iter().any(|choice| &choice.key == key))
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
            self.status.bulk.clear_failure(item);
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
        if changed.is_empty() {
            cx.notify();
            return None;
        }
        self.status.bulk.active = true;
        self.status.bulk.batch = Uuid::new_v4();
        self.status.bulk.pending = changed.iter().map(|target| target.item).collect();
        self.pending = true;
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
        if changed
            .iter()
            .all(|target| self.status_row_query(target.item).is_some())
        {
            self.save_windowed_selection_status(batch, target.generation, changed, value, w, cx);
            return;
        }
        let binding = self.binding.clone();
        let board = self.board;
        let executor = cx.background_executor().clone();
        let projection = self.bulk_status_projection_query();
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let mut requests = futures::stream::iter(changed.into_iter().map(|target| {
                let binding = binding.clone();
                let executor = executor.clone();
                let value = value.clone();
                async move {
                    let result =
                        write_selection_status(&binding, board, target, value, &executor).await;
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
                    table.finish_selection_status_item(batch, item, value.clone(), result, cx)
                });
                if denied && projection.is_some() {
                    break;
                }
            }
            drop(requests);
            if let Some(query) = projection {
                if denied {
                    let _ = table.update(cx, |table, cx| {
                        table.finish_selection_status(batch, target.generation, None, cx);
                    });
                    return;
                }
                let review = futures::stream::iter(
                    failed
                        .into_iter()
                        .map(|item| read_selection_status(&binding, board, item)),
                )
                .buffer_unordered(4)
                .collect::<Vec<_>>();
                let (projection, checked) = futures::join!(query.read(&binding, board), review);
                let mut reviewed = HashSet::new();
                let mut access_error = None;
                for result in checked {
                    match result {
                        Ok(cell) => {
                            reviewed.insert(cell.item_id);
                            saved_cells.push(cell);
                        }
                        Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                            access_error = Some(error);
                        }
                        Err(_) => {}
                    }
                }
                let _ = table.update_in(cx, |table, w, cx| {
                    if !table.selection_status_is_current(batch, target.generation) {
                        return;
                    }
                    if let Some(accepted) = table.status.accepted.as_ref()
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
                    }
                    for failure in &mut table.status.bulk.failures {
                        failure.reviewed |= reviewed.contains(&failure.item);
                    }
                    match projection {
                        Ok(projection) if access_error.is_none() => {
                            if !table.accept_bulk_status_projection(projection, w, cx) {
                                table.reconcile = true;
                            }
                        }
                        Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                            access_error = Some(error);
                        }
                        _ => table.reconcile = true,
                    }
                    if table.reconcile {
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
            let reread = if !failed.is_empty() && !denied {
                Some(session::read_status(&binding, board, &executor).await)
            } else {
                None
            };
            let _ = table.update_in(cx, |table, w, cx| {
                table.finish_selection_status(batch, target.generation, reread, cx);
                if !denied && table.status.generation == target.generation {
                    table.refresh_after_status(w, cx);
                }
            });
        }));
    }

    fn save_windowed_selection_status(
        &mut self,
        batch: Uuid,
        generation: Uuid,
        changed: Vec<Target>,
        value: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let binding = self.binding.clone();
        let board = self.board;
        let filters = self.view_filters.clone();
        let executor = cx.background_executor().clone();
        self.status.request = Some(cx.spawn_in(w, async move |table, cx| {
            let mut reload = false;
            let mut denied = false;
            let mut failed = false;
            for target in changed {
                // A previous save can move or remove a row. Resolve the next
                // ordinal after applying that row's accepted projection.
                let Ok(Some(query)) = table.update(cx, |table, _| {
                    table
                        .selection_status_is_current(batch, generation)
                        .then(|| {
                            (!reload)
                                .then(|| table.status_row_query(target.item))
                                .flatten()
                        })
                }) else {
                    return;
                };
                let saved =
                    write_selection_status(&binding, board, target, value.clone(), &executor).await;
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
                        Err(error.clone())
                    }
                    _ => saved,
                };
                failed |= saved.is_err();
                let minimum = saved.as_ref().map_or(target.revision, |cell| cell.revision);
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
                                cx,
                            ) && status_confirmed
                        }
                        _ => false,
                    };
                    table.finish_selection_status_item(batch, target, value.clone(), saved, cx);
                    if accepted
                        && let Some(failure) = table
                            .status
                            .bulk
                            .failures
                            .iter_mut()
                            .find(|failure| failure.item == target.item)
                    {
                        failure.reviewed = true;
                    }
                    Some(accepted)
                }) else {
                    return;
                };
                reload |= !accepted;
                if denied {
                    break;
                }
            }
            let reread = if reload && failed && !denied {
                Some(session::read_status(&binding, board, &executor).await)
            } else {
                None
            };
            let _ = table.update_in(cx, |table, w, cx| {
                if table.selection_status_is_current(batch, generation) {
                    table.finish_selection_status(batch, generation, reread, cx);
                    if reload && !denied {
                        table.refresh_after_status(w, cx);
                    }
                }
            });
        }));
    }

    fn selection_status_is_current(&self, batch: Uuid, generation: Uuid) -> bool {
        self.status.generation == generation
            && self.status.bulk.batch == batch
            && self.status.bulk.active
    }

    fn finish_selection_status_item(
        &mut self,
        batch: Uuid,
        target: Target,
        value: Option<String>,
        result: Result<StatusCell, EditError>,
        cx: &mut Context<Self>,
    ) {
        if !self.selection_status_is_current(batch, target.generation) {
            return;
        }
        self.status.bulk.pending.remove(&target.item);
        match result {
            Ok(saved) => {
                if let Some(focus) = self.status.cells.get(&target.item)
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
                    cx.emit(AccessLost(error.clone()));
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
                    .accepted
                    .as_ref()
                    .and_then(|table| {
                        table
                            .choices
                            .iter()
                            .find(|choice| Some(&choice.key) == value.as_ref())
                    })
                    .map_or("Empty", |choice| choice.label.as_str())
                    .to_owned();
                self.status.bulk.failures.push(Failure {
                    item: target.item,
                    name,
                    value,
                    label,
                    error,
                    reviewed: false,
                });
            }
        }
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
        self.pending = false;
        self.status.bulk.active = false;
        self.status.bulk.pending.clear();
        match reread {
            Some(Ok(read)) => {
                self.status.bulk.review(&read);
                self.status.accept(read, cx);
            }
            Some(Err(error)) => {
                self.status.failed = true;
                if matches!(
                    error,
                    EditError::SessionRejected | EditError::PermissionDenied
                ) {
                    cx.emit(AccessLost(error.clone()));
                }
            }
            None if self
                .status
                .bulk
                .failures
                .iter()
                .any(|failure| !failure.reviewed) =>
            {
                self.status.failed = true;
            }
            None => {}
        }
        self.status.notice = self.status.bulk.notice();
        cx.notify();
    }

    fn retry_selection_status(&mut self, item: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let Some(value) = self
            .status
            .bulk
            .failures
            .iter()
            .find(|failure| failure.item == item && failure.reviewed)
            .map(|failure| failure.value.clone())
        else {
            return;
        };
        let Some(accepted) = &self.status.accepted else {
            return;
        };
        let Some(cell) = accepted
            .cells
            .iter()
            .find(|cell| cell.item_id == item)
            .cloned()
        else {
            return;
        };
        let target = SelectionTarget {
            generation: self.status.generation,
            column: accepted.column_id,
            cells: vec![SelectionCell::Known(cell)],
        };
        self.set_selection_status(target, value, w, cx);
    }

    pub(super) fn bulk_status_failures(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.status
            .bulk
            .failures
            .iter()
            .map(|failure| {
                let item = failure.item;
                let reason = if failure.error == EditError::Conflict {
                    "Status changed elsewhere"
                } else {
                    "Status save not confirmed"
                };
                div()
                    .id(key(format!("bulk-status-failure-{item}")))
                    .role(Role::Status)
                    .test_support()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(format!(
                        "{}: {reason}. Review the current value before retrying {}.",
                        failure.name, failure.label
                    ))
                    .child(
                        Button::new(key(format!("bulk-status-retry-{item}")))
                            .small()
                            .label(format!("Retry {} for {}", failure.label, failure.name))
                            .disabled(
                                self.busy()
                                    || !self.read.is_editable()
                                    || self.status.loading
                                    || self.status.failed
                                    || !failure.reviewed,
                            )
                            .on_click(cx.listener(move |table, _, w, cx| {
                                table.retry_selection_status(item, w, cx)
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    }
}
