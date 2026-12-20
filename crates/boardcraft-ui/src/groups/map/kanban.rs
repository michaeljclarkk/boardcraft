//! The shared status-lane presentation; platform shells only mount ViewScreen.
use super::*;
use boardcraft_client::{CreateKanbanItem, KanbanLane, VisualItem, VisualQuery, VisualReport};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct KanbanState {
    pub(super) report: Option<VisualReport>,
    scope: Option<ViewSettings>,
    pages: HashMap<String, usize>,
    entries: HashMap<String, LaneEntry>,
    people: HashMap<String, boardcraft_client::ViewPrincipal>,
    avatars: HashMap<String, Arc<gpui_kit::Image>>,
    focuses: HashMap<Uuid, FocusHandle>,
    scroll: gpui_kit::ScrollHandle,
    drafts: Option<ItemEntryDrafts>,
    drafts_loaded: bool,
}
impl KanbanState {
    pub(super) fn new(actor: Option<Uuid>, board: Uuid) -> Self {
        Self {
            drafts: actor
                .filter(|actor| !actor.is_nil())
                .map(|actor| ItemEntryDrafts {
                    key: format!("item-entry:{actor}:{board}"),
                    raw: None,
                    stored: BTreeMap::new(),
                    changed: BTreeMap::new(),
                    queued_create: None,
                    pending: true,
                    unavailable: false,
                }),
            ..Self::default()
        }
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{
        TestAppContext,
        test::{TestEventExt, TestWindowExt},
    };
    use serde_json::json;
    use std::{cell::Cell, rc::Rc};

    #[gpui_kit::test]
    fn kanban_profile_png_uses_the_existing_raster_loader_and_rejects_non_images(
        cx: &mut TestAppContext,
    ) {
        let image = kanban_avatar_image(Some("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")).unwrap();
        let raster = cx
            .read(|cx| image.to_image_data(cx.svg_renderer()))
            .unwrap();
        assert_eq!(
            raster.size(0),
            // The SDK rasterizes SVGs at twice their logical size for smoothing.
            gpui_kit::size(gpui_kit::DevicePixels(50), gpui_kit::DevicePixels(50))
        );
        assert!(
            raster
                .as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] > 0)
        );
        for value in [
            None,
            Some(""),
            Some("https://example.com/photo.png"),
            Some("data:image/svg+xml;base64,PHN2Zy8+"),
            Some("data:image/png;base64,AAAA\"/>"),
            Some("data:image/png;base64,A==="),
        ] {
            assert!(kanban_avatar_image(value).is_none());
        }
    }

    fn mount(table: &Entity<Table>, w: &mut Window, cx: &mut App) -> Entity<ViewScreen> {
        mount_ids(table, 901, 502, w, cx)
    }
    fn mount_ids(
        table: &Entity<Table>,
        view: u128,
        column: u128,
        w: &mut Window,
        cx: &mut App,
    ) -> Entity<ViewScreen> {
        let saved: SavedView = serde_json::from_value(json!({
            "id":Uuid::from_u128(view),"name":"Pipeline","filter":"","shared":false,"owner":Uuid::from_u128(1),
            "filters":{},"kind":"kanban","settings":{"status_column_id":Uuid::from_u128(column)},"revision":1
        })).unwrap();
        table.update(cx, |table, cx| {
            table.mount_saved_view(&saved, None, None, w, cx)
        });
        let screen = table.read(cx).map_view.clone().unwrap();
        screen.update(cx, |screen, cx| {
            screen.request = None;
            screen.draft_request = None;
            screen.draft_loading = false;
            screen.loading = false;
            screen.error = None;
            let cards: Vec<_> = (1..=51).map(|id| json!({"id":Uuid::from_u128(id),"name":format!("Card {id}"),"revision":1,"group_id":"g","status_label_id":"working","people":[]})).collect();
            let report: VisualReport = serde_json::from_value(json!({
                "board_id":screen.board,"view_id":screen.view.id,"view_revision":1,"saved_view":screen.view.clone(),"board_revision":1,"matched_items":51,
                "lanes":[{"id":"working","name":"Working on it","color":"#fdab3d","total":51},{"id":"","name":"Blank","color":"#c4c4c4","total":0}],
                "cards":cards,"issues":[],"people_column_id":null,"people_column_name":null
            })).unwrap();
            screen.accept_kanban_report(screen.generation, Ok(report), w, cx);
        });
        screen
    }

    #[gpui_kit::test]
    fn kanban_lane_pagination_keeps_complete_counts_and_empty_lanes(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(window, |_, w, cx| {
            let screen = mount(&table, w, cx);
            w.render_frame(cx);
            assert!(
                w.find("kanban-card-00000000-0000-0000-0000-000000000001")
                    .visible()
            );
            assert!(
                w.try_find("kanban-card-00000000-0000-0000-0000-000000000033")
                    .is_none()
            );
            assert!(w.find("kanban-lane-").visible());
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-4000.))),
                cx,
            );
            w.click("kanban-next-working", cx);
            assert!(
                w.try_find("kanban-card-00000000-0000-0000-0000-000000000001")
                    .is_none()
            );
            assert!(
                w.find("kanban-card-00000000-0000-0000-0000-000000000033")
                    .visible()
            );
            assert_eq!(
                screen
                    .read(cx)
                    .kanban
                    .report
                    .as_ref()
                    .unwrap()
                    .matched_items,
                51
            );
            assert_eq!(screen.read(cx).kanban.pages.get("working"), Some(&1));
            w.click("kanban-previous-working", cx);
            assert_eq!(screen.read(cx).kanban.pages.get("working"), Some(&0));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn kanban_item_burst_keeps_cards_editable_during_one_read(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(window, |_, w, cx| {
            let screen = mount(&table, w, cx);
            let before = screen.read(cx).generation;
            table.update(cx, |table, cx| {
                for seq in 1..=10 {
                    table.external_change(
                        ChangeEvent {
                            seq,
                            board_id: table.board,
                            item_id: Uuid::from_u128(1),
                            kind: ChangeKind::CellChanged,
                            cell: None,
                        },
                        w,
                        cx,
                    );
                }
            });
            let screen = screen.read(cx);
            assert_eq!(screen.generation, before + 1);
            assert!(screen.items_changed && screen.kanban_editable(cx));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn kanban_refresh_failure_and_old_report_keep_the_accepted_cards(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(window, |_, w, cx| {
            let screen = mount(&table, w, cx);
            screen.update(cx, |screen, cx| {
                let report = screen.kanban.report.clone().unwrap();
                screen.loading = true;
                screen.accept_kanban_report(screen.generation.wrapping_sub(1), Ok(report), w, cx);
                assert!(screen.loading);
            });
            w.render_frame(cx);
            assert!(
                w.find("kanban-card-00000000-0000-0000-0000-000000000001")
                    .visible()
            );
            screen.update(cx, |screen, cx| {
                screen.accept_kanban_report(screen.generation, Err(EditError::Conflict), w, cx)
            });
            w.render_frame(cx);
            assert!(w.find("kanban-retry").visible());
            assert!(
                w.find("kanban-card-00000000-0000-0000-0000-000000000001")
                    .visible()
            );
            assert_eq!(
                screen.read(cx).kanban.report.as_ref().unwrap().cards.len(),
                51
            );
            screen.update(cx,|screen,cx|{let mut capped=screen.kanban.report.clone().unwrap();capped.cards.clear();capped.matched_items=50_001;capped.issues=vec!["This view has 50,001 matching items. Apply filters to show at most 50,000 items.".into()];screen.accept_kanban_report(screen.generation,Ok(capped),w,cx);});
            w.render_frame(cx);assert!(w.find("kanban-retry").visible());assert!(w.try_find("kanban-setup").is_none());assert_eq!(screen.read(cx).kanban.report.as_ref().unwrap().cards.len(),51);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn kanban_personal_preview_disables_lane_creation_until_discard(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut retained_id = None;
        cx.update_window(window, |_, w, cx| {
            let screen = mount(&table, w, cx);
            screen.update(cx, |screen, _| {
                let report = screen.kanban.report.as_mut().unwrap();
                report.cards.truncate(1);
                report.lanes[0].total = 1;
                report.matched_items = 1;
            });
            w.render_frame(cx);
            w.click("kanban-add-working", cx);
            w.input("Retained preview card", cx);
            retained_id = Some(screen.read(cx).kanban_entry("working").unwrap().id);
            screen.update(cx, |screen, cx| {
                screen.draft = Some(MapDraft {
                    revision: screen.view.revision,
                    settings: screen.settings_snapshot(),
                });
                cx.notify();
            });
            w.render_frame(cx);
            w.click("kanban-add-working", cx);
            w.press("enter", cx);
            assert!(!screen.read(cx).kanban_entry("working").unwrap().saving);
            assert_eq!(
                Some(screen.read(cx).kanban_entry("working").unwrap().id),
                retained_id
            );
            assert!(
                screen
                    .read(cx)
                    .kanban_entry("working")
                    .unwrap()
                    .error
                    .is_none()
            );
            assert_eq!(
                screen
                    .read(cx)
                    .kanban_entry("working")
                    .unwrap()
                    .input
                    .read(cx)
                    .value()
                    .as_str(),
                "Retained preview card"
            );
            w.click("map-toolbar-settings", cx);
            w.click("map-settings-discard", cx);
            assert!(screen.read(cx).draft.is_none());
            screen.update(cx, |screen, cx| {
                // Keep the accepted board available while the unavailable test transport reloads.
                screen.request = None;
                screen.loading = false;
                cx.notify();
            });
            w.render_frame(cx);
            w.click("kanban-add-working", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            w.render_frame(cx);
            let entry = &screen.read(cx).kanban_entry("working").unwrap();
            assert!(
                entry.error.is_some(),
                "Enter after Discard reaches the unavailable transport"
            );
            assert_eq!(
                entry.input.read(cx).value().as_str(),
                "Retained preview card"
            );
            assert_eq!(Some(entry.id), retained_id);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn kanban_alt_arrow_submits_status_once_and_readonly_rejects_it(cx: &mut TestAppContext) {
        for writable in [false, true] {
            let (window, table) =
                crate::groups::tests::visit_titles(cx, writable, ["Ink", "Sketch"]);
            cx.update_window(window, |_, w, cx| {
                let screen = mount(&table, w, cx);
                w.render_frame(cx);
                w.click_at(
                    "kanban-card-00000000-0000-0000-0000-000000000001",
                    gpui_kit::point(px(2.), px(2.)),
                    cx,
                );
                w.press("alt-right", cx);
                assert_eq!(
                    table.read(cx).status.writing_row(Uuid::from_u128(1)),
                    writable,
                    "the shared control must gate status writes by board edit permission"
                );
                assert_eq!(
                    screen.read(cx).kanban.report.as_ref().unwrap().cards[0]
                        .status_label_id
                        .as_deref(),
                    Some("working"),
                    "a status is not accepted before the server confirms it"
                );
                if writable {
                    w.press("alt-right", cx);
                    assert!(
                        table.read(cx).status.writing_row(Uuid::from_u128(1)),
                        "a second key while saving must not clear the in-flight write"
                    );
                }
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn kanban_lane_enter_keeps_failed_item_name_and_retry_identity(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut retained_id = None;
        cx.update_window(window, |_, w, cx| {
            let screen = mount(&table, w, cx);
            screen.update(cx, |screen, _| {
                let report = screen.kanban.report.as_mut().unwrap();
                report.cards.truncate(1);
                report.lanes[0].total = 1;
                report.matched_items = 1;
            });
            w.render_frame(cx);
            retained_id = Some(screen.read(cx).kanban_entry("working").unwrap().id);
            w.click("kanban-add-working", cx);
            w.input("Retained card", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            w.render_frame(cx);
            let entry = &screen.read(cx).kanban_entry("working").unwrap();
            assert!(!entry.saving);
            assert_eq!(entry.input.read(cx).value().as_str(), "Retained card");
            assert_eq!(Some(entry.id), retained_id);
            assert!(entry.error.is_some());
            assert!(w.find("kanban-add-retry-working").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn kanban_toolbar_new_item_focuses_the_first_lane_entry(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(window, |_, w, cx| {
            let screen = mount(&table, w, cx);
            screen.update(cx, |screen, _| {
                let report = screen.kanban.report.as_mut().unwrap();
                report.cards.truncate(1);
                report.lanes[0].total = 1;
                report.matched_items = 1;
            });
            w.render_frame(cx);
            assert_ne!(w.find("new-item").disabled(), Some(true));
            w.click("new-item", cx);
            assert!(
                screen
                    .read(cx)
                    .kanban_entry("working")
                    .unwrap()
                    .input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            w.input("First lane", cx);
            assert_eq!(
                screen
                    .read(cx)
                    .kanban_entry("working")
                    .unwrap()
                    .input
                    .read(cx)
                    .value()
                    .as_str(),
                "First lane"
            );
            assert!(
                screen
                    .read(cx)
                    .kanban_entry("")
                    .unwrap()
                    .input
                    .read(cx)
                    .value()
                    .is_empty()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn kanban_add_escape_and_remount_keep_the_same_lane_retry_identity(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut retained_id = None;
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, _| {
                table.columns.accepted = Some(crate::groups::columns::tests::snapshot(160))
            });
            let screen = mount(&table, w, cx);
            screen.update(cx, |screen, _| {
                let report = screen.kanban.report.as_mut().unwrap();
                report.cards.truncate(1);
                report.lanes[0].total = 1;
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            w.render_frame(cx);
            retained_id = Some(screen.read(cx).kanban_entry("working").unwrap().id);
            w.click("kanban-add-working", cx);
            w.input("Recover this lane", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("kanban-add-submit-working").visible());
            let input = w.find("kanban-add-working").bounds();
            let add = w.find("kanban-add-submit-working").bounds();
            assert!(
                input.right() <= add.left(),
                "Add stays beside the shrinking lane input"
            );
            assert!(
                add.top() < input.bottom() && input.top() < add.bottom(),
                "input and Add share a row"
            );
            w.click("kanban-add-submit-working", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            assert!(
                screen
                    .read(cx)
                    .kanban_entry("working")
                    .unwrap()
                    .error
                    .is_some()
            );
            screen.update(cx, |screen, cx| {
                screen.kanban.drafts.as_mut().unwrap().unavailable = true;
                let key = screen.kanban_entry_key("working");
                screen.kanban.entries.get_mut(&key).unwrap().error =
                    Some("Device storage was unavailable.".into());
                cx.notify();
            });
            w.render_frame(cx);
            w.click("kanban-add-retry-working", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            assert!(
                !screen.read(cx).kanban.drafts.as_ref().unwrap().unavailable,
                "an explicit Retry can recover available device storage"
            );
            let entry = screen.read(cx).kanban_entry("working").unwrap();
            assert_eq!(Some(entry.id), retained_id);
            assert_eq!(entry.input.read(cx).value().as_str(), "Recover this lane");
            assert!(
                entry
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("Could not add the item"),
                "the explicit retry reached the item transport with the retained draft"
            );
            let reopened = mount_ids(&table, 902, 502, w, cx);
            assert_ne!(screen.entity_id(), reopened.entity_id());
            reopened.update(cx, |screen, _| {
                let report = screen.kanban.report.as_mut().unwrap();
                report.cards.truncate(1);
                report.lanes[0].total = 1;
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            w.render_frame(cx);
            let entry = screen.read(cx).kanban_entry("working").unwrap();
            assert_eq!(entry.input.read(cx).value().as_str(), "Recover this lane");
            assert_eq!(
                Some(entry.id),
                retained_id,
                "another saved Kanban using the same Status column shares its lane draft"
            );
            w.click("kanban-add-working", cx);
            w.press("escape", cx);
            assert_eq!(
                screen
                    .read(cx)
                    .kanban_entry("working")
                    .unwrap()
                    .input
                    .read(cx)
                    .value()
                    .as_str(),
                ""
            );
            assert_eq!(
                Some(screen.read(cx).kanban_entry("working").unwrap().id),
                retained_id
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            mount_ids(&table, 903, 502, w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            let entry = screen.read(cx).kanban_entry("working").unwrap();
            assert!(entry.input.read(cx).value().is_empty());
            assert_eq!(
                Some(entry.id),
                retained_id,
                "Escape keeps the retry UUID after a genuine remount"
            );
            mount_ids(&table, 904, 503, w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            let entry = screen.read(cx).kanban_entry("working").unwrap();
            assert!(entry.input.read(cx).value().is_empty());
            assert_ne!(
                Some(entry.id),
                retained_id,
                "another Status column never inherits this lane's UUID"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn kanban_pointer_drops_resolve_current_cards_and_cancel_without_writes(
        cx: &mut TestAppContext,
    ) {
        for mode in [
            "latest",
            "removed",
            "scope",
            "same_lane",
            "busy",
            "view",
            "escape",
            "outside",
            "read_only",
        ] {
            let (window, table) =
                crate::groups::tests::visit_titles(cx, mode != "read_only", ["Ink", "Sketch"]);
            cx.simulate_window_resize(window, gpui_kit::size(px(1200.), px(900.)));
            let writes = Rc::new(Cell::new(0));
            let card_title = if mode == "latest" {
                "A long Kanban card title that wraps across several lines while retaining its People field and actions"
            } else {
                "Card 1"
            };
            cx.update_window(window, |_, w, cx| {
                let screen = mount(&table, w, cx);
                screen.update(cx, |screen, cx| {
                    let mut report = screen.kanban.report.clone().unwrap();
                    report.cards.truncate(1);
                    report.cards[0].name = card_title.into();
                    report.cards[0].people = vec![Uuid::from_u128(1000).to_string()];
                    report.people_column_id = Some(Uuid::from_u128(600));
                    report.people_column_name = Some("People".into());
                    report.lanes[0].total = 1;
                    report.matched_items = 1;
                    screen.accept_kanban_report(screen.generation, Ok(report), w, cx);
                    let person = serde_json::from_value(json!({"id":Uuid::from_u128(1000).to_string(),"name":"Alice Example","label":"Alice Example","kind":"person","eligible":true})).unwrap();
                    screen.kanban.people.insert(Uuid::from_u128(1000).to_string(), person);
                });
                table.update(cx, |table, _| {
                    let mut columns = crate::groups::columns::tests::snapshot(160);
                    columns.cells.clear();
                    let window = boardcraft_client::TableWindow {
                        offset: 0, board_revision: columns.board_revision, view_revision: 1,
                        search_revision: None, items: Vec::new(), columns, status: None,
                    };
                    table.binding = session::Session::with_windowed_status_for_tests(
                        table.read.clone(), window, None,
                        (Uuid::from_u128(502), Uuid::from_u128(1), boardcraft_client::StatusEdit {
                            revision: 9, value: None, operation_id: None,
                        }), Err(EditError::Conflict), writes.clone(),
                    );
                });
                w.render_frame(cx);
                let card = w.find(format!("kanban-card-{}", Uuid::from_u128(1))).bounds();
                let start = card.origin + gpui_kit::point(px(4.), px(4.));
                let moved = start + gpui_kit::point(px(20.), px(12.));
                w.pointer_move(start, None, cx);
                w.pointer_down(start, MouseButton::Left, cx);
                w.pointer_move(moved, Some(MouseButton::Left), cx);
                assert_eq!(cx.has_active_drag(), mode != "read_only", "{mode}");
                if mode == "read_only" {
                    w.pointer_up(moved, MouseButton::Left, cx);
                    return;
                }
                let ghost = w.find(format!("kanban-drag-card-{}", Uuid::from_u128(1)));
                let ghost_label = format!("{card_title} · Working on it");
                assert_eq!(ghost.label(), Some(ghost_label.as_str()));
                let ghost = ghost.bounds();
                assert!((ghost.size.width - card.size.width).abs() < px(1.));
                assert!((ghost.size.height - card.size.height).abs() < px(1.));
                assert!((ghost.left() - card.left()).abs() < px(1.));
                assert!((ghost.top() - card.top()).abs() < px(1.));
                let title = w.find(format!("kanban-drag-title-{}", Uuid::from_u128(1)));
                assert_eq!(title.label(), Some(card_title));
                let live_title = w.find(format!("kanban-title-{}", Uuid::from_u128(1))).bounds();
                assert!((title.bounds().size.width - live_title.size.width).abs() < px(1.));
                assert!((title.bounds().size.height - live_title.size.height).abs() < px(1.));
                if mode == "latest" {
                    assert!(title.bounds().size.height > px(30.), "the drag fixture actually wraps its title");
                }
                assert_ne!(title.role(), Some(Role::Link));
                for action in ["updates", "options"] {
                    let inert = w.find(format!("kanban-drag-{action}-{}", Uuid::from_u128(1)));
                    assert_ne!(inert.role(), Some(Role::Button));
                    let inert = inert.bounds();
                    let live = w.find(format!("kanban-{action}-{}", Uuid::from_u128(1))).bounds();
                    assert!((inert.size.width - px(20.)).abs() < px(1.));
                    assert!((inert.size.height - px(20.)).abs() < px(1.));
                    assert!((inert.size.width - live.size.width).abs() < px(1.));
                    assert!((inert.size.height - live.size.height).abs() < px(1.));
                }
                assert_eq!(w.find(format!("kanban-drag-people-field-{}", Uuid::from_u128(1))).label(), Some("People"));
                assert_eq!(w.find(format!("kanban-drag-person-{}-{}", Uuid::from_u128(1), Uuid::from_u128(1000))).label(), Some("Alice Example"));
                let target = if mode == "outside" {
                    gpui_kit::point(px(1190.), px(890.))
                } else {
                    let id = if mode == "same_lane" { "kanban-lane-working" } else { "kanban-lane-" };
                    w.find(id).bounds().center()
                };
                screen.update(cx, |screen, cx| {
                    let mut report = screen.kanban.report.clone().unwrap();
                    report.cards[0].revision = 9;
                    if mode == "removed" {
                        report.cards.clear();
                        report.lanes[0].total = 0;
                        report.matched_items = 0;
                    }
                    screen.accept_kanban_report(screen.generation, Ok(report), w, cx);
                });
                if mode == "view" { mount_ids(&table, 902, 502, w, cx); }
                if mode == "scope" {
                    screen.update(cx, |screen, cx| screen.set_query("No matching card".into(), ViewFilters::default(), Duration::ZERO, w, cx));
                }
                if mode == "busy" { table.update(cx, |table, _| table.pending = true); }
                w.render_frame(cx);
                w.pointer_move(target, Some(MouseButton::Left), cx);
                let ghost = w.find(format!("kanban-drag-card-{}", Uuid::from_u128(1))).bounds();
                let expected = target - (moved - card.origin);
                assert!((ghost.left() - expected.x).abs() < px(1.), "{mode}: horizontal drag offset");
                assert!((ghost.top() - expected.y).abs() < px(1.), "{mode}: vertical drag offset");
                if mode == "escape" {
                    w.press("escape", cx);
                    assert!(!cx.has_active_drag(), "Escape clears the actual card drag");
                }
                w.pointer_up(target, MouseButton::Left, cx);
                assert!(!cx.has_active_drag());
            }).unwrap();
            cx.run_until_parked();
            assert_eq!(
                writes.get(),
                usize::from(mode == "latest"),
                "{mode}: only a current-card cross-lane drop writes"
            );
        }
    }

    #[gpui_kit::test]
    fn kanban_native_touch_pans_lanes_and_settings_block_the_background(cx: &mut TestAppContext) {
        fn pan(w: &mut Window, start: Point<Pixels>, cx: &mut App) {
            for (phase, dx, time) in [
                (TouchPhase::Started, 0., 0),
                (TouchPhase::Moved, -80., 25),
                (TouchPhase::Moved, -150., 50),
                (TouchPhase::Ended, -150., 75),
            ] {
                w.dispatch_event(
                    gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                        id: gpui_kit::TouchId(93),
                        phase,
                        position: start + gpui_kit::point(px(dx), px(0.)),
                        predicted_position: None,
                        force: None,
                        timestamp: Some(Duration::from_millis(time)),
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
        }
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(window, gpui_kit::size(px(420.), px(900.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            let screen = mount(&table, w, cx);
            screen.update(cx, |screen, cx| {
                let report = screen.kanban.report.as_mut().unwrap();
                report.cards.truncate(1);
                report.lanes[0].total = 1;
                report.matched_items = 1;
                cx.notify();
            });
            w.render_frame(cx);
            assert!(
                screen.read(cx).kanban.scroll.max_offset().x > px(0.),
                "fixed-width lanes must contribute their real content width to the scroll owner"
            );
            let lane = w.find("kanban-lane-working").bounds();
            let card = w
                .find(format!("kanban-card-{}", Uuid::from_u128(1)))
                .bounds();
            let start = gpui_kit::point(card.right() - px(18.), card.center().y);
            assert!(card.contains(&start) && start.x < w.viewport_size().width);
            let parent_y = table.read(cx).scroll.offset().y;
            pan(w, start, cx);
            assert!(screen.read(cx).kanban.scroll.offset().x < px(0.));
            assert!(w.find("kanban-lane-working").bounds().left() < lane.left());
            assert_eq!(table.read(cx).scroll.offset().y, parent_y);
            assert!(
                !table.read(cx).pending,
                "an ordinary touch pan never changes a card status"
            );
            screen.update(cx, |screen, cx| {
                screen.open_section(Section::Filters, w, cx)
            });
            w.render_frame(cx);
            let before = screen.read(cx).kanban.scroll.offset();
            let modal = w.find("map-native-settings-sheet").bounds();
            pan(w, modal.origin + gpui_kit::point(px(230.), px(200.)), cx);
            assert_eq!(
                screen.read(cx).kanban.scroll.offset(),
                before,
                "a foreground settings gesture must not pan the board underneath"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn kanban_expanded_revision_review_scrolls_to_a_reachable_discard(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(window, gpui_kit::size(px(1538.), px(1127.)));
        cx.update_window(window, |_, w, cx| {
            let screen = mount(&table, w, cx);
            screen.update(cx, |screen, cx| {
                let mut settings = screen.settings_snapshot();
                settings.filters = (0..10)
                    .map(|index| {
                        let mut filter = ViewFilter::new("$name", ViewFilterOperator::Contains);
                        filter.values = vec![format!("Retained filter {index}")];
                        filter
                    })
                    .collect();
                screen.view.revision = 2;
                screen.view.settings = Some(settings.clone());
                screen.draft = Some(MapDraft {
                    revision: 1,
                    settings,
                });
                cx.notify();
            });
            w.render_frame(cx);
            w.click("map-toolbar-settings", cx);
            w.click("map-settings-review", cx);
            let popup = w.find("map-settings-content").bounds();
            assert!(popup.bottom() <= w.viewport_size().height + px(1.));
            w.scroll(
                "map-settings-content",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-100_000.))),
                cx,
            );
            assert!(w.find("map-settings-discard").visible());
            let discard = w.find("map-settings-discard").bounds();
            assert!(discard.bottom() <= w.viewport_size().height);
            w.click("map-settings-discard", cx);
            assert!(screen.read(cx).draft.is_none());
            assert!(screen.read(cx).settings.is_none());
        })
        .unwrap();
    }
}
struct LaneEntry {
    lane: String,
    input: Entity<InputState>,
    focus: FocusHandle,
    _focus_events: [Subscription; 2],
    anchor: Option<gpui_kit::ScrollAnchor>,
    id: Uuid,
    saving: bool,
    error: Option<String>,
    retain_blank: bool,
    request: Option<Task<()>>,
    _events: Subscription,
}
#[derive(Clone)]
struct DragCard {
    board: Uuid,
    view: Uuid,
    card: VisualItem,
    lane: KanbanLane,
    people_column: Option<String>,
    people: HashMap<String, boardcraft_client::ViewPrincipal>,
    avatars: HashMap<String, Arc<gpui_kit::Image>>,
    width: Rc<RefCell<Pixels>>,
}
struct KanbanDragImage {
    drag: DragCard,
    width: Pixels,
    _escape: Subscription,
}
impl Render for KanbanDragImage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.drag.card.id;
        let icon = |name, part: &str| {
            div()
                .id(key(format!("kanban-drag-{part}-{id}")))
                .test_support()
                .size(rems(1.25))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .p(rems(0.125))
                .child(gpui_kit::component::Icon::new(name).size(rems(0.75)))
        };
        kanban_card_content(
            "kanban-drag",
            &self.drag.card,
            &self.drag.lane.name,
            self.drag.people_column.as_deref(),
            &self.drag.people,
            &self.drag.avatars,
            div()
                .w_full()
                .min_w_0()
                .px_1()
                .py(rems(0.1875))
                .font_medium()
                .text_size(rems(0.8125))
                .text_color(cx.theme().foreground)
                .child(self.drag.card.name.clone())
                .into_any_element(),
            icon(IconName::MessageSquare, "updates").into_any_element(),
            icon(IconName::Ellipsis, "options").into_any_element(),
            cx,
        )
        .w(self.width)
    }
}

// The application's profile contract accepts bounded PNG data URLs. Let the existing
// Rust SVG image loader decode that inert raster; no remote image request or
// separate Base64/image stack is needed on any host.
fn kanban_avatar_image(value: Option<&str>) -> Option<Arc<gpui_kit::Image>> {
    let value = value?;
    let encoded = value.strip_prefix("data:image/png;base64,")?;
    if encoded.is_empty()
        || encoded.len() > (128usize * 1024).div_ceil(3) * 4
        || encoded.len() % 4 != 0
        || !encoded
            .trim_end_matches('=')
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'+' || ch == b'/')
        || encoded.len() - encoded.trim_end_matches('=').len() > 2
    {
        return None;
    }
    Some(Arc::new(gpui_kit::Image::from_bytes(
        gpui_kit::ImageFormat::Svg,
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="25" height="25"><image width="25" height="25" preserveAspectRatio="xMidYMid slice" xlink:href="{value}"/></svg>"#).into_bytes(),
    )))
}

#[expect(
    clippy::too_many_arguments,
    reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
)]
fn kanban_card_content(
    prefix: &str,
    card: &VisualItem,
    lane: &str,
    people_column: Option<&str>,
    principals: &HashMap<String, boardcraft_client::ViewPrincipal>,
    avatars: &HashMap<String, Arc<gpui_kit::Image>>,
    title: AnyElement,
    updates: AnyElement,
    options: AnyElement,
    cx: &App,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
    let mut body = div()
        .id(key(format!("{prefix}-card-{}", card.id)))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("{} · {lane}", card.name))
        .font_family(map_font(cx))
        .p_2()
        .rounded_sm()
        .bg(cx.theme().background)
        .shadow_sm()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .id(key(format!("{prefix}-title-{}", card.id)))
                        .test_support()
                        .aria_label(card.name.clone())
                        .flex_1()
                        .min_w_0()
                        .child(title),
                )
                .child(updates)
                .child(options),
        );
    if let Some(name) = people_column {
        let people = card.people.iter().map(|id| {
            let person = principals.get(id);
            let name = person
                .filter(|person| !person.name.is_empty())
                .map(|person| person.name.clone())
                .unwrap_or_else(|| {
                    if id == "monday:unknown" {
                        "Unknown source person".into()
                    } else if let Some(team) = id.strip_prefix("monday:team:") {
                        format!("Monday team {team}")
                    } else if let Some(person) = id.strip_prefix("monday:") {
                        format!("Monday person {person}")
                    } else if id.starts_with("team:") {
                        "Unavailable team".into()
                    } else {
                        id.clone()
                    }
                });
            let initials = person
                .filter(|person| !person.name.trim().is_empty())
                .map_or_else(|| "?".into(), |person| crate::home::initials(&person.name));
            let team = id.starts_with("team:")
                || id.starts_with("monday:team:")
                || person.is_some_and(|person| person.kind.eq_ignore_ascii_case("team"));
            div()
                .id(key(format!("{prefix}-person-{}-{id}", card.id)))
                .test_support()
                .aria_label(name)
                .child(
                    gpui_kit::base::Avatar::new()
                        .size(rems(1.5625))
                        .flex_shrink_0()
                        .rounded_full()
                        .overflow_hidden()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(crate::theme::view_person_tint(id))
                        .text_color(crate::theme::view_lane_foreground())
                        .text_xs()
                        .font_bold()
                        .when_some(avatars.get(id), |avatar, image| {
                            avatar
                                .image(gpui_kit::base::AvatarImage::new(image.clone()).size_full())
                        })
                        .fallback(
                            gpui_kit::base::AvatarFallback::new()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(team, |fallback| {
                                    fallback.child(
                                        gpui_kit::component::Icon::new(IconName::Users)
                                            .size(rems(1.25)),
                                    )
                                })
                                .when(!team, |fallback| fallback.child(initials)),
                        ),
                )
        });
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.1875))
                .mt_3()
                .text_xs()
                .child(
                    div()
                        .w(rems(4.6875))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(rems(0.3125))
                        .text_size(rems(0.6875))
                        .text_color(cx.theme().muted_foreground)
                        .child(gpui_kit::component::Icon::new(IconName::User).size(rems(0.875)))
                        .child(name.to_owned()),
                )
                .child(
                    div()
                        .id(key(format!("{prefix}-people-field-{}", card.id)))
                        .test_support()
                        .aria_label(name.to_owned())
                        .flex_1()
                        .min_h(rems(2.125))
                        .p_1()
                        .bg(cx.theme().muted)
                        .flex()
                        .flex_wrap()
                        .gap(rems(0.1875))
                        .children(people),
                ),
        );
    }
    body
}

impl ViewScreen {
    fn kanban_entry_key(&self, lane: &str) -> String {
        format!(
            "kanban:{}:{lane}",
            self.effective_settings()
                .status_column_id
                .map_or_else(String::new, |id| id.to_string())
        )
    }
    fn kanban_entry(&self, lane: &str) -> Option<&LaneEntry> {
        self.kanban.entries.get(&self.kanban_entry_key(lane))
    }
    pub(super) fn load_kanban_entry_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.kanban.drafts_loaded {
            return;
        }
        self.kanban.drafts_loaded = true;
        let Some(drafts) = &self.kanban.drafts else {
            return;
        };
        let key = drafts.key.clone();
        let binding = self.binding.clone();
        // A replaced screen still flushes text entered while storage was loading.
        let retained = cx.entity();
        cx.spawn_in(w, async move |_, cx| {
            let loaded = read_item_entry_drafts(&binding, key).await;
            let _ = retained.update_in(cx, |screen, w, cx| {
                let Some(drafts) = &mut screen.kanban.drafts else {
                    return;
                };
                drafts.pending = false;
                match loaded {
                    Ok((raw, stored)) => {
                        for (key, value) in &stored {
                            if let Some(entry) = screen.kanban.entries.get_mut(key) {
                                entry.id = value.id;
                                entry.retain_blank = true;
                                if let Some(Some(changed)) = drafts.changed.get_mut(key) {
                                    changed.id = value.id;
                                } else {
                                    entry.input.update(cx, |input, cx| {
                                        input.set_value(value.title.clone(), w, cx)
                                    });
                                }
                            }
                        }
                        drafts.raw = raw;
                        drafts.stored = stored;
                    }
                    Err(()) => drafts.unavailable = true,
                }
                screen.persist_kanban_entries(w, cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn record_kanban_entry(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.kanban.entries.get_mut(key)
            && let Some(drafts) = &mut self.kanban.drafts
        {
            let title = entry.input.read(cx).value().to_string();
            entry.retain_blank |= !title.is_empty();
            let wanted = ItemEntryDraft {
                id: entry.id,
                title,
            };
            let wanted = entry.retain_blank.then_some(wanted);
            if drafts.stored.get(key) != wanted.as_ref() || drafts.changed.contains_key(key) {
                drafts.changed.insert(key.into(), wanted);
            }
        }
        self.persist_kanban_entries(w, cx);
    }
    fn persist_kanban_entries(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(drafts) = self.kanban.drafts.as_mut().filter(|drafts| !drafts.pending) else {
            return;
        };
        if drafts.unavailable {
            for key in drafts.changed.keys() {
                if let Some(entry) = self.kanban.entries.get_mut(key) {
                    entry.error = Some("The item draft could not be retained. Keep this editor open until it is saved.".into());
                }
            }
            drafts.queued_create = None;
            cx.notify();
            return;
        }
        if drafts.changed.is_empty() {
            if let Some(key) = drafts.queued_create.take()
                && let Some(entry) = self.kanban.entries.get(&key)
            {
                let lane = entry.lane.clone();
                if self.kanban_entry_key(&lane) == key {
                    self.add_kanban_item(lane, w, cx);
                }
            }
            return;
        }
        let (key, raw, stored, changed) = (
            drafts.key.clone(),
            drafts.raw.clone(),
            drafts.stored.clone(),
            drafts.changed.clone(),
        );
        let binding = self.binding.clone();
        drafts.pending = true;
        let retained = cx.entity();
        cx.spawn_in(w, async move |_, cx| {
            let written = write_item_entry_drafts(&binding, &key, raw, stored, &changed).await;
            let _ = retained.update_in(cx, |screen, w, cx| {
                let Some(drafts) = &mut screen.kanban.drafts else {
                    return;
                };
                drafts.pending = false;
                match written {
                    Ok((raw, stored)) => {
                        drafts.raw = raw;
                        drafts.stored = stored;
                        drafts
                            .changed
                            .retain(|key, value| changed.get(key) != Some(value));
                    }
                    Err(()) => drafts.unavailable = true,
                }
                screen.persist_kanban_entries(w, cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn clear_kanban_entry(&mut self, lane: &str, w: &mut Window, cx: &mut Context<Self>) {
        let key = self.kanban_entry_key(lane);
        if let Some(entry) = self.kanban.entries.get_mut(&key) {
            if entry.saving {
                return;
            }
            entry.retain_blank = true;
            entry
                .input
                .update(cx, |input, cx| input.set_value("", w, cx));
            entry.error = None;
        }
        if let Some(drafts) = &mut self.kanban.drafts
            && drafts.queued_create.as_deref() == Some(key.as_str())
        {
            drafts.queued_create = None;
        }
        self.record_kanban_entry(&key, w, cx);
        cx.notify();
    }
    pub(super) fn can_focus_kanban_entry(&self, cx: &App) -> bool {
        self.is_kanban()
            && self.kanban_editable(cx)
            && self.draft.is_none()
            && self
                .kanban
                .report
                .as_ref()
                .is_some_and(|report| report.issues.is_empty() && !report.lanes.is_empty())
    }
    pub(super) fn focus_first_kanban_entry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_focus_kanban_entry(cx) {
            return;
        }
        let Some(lane) = self
            .kanban
            .report
            .as_ref()
            .and_then(|report| report.lanes.first())
            .map(|lane| lane.id.clone())
        else {
            return;
        };
        self.ensure_lane_entry(&lane, w, cx);
        self.kanban.scroll.set_offset(Default::default());
        if let Some(entry) = self.kanban_entry(&lane) {
            if let Some(anchor) = &entry.anchor {
                anchor.scroll_to(w, cx);
            }
            entry.input.update(cx, |input, cx| input.focus(w, cx));
        }
        cx.notify();
    }
    fn kanban_editable(&self, cx: &App) -> bool {
        !self.loading
            && self.owner.upgrade().is_some_and(|owner| {
                let table = owner.read(cx);
                table.read.is_editable() && !table.busy()
            })
    }
    pub(super) fn read_kanban(&mut self, delay: Duration, w: &mut Window, cx: &mut Context<Self>) {
        let scope = self.settings_snapshot();
        if self
            .kanban
            .scope
            .as_ref()
            .is_some_and(|previous| previous != &scope)
        {
            self.kanban.report = None;
        }
        self.kanban.scope = Some(scope);
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.loading = self.kanban.report.is_none();
        self.error = None;
        self.request = None;
        let (binding, board, view) = (self.binding.clone(), self.board, self.view.id);
        let query = self
            .draft
            .as_ref()
            .map_or_else(VisualQuery::saved, |draft| {
                VisualQuery::preview(draft.settings.clone())
            });
        self.request = Some(cx.spawn_in(w, async move |owner, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let report = session::read_visual_report(
                &binding,
                board,
                view,
                &query,
                cx.background_executor(),
            )
            .await;
            let retained = report.as_ref().map_or(Vec::new(), |report| {
                report
                    .cards
                    .iter()
                    .flat_map(|card| card.people.iter().cloned())
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect()
            });
            let people = if retained.is_empty() {
                Ok(Vec::new())
            } else {
                session::read_view_principals(&binding, board, &retained, cx.background_executor())
                    .await
            };
            let _ = owner.update_in(cx, |owner, w, cx| {
                if owner.generation != generation {
                    return;
                }
                if owner.accept_kanban_report(generation, report, w, cx)
                    && let Ok(people) = people
                {
                    owner.kanban.avatars = people
                        .iter()
                        .filter_map(|person| {
                            kanban_avatar_image(person.avatar_data_url.as_deref())
                                .map(|image| (person.id.clone(), image))
                        })
                        .collect();
                    owner.kanban.people = people
                        .into_iter()
                        .map(|person| (person.id.clone(), person))
                        .collect();
                }
                owner.catch_up_items(generation, w, cx);
            });
        }));
        cx.notify();
    }
    fn accept_kanban_report(
        &mut self,
        generation: u64,
        report: Result<VisualReport, EditError>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.generation != generation {
            return false;
        }
        self.request = None;
        self.loading = false;
        if let Ok(report) = &report
            && !self.accept_visual_definition(report, w, cx)
        {
            cx.notify();
            return false;
        }
        let mut accepted = false;
        match report {
            Ok(report)
                if report.board_id == self.board
                    && report.view_id == self.view.id
                    && report.matched_items > 50_000 =>
            {
                self.error = Some(if report.issues.is_empty() {
                    "This view exceeds 50,000 matching items. Apply filters before displaying it."
                        .into()
                } else {
                    report.issues.join(" ")
                });
            }
            Ok(report) if report.board_id == self.board && report.view_id == self.view.id => {
                self.error = None;
                // Accept the complete report in one update: lane counts and cards never mix snapshots.
                self.kanban
                    .focuses
                    .retain(|id, _| report.cards.iter().any(|card| card.id == *id));
                for card in &report.cards {
                    self.kanban
                        .focuses
                        .entry(card.id)
                        .or_insert_with(|| cx.focus_handle().tab_stop(true));
                }
                let _ = self
                    .owner
                    .update(cx, |table, _| table.accept_kanban_report(&report));
                self.kanban.report = Some(report);
                self.kanban.scope = Some(self.settings_snapshot());
                accepted = true;
            }
            Ok(_) => {
                self.error = Some("Kanban data is unavailable. Retry view to load it again.".into())
            }
            Err(error) => {
                self.error = Some(match &error {
                    EditError::ViewValidation(reason) => reason.message().into(),
                    _ => "Could not load all matching items. Your settings and previous cards are kept.".into(),
                });
                if matches!(
                    error,
                    EditError::SessionRejected | EditError::PermissionDenied | EditError::Missing
                ) {
                    let _ = self.owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
                }
            }
        }
        cx.notify();
        accepted
    }
    fn change_kanban_status(
        &mut self,
        card: VisualItem,
        label: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.kanban_editable(cx) || card.status_label_id == label {
            return;
        }
        if let Some(column) = self.effective_settings().status_column_id {
            let _ = self.owner.update(cx, |table, cx| {
                table.kanban_change_status(&card, column, label, w, cx)
            });
        }
    }
    fn move_kanban_card(
        &mut self,
        card: VisualItem,
        direction: isize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let label = self.kanban.report.as_ref().and_then(|report| {
            let index = report.lanes.iter().position(|lane| {
                Some(lane.id.as_str()).filter(|id| !id.is_empty())
                    == card.status_label_id.as_deref()
            })?;
            let index = index.checked_add_signed(direction)?;
            let lane = report.lanes.get(index)?;
            Some((!lane.id.is_empty()).then(|| lane.id.clone()))
        });
        if let Some(label) = label {
            self.change_kanban_status(card, label, w, cx);
            true
        } else {
            false
        }
    }
    fn ensure_lane_entry(&mut self, lane: &str, w: &mut Window, cx: &mut Context<Self>) {
        let key = self.kanban_entry_key(lane);
        if self.kanban.entries.contains_key(&key) {
            return;
        }
        let stored = self
            .kanban
            .drafts
            .as_ref()
            .and_then(|drafts| drafts.stored.get(&key))
            .cloned();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("+ New item")
                .default_value(
                    stored
                        .as_ref()
                        .map_or(String::new(), |draft| draft.title.clone()),
                )
        });
        let focus = cx.focus_handle();
        let focus_events = [
            cx.on_focus_in(&focus, w, |_, _, cx| cx.notify()),
            cx.on_focus_out(&focus, w, |_, _, _, cx| cx.notify()),
        ];
        let anchor = self
            .owner
            .upgrade()
            .map(|owner| gpui_kit::ScrollAnchor::for_handle(owner.read(cx).scroll.clone()));
        let lane_id = lane.to_owned();
        let draft_key = key.clone();
        let events = cx.subscribe_in(&input, w, move |owner, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                if owner.kanban_entry_key(&lane_id) == draft_key {
                    owner.add_kanban_item(lane_id.clone(), w, cx);
                }
            } else if matches!(event, InputEvent::Change) {
                owner.record_kanban_entry(&draft_key, w, cx);
                cx.notify();
            }
        });
        self.kanban.entries.insert(
            key,
            LaneEntry {
                lane: lane.into(),
                input,
                focus,
                _focus_events: focus_events,
                anchor,
                id: stored.as_ref().map_or_else(Uuid::new_v4, |draft| draft.id),
                saving: false,
                error: None,
                retain_blank: stored.is_some(),
                request: None,
                _events: events,
            },
        );
    }
    fn add_kanban_item(&mut self, lane: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.draft.is_some() || !self.kanban_editable(cx) {
            return;
        }
        let key = self.kanban_entry_key(&lane);
        if self
            .kanban
            .entries
            .get(&key)
            .is_none_or(|entry| entry.saving || entry.input.read(cx).value().trim().is_empty())
        {
            return;
        }
        self.record_kanban_entry(&key, w, cx);
        if self
            .kanban
            .drafts
            .as_ref()
            .is_some_and(|drafts| drafts.unavailable)
        {
            if let Some(drafts) = &mut self.kanban.drafts {
                // Only an explicit Add/Retry retries device storage. The merge
                // helper still rejects a newer edit to this same lane.
                drafts.unavailable = false;
                drafts.queued_create = Some(key);
            }
            self.persist_kanban_entries(w, cx);
            cx.notify();
            return;
        }
        if let Some(drafts) = &mut self.kanban.drafts
            && (drafts.pending || !drafts.changed.is_empty())
        {
            drafts.queued_create = Some(key);
            cx.notify();
            return;
        }
        let Some(entry) = self.kanban.entries.get_mut(&key) else {
            return;
        };
        if entry.saving {
            return;
        }
        let name = entry.input.read(cx).value().to_string();
        if name.trim().is_empty() {
            return;
        }
        let input = CreateKanbanItem::new(
            entry.id,
            self.view.revision,
            name,
            (!lane.is_empty()).then(|| lane.clone()),
        );
        let (binding, board, view) = (self.binding.clone(), self.board, self.view.id);
        entry.saving = true;
        entry.error = None;
        entry.request = Some(cx.spawn_in(w, async move |owner, cx| {
            let result = session::create_kanban_item(&binding, board, view, &input, cx.background_executor()).await;
            let _ = owner.update_in(cx, |owner, w, cx| {
                let succeeded = result.is_ok();
                if let Some(entry) = owner.kanban.entries.get_mut(&key) {
                    entry.saving = false;
                    entry.request = None;
                    match result {
                        Ok(_) => { entry.input.update(cx, |input, cx| input.set_value("", w, cx)); entry.id = Uuid::new_v4(); entry.retain_blank = false; }
                        Err(error) => entry.error = Some(match error {
                            EditError::Conflict => "This view changed. Your item name is kept. Reload saved settings before retrying.",
                            EditError::PermissionDenied => "You no longer have permission to add items. Your item name is kept.",
                            _ => "Could not add the item. Your item name is kept. Try again.",
                        }.into()),
                    }
                }
                if succeeded {
                    if let Some(drafts) = &mut owner.kanban.drafts { drafts.changed.insert(key.clone(), None); }
                    owner.persist_kanban_entries(w, cx);
                }
                owner.reload(w, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn current_drop_card(&self, drag: &DragCard, target: &str) -> Option<VisualItem> {
        if drag.board != self.board
            || drag.view != self.view.id
            || !self.is_kanban()
            || self.kanban.scope.as_ref() != Some(&self.settings_snapshot())
        {
            return None;
        }
        let report = self.kanban.report.as_ref()?;
        if report.board_id != self.board
            || report.view_id != self.view.id
            || report.view_revision != self.view.revision
            || !report.lanes.iter().any(|lane| lane.id == target)
        {
            return None;
        }
        report
            .cards
            .iter()
            .find(|card| card.id == drag.card.id)
            .cloned()
    }
    fn kanban_card(
        &self,
        card: &VisualItem,
        lane: &KanbanLane,
        people_column: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = card.id;
        let title = card.name.clone();
        let editable = self.kanban_editable(cx);
        let key_card = card.clone();
        let options_card = card.clone();
        let options_owner = self.owner.clone();
        let card_focus = self.kanban.focuses[&id].clone();
        let title = Link::new(key(format!("kanban-card-link-{id}")))
            .href(format!(
                "{}/pulses/{id}",
                crate::workspace::BoardDestination::view(self.board, Some(self.view.id)).web_path()
            ))
            .child(title.clone())
            .w_full()
            .min_w_0()
            .px_1()
            .py(rems(0.1875))
            .font_medium()
            .text_size(rems(0.8125))
            .text_color(cx.theme().foreground)
            .hover(|style| style.text_color(cx.theme().primary).text_decoration_1())
            .on_click(cx.listener(move |owner, event, _, cx| {
                owner.activate_item_link(id, title.clone(), event, cx)
            }))
            .into_any_element();
        let update_title = card.name.clone();
        let updates =
            Button::new(format!("kanban-updates-{id}"))
                .icon(IconName::MessageSquare)
                .accessibility_label(format!("Open updates for {}", card.name))
                .ghost()
                .xsmall()
                .p(rems(0.125))
                .on_click(cx.listener(move |owner, _, _, cx| {
                    owner.open_updates(id, update_title.clone(), cx)
                }))
                .into_any_element();
        let options = Button::new(format!("kanban-options-{id}"))
            .icon(IconName::Ellipsis)
            .accessibility_label(format!("Options for {}", card.name))
            .ghost()
            .xsmall()
            .p(rems(0.125))
            .dropdown_menu(move |menu, _, cx| {
                if let Some(owner) = options_owner.upgrade() {
                    owner.update(cx, |owner, cx| {
                        owner.kanban_item_menu(menu, &options_card, cx)
                    })
                } else {
                    menu
                }
            })
            .into_any_element();
        let width = Rc::new(RefCell::new(px(0.)));
        let measured = width.clone();
        let drag = DragCard {
            board: self.board,
            view: self.view.id,
            card: card.clone(),
            lane: lane.clone(),
            people_column: people_column.map(str::to_owned),
            people: card
                .people
                .iter()
                .filter_map(|id| {
                    self.kanban
                        .people
                        .get(id)
                        .map(|person| (id.clone(), person.clone()))
                })
                .collect(),
            avatars: card
                .people
                .iter()
                .filter_map(|id| {
                    self.kanban
                        .avatars
                        .get(id)
                        .map(|image| (id.clone(), image.clone()))
                })
                .collect(),
            width,
        };
        kanban_card_content(
            "kanban",
            card,
            &lane.name,
            people_column,
            &self.kanban.people,
            &self.kanban.avatars,
            title,
            updates,
            options,
            cx,
        )
        .track_focus(&self.kanban.focuses[&id])
        .on_mouse_down(MouseButton::Left, move |_, w, cx| card_focus.focus(w, cx))
        .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
        .on_key_down(cx.listener(move |owner, event: &KeyDownEvent, w, cx| {
            if event.keystroke.modifiers.alt
                && matches!(event.keystroke.key.as_str(), "left" | "right")
                && owner.move_kanban_card(
                    key_card.clone(),
                    if event.keystroke.key == "left" { -1 } else { 1 },
                    w,
                    cx,
                )
            {
                w.prevent_default();
                cx.stop_propagation();
            }
        }))
        .when(editable, |body| {
            body.cursor_grab().on_drag(drag, |drag, _, _, cx| {
                let drag = drag.clone();
                let width = *drag.width.borrow();
                cx.new(|cx| KanbanDragImage {
                    drag,
                    width,
                    _escape: cx.intercept_keystrokes(|event, w, cx| {
                        if event.keystroke.key == "escape" && cx.stop_active_drag(w) {
                            cx.stop_propagation();
                            w.prevent_default();
                        }
                    }),
                })
            })
        })
        .on_prepaint(move |bounds, _, _| *measured.borrow_mut() = bounds.size.width)
        .into_any_element()
    }
    pub(super) fn render_kanban(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let touch = self.presentation.is_touch();
        let mut body = div()
            .id("board-kanban")
            .test_support()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3();
        if let Some(note) = self
            .view
            .settings
            .as_ref()
            .and_then(|settings| settings.configuration_note.as_ref())
            .filter(|note| !note.trim().is_empty())
        {
            let colors = crate::theme::map_palette(cx);
            body = body.child(
                div()
                    .id("kanban-saved-configuration-note")
                    .test_support()
                    .role(Role::Status)
                    .px_3()
                    .py_2()
                    .border_l(px(3.))
                    .border_color(colors.notice_border)
                    .bg(colors.notice_background)
                    .text_color(cx.theme().muted_foreground)
                    .text_size(rems(0.8125))
                    .aria_label(note.clone())
                    .child(note.clone()),
            );
        }
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    map_button("kanban-view-settings", "View settings")
                        .ghost()
                        .on_click(cx.listener(|owner, _, w, cx| owner.open_settings(w, cx))),
                )
                .when(!touch, |toolbar| {
                    toolbar.child(
                        div()
                            .id("kanban-count")
                            .role(Role::Status)
                            .ml_auto()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.loading {
                                "Loading all matching items…".into()
                            } else {
                                self.kanban.report.as_ref().map_or(String::new(), |report| {
                                    format!("{} matching items", report.matched_items)
                                })
                            }),
                    )
                }),
        );
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("kanban-error")
                    .role(Role::Alert)
                    .text_color(cx.theme().danger)
                    .child(error.clone())
                    .child(
                        map_button("kanban-retry", "Retry view")
                            .on_click(cx.listener(|owner, _, w, cx| owner.reload(w, cx))),
                    ),
            );
        }
        if let Some(error) = &self.draft_error {
            body = body.child(
                div()
                    .id("kanban-draft-error")
                    .role(Role::Status)
                    .text_sm()
                    .child(error.clone()),
            );
        }
        if self.draft.is_some() {
            body = body.child(
                div()
                    .id("kanban-preview-notice")
                    .role(Role::Status)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Save the view settings before adding a card to a lane."),
            );
        }
        if self.loading && self.kanban.report.is_none() {
            return body.into_any_element();
        }
        let setup = self.effective_settings().status_column_id.is_none()
            || self
                .kanban
                .report
                .as_ref()
                .is_some_and(|report| !report.issues.is_empty());
        if setup {
            body = body.child(
                div()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().font_semibold().child("Choose a status column"))
                    .child("Kanban groups cards by the labels in a status column.")
                    .children(
                        self.kanban
                            .report
                            .as_ref()
                            .into_iter()
                            .flat_map(|report| report.issues.iter().cloned())
                            .map(|issue| div().text_sm().child(issue)),
                    )
                    .child(
                        map_button("kanban-setup", "Open view settings")
                            .on_click(cx.listener(|owner, _, w, cx| owner.open_settings(w, cx))),
                    ),
            );
            return body.into_any_element();
        }
        let Some(report) = self.kanban.report.clone() else {
            return body.into_any_element();
        };
        let editable = self.kanban_editable(cx);
        let can_add = self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).read.is_editable());
        // GPUI measures a scroll owner's direct child, rather than its overflowing descendants.
        let lane_width =
            report.lanes.len() as f32 * 16.25 + report.lanes.len().saturating_sub(1) as f32;
        let mut lanes = div()
            .flex()
            .flex_shrink_0()
            .items_start()
            .gap_4()
            .pb_5()
            .min_w_full()
            .w(rems(lane_width));
        for lane in &report.lanes {
            self.ensure_lane_entry(&lane.id, w, cx);
            let entry = self.kanban_entry(&lane.id).expect("lane entry initialized");
            let focus = entry.focus.clone();
            let lane_focused = focus.contains_focused(w, cx);
            let hover_group = SharedString::from(format!(
                "kanban-lane-hover-{}",
                self.kanban_entry_key(&lane.id)
            ));
            let cards: Vec<_> = report
                .cards
                .iter()
                .filter(|card| card.status_label_id.as_deref().unwrap_or("") == lane.id)
                .collect();
            let last = cards.len().saturating_sub(1) / 50;
            let page = self
                .kanban
                .pages
                .get(&lane.id)
                .copied()
                .unwrap_or(0)
                .min(last);
            let color =
                gpui_kit::Hsla::parse_hex(&lane.color).unwrap_or(cx.theme().muted_foreground);
            let label = (!lane.id.is_empty()).then(|| lane.id.clone());
            let mut column = div()
                .id(key(format!("kanban-lane-{}", lane.id)))
                .test_support()
                .group(hover_group.clone())
                .track_focus(&focus)
                .w(rems(16.25))
                .flex_none()
                .min_h(rems(15.125))
                .rounded_lg()
                .bg(if cx.theme().mode.is_dark() {
                    cx.theme().muted
                } else {
                    cx.theme().background
                })
                .overflow_hidden()
                .child(
                    div()
                        .px_2()
                        .py(rems(0.6875))
                        .mb_3()
                        .font_medium()
                        .text_sm()
                        .line_height(gpui_kit::relative(1.2))
                        .bg(color)
                        .text_color(crate::theme::view_lane_foreground())
                        .child(format!("{} / {}", lane.name, lane.total)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.625))
                        .px_3()
                        .pb_3()
                        .children(cards.iter().skip(page * 50).take(50).map(|card| {
                            self.kanban_card(card, lane, report.people_column_name.as_deref(), cx)
                        })),
                );
            column = column.when(editable, |column| {
                // Drag-over styles are paint-only in GPUI: this inset border
                // preserves the lane/card layout and paints over its children.
                column
                    .drag_over::<DragCard>(|style, _, _, cx| {
                        style.border_2().border_color(cx.theme().primary)
                    })
                    .on_drop(cx.listener(move |owner, drag: &DragCard, w, cx| {
                        if let Some(card) =
                            owner.current_drop_card(drag, label.as_deref().unwrap_or(""))
                        {
                            owner.change_kanban_status(card, label.clone(), w, cx);
                        }
                    }))
            });
            if can_add {
                let entry = self.kanban_entry(&lane.id).expect("lane entry initialized");
                let lane_id = lane.id.clone();
                let add_lane = lane.id.clone();
                let escape_lane = lane.id.clone();
                let queued = self.kanban.drafts.as_ref().is_some_and(|drafts| {
                    drafts.queued_create.as_deref()
                        == Some(self.kanban_entry_key(&lane.id).as_str())
                });
                let saving = entry.saving || queued;
                let blocked = !editable || saving || self.draft.is_some();
                let name = entry.input.read(cx).value();
                column = column.child(
                    div()
                        .id(key(format!("kanban-add-row-{}", lane.id)))
                        .anchor_scroll(entry.anchor.clone())
                        .capture_key_down(cx.listener(move |owner, event: &KeyDownEvent, w, cx| {
                            if event.keystroke.key == "escape"
                                && owner.kanban_editable(cx)
                                && owner.draft.is_none()
                            {
                                owner.clear_kanban_entry(&escape_lane, w, cx);
                                w.prevent_default();
                                cx.stop_propagation();
                            }
                        }))
                        .mx(rems(0.625))
                        .mb(rems(0.625))
                        .min_h_9()
                        .when(!touch && !lane_focused, |row| {
                            row.opacity(0.)
                                .group_hover(hover_group.clone(), |style| style.opacity(1.))
                        })
                        .flex()
                        .flex_wrap()
                        .gap(rems(0.3125))
                        .child(
                            Input::new(&entry.input)
                                .id(key(format!("kanban-add-{}", lane.id)))
                                .aria_label(format!("Add item to {}", lane.name))
                                .appearance(false)
                                .w_0()
                                .flex_1()
                                .min_w_0()
                                .p_2()
                                .h_auto()
                                .min_h_9()
                                .text_size(rems(0.8125))
                                .disabled(blocked),
                        )
                        .when(!name.is_empty(), |column| {
                            column.child(
                                map_button(format!("kanban-add-submit-{}", lane.id), "Add")
                                    .disabled(blocked)
                                    .on_click(cx.listener(move |owner, _, w, cx| {
                                        owner.add_kanban_item(add_lane.clone(), w, cx)
                                    })),
                            )
                        })
                        .when(saving, |column| {
                            column.child(
                                div()
                                    .id(key(format!("kanban-add-saving-{}", lane.id)))
                                    .role(Role::Status)
                                    .text_xs()
                                    .child("Saving…"),
                            )
                        })
                        .when(entry.error.is_some(), |column| {
                            column.child(
                                div()
                                    .w_full()
                                    .p_1()
                                    .text_xs()
                                    .text_color(cx.theme().danger)
                                    .child(entry.error.clone().unwrap_or_default()),
                            )
                        })
                        .when(entry.error.is_some(), |column| {
                            column.child(
                                map_button(format!("kanban-add-retry-{lane_id}"), "Retry")
                                    .disabled(blocked)
                                    .on_click(cx.listener(move |owner, _, w, cx| {
                                        owner.add_kanban_item(lane_id.clone(), w, cx)
                                    })),
                            )
                        }),
                );
            }
            if cards.len() > 50 {
                let previous = lane.id.clone();
                let next = lane.id.clone();
                column = column.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .p_2()
                        .child(
                            map_button(format!("kanban-previous-{}", lane.id), "Previous")
                                .disabled(page == 0)
                                .on_click(cx.listener(move |owner, _, _, cx| {
                                    owner
                                        .kanban
                                        .pages
                                        .insert(previous.clone(), page.saturating_sub(1));
                                    cx.notify();
                                })),
                        )
                        .child(div().text_xs().child(format!(
                            "{}–{} of {}",
                            page * 50 + 1,
                            cards.len().min((page + 1) * 50),
                            cards.len()
                        )))
                        .child(
                            map_button(format!("kanban-next-{}", lane.id), "Next")
                                .disabled(page == last)
                                .on_click(cx.listener(move |owner, _, _, cx| {
                                    owner.kanban.pages.insert(next.clone(), page + 1);
                                    cx.notify();
                                })),
                        ),
                );
            }
            lanes = lanes.child(column);
        }
        body.child(
            div()
                .id("kanban-lanes")
                .test_support()
                .w_full()
                .min_w_0()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(&self.kanban.scroll)
                .child(lanes),
        )
        .into_any_element()
    }
}
