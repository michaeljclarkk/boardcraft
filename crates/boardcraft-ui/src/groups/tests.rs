//! Interact with the production grouped view; all actions here finish before a write.
use super::Table;
use crate::session;
use boardcraft_mobile_edit_client::{MainTableRead, SavedView, ViewFilters};
use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, ElementId, Entity, MouseButton, ScrollHandle,
    TestAppContext, WindowBounds, WindowOptions, px, size,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use serde_json::json;
use uuid::Uuid;

fn visit(cx: &mut TestAppContext, owner: bool) -> (AnyWindowHandle, Entity<Table>) {
    visit_titles(cx, owner, ["Ink", "Ink"])
}

pub(super) fn visit_titles(
    cx: &mut TestAppContext,
    owner: bool,
    titles: [&str; 2],
) -> (AnyWindowHandle, Entity<Table>) {
    visit_session_titles(cx, owner, titles, session::Session::unavailable())
}

pub(super) fn visit_session_titles(
    cx: &mut TestAppContext,
    owner: bool,
    titles: [&str; 2],
    binding: session::Session,
) -> (AnyWindowHandle, Entity<Table>) {
    let group = |id: &str, item: u128, title: &str| json!({"id":id,"name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[{"id":Uuid::from_u128(item),"revision":1,"title":title}]});
    let groups = serde_json::from_value(json!([
        group("g-a", 59, titles[0]),
        group("g-b", 61, titles[1])
    ]))
    .unwrap();
    let read = MainTableRead::from_response(groups, 7, 1, owner, owner).unwrap();
    visit_session_read(cx, read, binding)
}

fn visit_read(cx: &mut TestAppContext, read: MainTableRead) -> (AnyWindowHandle, Entity<Table>) {
    visit_session_read(cx, read, session::Session::unavailable())
}

fn visit_session_read(
    cx: &mut TestAppContext,
    read: MainTableRead,
    binding: session::Session,
) -> (AnyWindowHandle, Entity<Table>) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1000.), px(800.)),
                ))),
                ..Default::default()
            },
            cx,
            |w, cx| {
                cx.new(|cx| {
                    Table::new(
                        binding,
                        Uuid::from_u128(201),
                        "Review".into(),
                        read,
                        ScrollHandle::new(),
                        w,
                        cx,
                    )
                })
            },
        )
        .unwrap()
    })
}

#[gpui_kit::test]
fn unloaded_group_reserves_all_rows_and_confirmed_empty_group_has_none(cx: &mut TestAppContext) {
    let group = |id: &str, count: usize| json!({"id":id,"name":id,"colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":count});
    let groups = serde_json::from_value(json!([group("pending", 45), group("empty", 0)])).unwrap();
    let read = MainTableRead::from_response(groups, 7, 1, false, false).unwrap();
    assert_eq!(read.groups()[0].item_count(), 45);
    let (handle, table) = visit_read(cx, read);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            let mut columns = super::columns::tests::snapshot(560);
            columns.columns[0].width = 560;
            columns.cells.clear();
            table.columns.accepted = Some(columns);
            cx.notify();
        });
        w.render_frame(cx);
        let first = w.find("loading-row-pending-0").bounds();
        let second = w.find("loading-row-pending-1").bounds();
        assert_eq!(second.top(), first.bottom());
        assert!(w.try_find("loading-row-pending-44").is_none());
        assert!(w.try_find("heading-empty").is_none());
        assert!(w.try_find("name-header-empty").is_none());
        let name = w.find("name-header-pending").bounds();
        let pending_name = w.find(("loading-item", 0usize)).bounds();
        let horizontal_extent = table.read(cx).scroll.max_offset().x;
        assert!(horizontal_extent > px(0.));
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(-horizontal_extent, px(0.))),
            cx,
        );
        assert_eq!(w.find("name-header-pending").bounds().left(), name.left());
        assert_eq!(
            w.find(("loading-item", 0usize)).bounds().left(),
            pending_name.left()
        );
        assert_eq!(table.read(cx).scroll.max_offset().x, horizontal_extent);
        let before = table.read(cx).scroll.max_offset().y;
        assert!(before > px(0.));
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), -before)),
            cx,
        );
        assert!(w.try_find("loading-row-pending-0").is_none());
        assert!(w.find("heading-pending").visible());
        let last = w.find("loading-row-pending-44").bounds();
        assert_eq!(last.size.height, first.size.height);
        assert!(w.find("name-header-empty").visible());
        assert!(w.try_find("loading-row-empty-0").is_none());
        assert_eq!(table.read(cx).scroll.max_offset().y, before);
    })
    .unwrap();
}

#[gpui_kit::test]
fn sticky_group_controls_keep_their_alignment_and_handoff_at_the_group_end(
    cx: &mut TestAppContext,
) {
    let group = |id: &str, start: u128| {
        let items: Vec<_> = (start..start + 42)
            .map(|id| json!({"id":Uuid::from_u128(id),"revision":1,"title":format!("Item {id}")}))
            .collect();
        json!({"id":id,"name":id,"colour":"#443322","revision":1,"collapsed":false,"items":items})
    };
    let groups = serde_json::from_value(json!([group("first", 1), group("second", 51)])).unwrap();
    let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
    let (handle, table) = visit_read(cx, read);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            let mut columns = super::columns::tests::snapshot(720);
            columns.cells.clear();
            table.columns.accepted = Some(columns);
            table.selection_resolved = true;
            cx.notify();
        });
        w.render_frame(cx);
        let viewport = w.find("content-scroll").bounds();
        let name_left = w.find("name-header-first").bounds().left();
        let search = w.find("board-search-input").bounds();
        let title_left = w.find("section-first").bounds().left();
        let distance = px(475.);
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), -distance)),
            cx,
        );
        let pinned = w.find("section-first").bounds();
        assert_eq!(pinned.top(), viewport.top());
        assert_eq!(w.find("columns-first").bounds().top(), pinned.bottom());
        assert!(w.try_find(format!("row-{}", Uuid::from_u128(1))).is_none());
        assert!(w.try_find("section-second").is_none());

        w.scroll(
            "heading-first",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-180.), px(0.))),
            cx,
        );
        w.scroll(
            "heading-first",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-130.))),
            cx,
        );
        assert!(table.read(cx).scroll.offset().x < px(0.));
        assert!(table.read(cx).scroll.offset().y < -distance);
        assert_eq!(w.find("section-first").bounds().left(), title_left);
        assert_eq!(w.find("name-header-first").bounds().left(), name_left);
        assert_eq!(w.find("board-search-input").bounds(), search);
        assert_eq!(w.find("columns-first").bounds().top(), pinned.bottom());

        w.click("check-group-first", cx);
        assert_eq!(table.read(cx).selection.len(), 42);
        w.click("check-group-first", cx);
        assert!(table.read(cx).selection.is_empty());

        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-700.))),
            cx,
        );
        let next = w.find("section-second").bounds();
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                px(0.),
                viewport.top() + px(33.) - next.top(),
            )),
            cx,
        );
        let outgoing = w.find("section-first").bounds();
        assert!(outgoing.top() < viewport.top());
        assert!(outgoing.bottom() < w.find("section-second").bounds().top());

        let remaining = table.read(cx).scroll.max_offset().y;
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), -remaining)),
            cx,
        );
        assert!(w.try_find("section-first").is_none());
        assert!(w.try_find("columns-first").is_none());
        let next = w.find("section-second").bounds();
        assert_eq!(next.top(), viewport.top());
        assert_eq!(w.find("columns-second").bounds().top(), next.bottom());
        assert_eq!(w.find("name-header-second").bounds().left(), name_left);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_window_fills_item_slots_and_a_click_tracks_the_reordered_row(cx: &mut TestAppContext) {
    let first = Uuid::from_u128(59);
    let second = Uuid::from_u128(61);
    let column = Uuid::from_u128(501);
    let groups = serde_json::from_value(json!([{
        "id":"window","name":"Work","colour":"#443322","revision":1,"collapsed":false,
        "item_count":2,"items":[]
    }]))
    .unwrap();
    let read = MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
    let (handle, table) = visit_read(cx, read);
    cx.update_window(handle, |_, w, cx| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = 7;
        let mut structure = columns.clone();
        structure.cells.clear();
        table.update(cx, |table, cx| {
            table.set_column_structure(structure, None, w, cx)
        });
        w.render_frame(cx);
        let reserved = w.find("loading-row-window-0").bounds();
        let items = [first, second].map(|id| boardcraft_mobile_edit_client::SavedItem {
            group_id: None,
            parent_item_id: None,
            id,
            revision: 1,
            title: format!("Item {id}"),
            update_count: 0,
        });
        let mut window = boardcraft_mobile_edit_client::TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 2,
            search_revision: None,
            items: items.to_vec(),
            columns,
            status: None,
        };
        assert!(!table.read(cx).window_matches(&window, 2));
        window.view_revision = 1;
        assert!(table.read(cx).window_matches(&window, 2));
        table.update(cx, |table, cx| {
            table.row_windows.invalidate();
            table.accept_row_window(window, w, cx);
        });
        w.render_frame(cx);
        assert!(w.try_find("loading-row-window-0").is_none());
        assert_eq!(w.find(format!("row-{first}")).bounds(), reserved);
        assert!(table.read(cx).columns.text.is_empty());
        let original = w
            .find(format!("text-cell-{column}-{first}"))
            .bounds()
            .center();
        let scroll = w.find("content-scroll").bounds();
        let groups = serde_json::from_value(json!([{
            "id":"window","name":"Work","colour":"#443322","revision":1,"collapsed":false,
            "items":[items[1], items[0]]
        }]))
        .unwrap();
        table.update(cx, |table, cx| {
            table.read = MainTableRead::from_response(groups, 8, 1, true, true).unwrap();
            table.mount_rows(w, cx);
        });
        w.render_frame(cx);
        assert_eq!(
            w.find(format!("text-cell-{column}-{second}"))
                .bounds()
                .center(),
            original
        );
        w.click_at("content-scroll", original - scroll.origin, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            table.read(cx).columns.text[&(column, second)]
                .read(cx)
                .is_editing()
        );
        assert!(!table.read(cx).columns.text.contains_key(&(column, first)));
        assert!(
            w.find(format!("text-input-{column}-{second}"))
                .focused()
                .unwrap_or(false)
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn item_drag_uses_mouse_names_and_touch_grips_with_shared_cancellation(cx: &mut TestAppContext) {
    use gpui_kit::{App, PlatformInput, TouchEvent, TouchId, TouchPhase, Window, point};

    let first = Uuid::from_u128(59);
    let second = Uuid::from_u128(60);
    let groups = serde_json::from_value(json!([{
        "id": "work", "name": "Work", "colour": "#443322", "revision": 1, "collapsed": false,
        "items": [
            {"id": first, "revision": 1, "title": "Ink"},
            {"id": second, "revision": 1, "title": "Sketch"}
        ]
    }]))
    .unwrap();
    let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
    let (handle, table) = visit_read(cx, read);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let drag = table.read(cx).row_drags["work"].clone();
        let name = w.find(format!("item-{first}")).bounds().center();
        let end = w.find(format!("row-{second}")).bounds();
        let end = point(name.x, end.bottom() - px(5.));
        w.pointer_down(name, MouseButton::Left, cx);
        assert!(drag.borrow().held_by_mouse());
        w.pointer_move(name + point(px(3.), px(0.)), Some(MouseButton::Left), cx);
        assert!(!drag.borrow().is_active());
        w.pointer_up(end, MouseButton::Left, cx);
        assert!(!table.read(cx).pending);

        w.pointer_down(name, MouseButton::Left, cx);
        w.pointer_move(end, Some(MouseButton::Left), cx);
        assert!(drag.borrow().is_active());
        w.press("escape", cx);
        w.pointer_up(end, MouseButton::Left, cx);
        assert!(!drag.borrow().is_held());
        assert!(!table.read(cx).pending);

        table.update(cx, |table, cx| {
            table.set_presentation(crate::UiPresentation::Mobile, cx)
        });
        w.render_frame(cx);
        let touch = |id, phase, position, w: &mut Window, cx: &mut App| {
            let result = w.dispatch_event(
                PlatformInput::Touch(TouchEvent {
                    id: TouchId(id),
                    phase,
                    position,
                    predicted_position: None,
                    timestamp: None,
                    force: None,
                }),
                cx,
            );
            w.render_frame(cx);
            result
        };
        let name = w.find(format!("item-{first}")).bounds().center();
        touch(1, TouchPhase::Started, name, w, cx);
        assert!(!drag.borrow().is_held());
        touch(1, TouchPhase::Cancelled, name, w, cx);

        let grip = w.find(format!("grip-{first}")).bounds().center();
        let end = w.find(format!("row-{second}")).bounds();
        let end = point(grip.x, end.bottom() - px(5.));
        touch(2, TouchPhase::Started, grip, w, cx);
        assert!(drag.borrow().held_by_touch(grip));
        touch(2, TouchPhase::Moved, end, w, cx);
        assert!(drag.borrow().is_active());
        touch(2, TouchPhase::Cancelled, end, w, cx);
        assert!(!drag.borrow().is_held());
        assert!(!table.read(cx).pending);

        touch(3, TouchPhase::Started, grip, w, cx);
        touch(3, TouchPhase::Moved, end, w, cx);
        touch(3, TouchPhase::Ended, end, w, cx);
        assert!(!drag.borrow().is_held());
        assert!(table.read(cx).pending);
    })
    .unwrap();
}

#[gpui_kit::test]
fn restoring_on_a_large_board_reloads_the_ordered_windows(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{
        ArchiveRead, CellValue, SavedItem, TableWindow, TypedCell,
    };

    let restored = Uuid::from_u128(61);
    let neighbour = Uuid::from_u128(101);
    let note = Uuid::from_u128(501);
    let structure = |revision, count| {
        let groups = serde_json::from_value(json!([{
            "id":"work", "name":"Work", "colour":"#443322", "revision":1,
            "collapsed":false, "item_count":count, "items":[]
        }]))
        .unwrap();
        MainTableRead::from_structure_response(groups, revision, 1, true, true).unwrap()
    };
    let inventory = |revision, items: Vec<serde_json::Value>| {
        serde_json::from_value::<ArchiveRead>(json!({
            "board_revision":revision, "can_manage":true, "total":items.len(), "has_more":false,
            "items":items, "groups":[], "next_group_offset":null
        }))
        .unwrap()
        .checked(false, None)
        .unwrap()
    };
    let archived = inventory(
        7,
        vec![json!({
            "id":restored, "title":"Archived sketch", "group_name":"Work", "revision":2,
            "state":1, "effective_state":1, "restorable":true, "group_active":true
        })],
    );
    let mut columns = super::columns::tests::snapshot(240);
    columns.columns.retain(|column| column.id == note);
    columns.cells.clear();
    let first_window = TableWindow {
        offset: 0,
        board_revision: 7,
        view_revision: 1,
        search_revision: None,
        items: (100..148)
            .map(|id| SavedItem {
                group_id: None,
                parent_item_id: None,
                id: Uuid::from_u128(id),
                revision: 1,
                title: format!("Item {id}"),
                update_count: 0,
            })
            .collect(),
        columns: columns.clone(),
        status: None,
    };
    let mut refreshed = first_window.clone();
    refreshed.board_revision = 8;
    refreshed.columns.board_revision = 8;
    refreshed.items.pop();
    refreshed.items.insert(
        1,
        SavedItem {
            group_id: None,
            parent_item_id: None,
            id: restored,
            revision: 3,
            title: "Archived sketch".into(),
            update_count: 0,
        },
    );
    refreshed.columns.cells.push(TypedCell {
        item_id: restored,
        column_id: note,
        revision: 3,
        value: CellValue::Text(Some("Retained value".into())),
    });
    let (handle, table) = visit_read(cx, structure(7, 500));
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.set_column_structure(columns.clone(), None, w, cx);
            table.complete_window_in_test(first_window, w, cx);
            columns.board_revision = 8;
            table.binding = session::Session::with_recovery_restore_for_tests(
                structure(8, 501),
                columns,
                restored,
                archived,
                inventory(8, Vec::new()),
                Some(refreshed),
            );
            table.open_archived_content(w, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(table.read(cx).loaded_item(1), Some(neighbour));
        assert_eq!(w.find("recovery-search").focused(), Some(true));
        w.input("sketch", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(std::time::Duration::from_millis(250));
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("restore-{restored}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("recovery-search").value(), Some("sketch"));
        assert_eq!(
            w.find("recovery-empty").label(),
            Some("No archived items match this search.")
        );
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert!(board.read.is_structure());
        assert_eq!(board.read.groups()[0].item_count(), 501);
        assert_eq!(board.loaded_item(1), Some(restored));
        assert_eq!(board.loaded_item(2), Some(neighbour));
        w.press("escape", cx);
        assert_eq!(
            w.find(format!("text-cell-{note}-{restored}")).label(),
            Some("Notes for Archived sketch: Retained value")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn group_archive_and_undo_keep_a_large_board_windowed(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{SavedItem, TableWindow};

    let retained = Uuid::from_u128(61);
    let structure = |revision, archived: bool| {
        let group = |id, count, revision| {
            json!({"id":id, "name":id, "colour":"#443322", "revision":revision,
                "collapsed":false, "item_count":count, "items":[]})
        };
        let mut groups = vec![group("first", 1, 1)];
        if !archived {
            groups.push(group("recover", 1, if revision == 7 { 1 } else { 3 }));
        }
        groups.push(group("tail", 500, 1));
        let groups = serde_json::from_value(json!(groups)).unwrap();
        MainTableRead::from_structure_response(groups, revision, 1, true, true).unwrap()
    };
    let item = |id| SavedItem {
        group_id: None,
        parent_item_id: None,
        id: Uuid::from_u128(id),
        revision: 1,
        title: format!("Item {id}"),
        update_count: 0,
    };
    let window = |revision, archived: bool| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = revision;
        columns.cells.clear();
        let mut items = vec![item(59)];
        if !archived {
            items.push(item(61));
        }
        items.extend((100..).map(item).take(48 - items.len()));
        TableWindow {
            offset: 0,
            board_revision: revision,
            view_revision: 1,
            search_revision: None,
            items,
            columns,
            status: None,
        }
    };

    let (handle, table) = visit_read(cx, structure(7, false));
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            let initial = window(7, false);
            table.set_column_structure(initial.columns.clone(), None, w, cx);
            table.complete_window_in_test(initial, w, cx);
            table.binding = session::Session::with_group_lifecycle_snapshot_for_tests(
                structure(8, true),
                window(8, true),
                "recover",
                false,
            );
        });
        w.render_frame(cx);
        w.click("add-input-first", cx);
        w.input("Unsaved item", cx);
        w.click("group-menu-recover", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let archive = w.find_by_label("Archive group");
        assert_ne!(archive.disabled(), Some(true));
        let point = archive.bounds().center();
        w.pointer_down(point, MouseButton::Left, cx);
        w.pointer_up(point, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert_eq!(board.read.revision(), 8);
        assert!(board.read.is_structure());
        assert_eq!(board.read.groups()[1].id(), "tail");
        assert_eq!(board.loaded_item(1), Some(Uuid::from_u128(100)));
        assert_eq!(w.find("add-input-first").value(), Some("Unsaved item"));
        assert_eq!(w.find("undo-group").label(), Some("Undo"));
        table.update(cx, |table, _| {
            table.binding = session::Session::with_group_lifecycle_snapshot_for_tests(
                structure(9, false),
                window(9, false),
                "recover",
                true,
            );
        });
        w.click("undo-group", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert_eq!(board.read.revision(), 9);
        assert!(board.read.is_structure());
        assert_eq!(board.read.groups()[1].id(), "recover");
        assert_eq!(board.loaded_item(1), Some(retained));
        assert_eq!(w.find("add-input-first").value(), Some("Unsaved item"));
        assert!(w.try_find("undo-group").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn folding_groups_keeps_a_large_board_windowed(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{SavedItem, TableWindow};

    let first = Uuid::from_u128(59);
    let structure = |board_revision, view_revision, count, work_collapsed, empty_collapsed| {
        let group = |id, count, collapsed| {
            json!({"id":id, "name":id, "colour":"#443322", "revision":1,
                "collapsed":collapsed, "item_count":count, "items":[]})
        };
        let groups = serde_json::from_value(json!([
            group("work", count, work_collapsed),
            group("empty", 0, empty_collapsed)
        ]))
        .unwrap();
        MainTableRead::from_structure_response(groups, board_revision, view_revision, true, true)
            .unwrap()
    };
    let window = |board_revision, view_revision| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = board_revision;
        columns.cells.clear();
        TableWindow {
            offset: 0,
            board_revision,
            view_revision,
            search_revision: None,
            items: (59..107)
                .map(|item| SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: Uuid::from_u128(item),
                    revision: 1,
                    title: format!("Item {item}"),
                    update_count: 0,
                })
                .collect(),
            columns,
            status: None,
        }
    };

    let (handle, table) = visit_read(cx, structure(7, 1, 503, false, false));
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            let initial = window(7, 1);
            table.set_column_structure(initial.columns.clone(), None, w, cx);
            table.complete_window_in_test(initial, w, cx);
            table.binding = session::Session::with_group_fold_for_tests(
                structure(8, 2, 503, true, true),
                window(8, 2),
                &["work", "empty"],
                true,
            );
        });
        w.render_frame(cx);
        assert!(w.find(format!("item-{first}")).visible());
        w.click(format!("check-{first}"), cx);
        w.click("group-menu-work", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let collapse = w.find_by_label("Collapse all groups");
        assert!(w.find_by_label("Collapse group").bounds().top() < collapse.bounds().top());
        assert!(collapse.bounds().top() < w.find_by_label("Move group down").bounds().top());
        let point = collapse.bounds().center();
        w.pointer_down(point, MouseButton::Left, cx);
        w.pointer_up(point, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert!(board.read.is_structure());
        assert_eq!(board.read.view_revision(), 2);
        assert_eq!(board.read.groups()[0].item_count(), 503);
        assert_eq!(board.loaded_item(0), None);
        assert_eq!(board.selection, [first]);
        assert_eq!(board.anchor, Some(first));
        assert_eq!(w.find("fold-work").expanded(), Some(false));
        assert_eq!(w.find("fold-empty").expanded(), Some(false));
        assert!(w.try_find(format!("item-{first}")).is_none());
        table.update(cx, |table, _| {
            table.binding = session::Session::with_group_fold_for_tests(
                structure(9, 3, 503, false, true),
                window(9, 3),
                &["work"],
                false,
            );
        });
        w.click("fold-work", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert!(board.read.is_structure());
        assert_eq!(board.read.view_revision(), 3);
        assert_eq!(board.read.groups()[0].item_count(), 503);
        assert_eq!(board.loaded_item(0), Some(first));
        assert_eq!(w.find("fold-work").expanded(), Some(true));
        assert!(w.find(format!("item-{first}")).visible());
        assert_eq!(w.find(format!("check-{first}")).checked(), Some(true));
        table.update(cx, |table, _| {
            table.binding = session::Session::with_group_fold_for_tests(
                structure(11, 4, 502, true, true),
                window(11, 4),
                &["work"],
                true,
            );
        });
        w.click("fold-work", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert_eq!(board.read.revision(), 11);
        assert_eq!(board.read.view_revision(), 4);
        assert_eq!(board.read.groups()[0].item_count(), 502);
        assert!(board.selection.is_empty());
        assert_eq!(board.anchor, None);
    })
    .unwrap();
}

#[gpui_kit::test]
fn reordering_groups_keeps_a_large_board_windowed(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{SavedItem, TableWindow};

    let first = Uuid::from_u128(59);
    let other = Uuid::from_u128(700);
    let structure = |revision, order: [(&str, usize); 2]| {
        let groups = order.map(|(id, count)| {
            json!({"id":id, "name":id, "colour":"#443322", "revision":revision - 6,
                "collapsed":false, "item_count":count, "items":[]})
        });
        let groups = serde_json::from_value(json!(groups)).unwrap();
        MainTableRead::from_structure_response(groups, revision, 1, true, true).unwrap()
    };
    let window = |revision, ids: Vec<u128>| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = revision;
        columns.cells.clear();
        TableWindow {
            offset: 0,
            board_revision: revision,
            view_revision: 1,
            search_revision: None,
            items: ids
                .into_iter()
                .map(|id| SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: Uuid::from_u128(id),
                    revision: 1,
                    title: format!("Item {id}"),
                    update_count: 0,
                })
                .collect(),
            columns,
            status: None,
        }
    };

    let (handle, table) = visit_read(cx, structure(7, [("work", 501), ("other", 2)]));
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            let initial = window(7, (59..107).collect());
            table.set_column_structure(initial.columns.clone(), None, w, cx);
            table.complete_window_in_test(initial, w, cx);
            table.binding = session::Session::with_group_order_for_tests(
                structure(8, [("other", 2), ("work", 501)]),
                window(8, (700..702).chain(59..105).collect()),
            );
        });
        w.render_frame(cx);
        w.click(format!("check-{first}"), cx);
        w.click("group-menu-work", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let move_up = w.find_by_label("Move group up");
        let move_down = w.find_by_label("Move group down");
        let menu_y = |label| w.find_by_label(label).bounds().top();
        assert!(menu_y("Collapse all groups") < menu_y("Select all items in group"));
        assert!(menu_y("Select all items in group") < menu_y("Rename group"));
        assert!(menu_y("Rename group") < menu_y("Change group colour"));
        assert!(menu_y("Change group colour") < move_up.bounds().top());
        assert!(move_up.bounds().top() < move_down.bounds().top());
        assert!(move_down.bounds().top() < menu_y("Archive group"));
        let point = move_down.bounds().center();
        w.pointer_down(point, MouseButton::Left, cx);
        w.pointer_up(point, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert!(board.read.is_structure());
        assert_eq!(board.read.revision(), 8);
        assert_eq!(board.read.view_revision(), 1);
        let other_group = &board.read.groups()[0];
        let work_group = &board.read.groups()[1];
        assert_eq!((other_group.id(), other_group.item_count()), ("other", 2));
        assert_eq!((work_group.id(), work_group.item_count()), ("work", 501));
        assert_eq!(board.loaded_item(0), Some(other));
        assert_eq!(board.loaded_item(2), Some(first));
        assert!(w.find("fold-other").bounds().top() < w.find("fold-work").bounds().top());
        assert_eq!(w.find(format!("check-{first}")).checked(), Some(true));
        assert_eq!(board.selection, [first]);
        assert_eq!(board.anchor, Some(first));
    })
    .unwrap();
}

#[gpui_kit::test]
fn reordering_an_item_updates_only_its_accepted_window(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{ItemReorder, SavedItem, TableCommand, TableWindow};

    let [other, first, second, third] = [59, 60, 61, 62].map(Uuid::from_u128);
    let structure = |revision| {
        let groups = serde_json::from_value(json!([
            {"id":"other","name":"Other","colour":"#443322","revision":1,
                "collapsed":false,"item_count":1,"items":[]},
            {"id":"work","name":"Work","colour":"#443322","revision":1,
                "collapsed":false,"item_count":503,"items":[]}
        ]))
        .unwrap();
        MainTableRead::from_structure_response(groups, revision, 1, true, true).unwrap()
    };
    let window = |offset, revision, range: &[Uuid]| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = revision;
        columns.actor_id = Uuid::nil();
        columns.cells.clear();
        TableWindow {
            offset,
            board_revision: revision,
            view_revision: 1,
            search_revision: None,
            items: range
                .iter()
                .map(|&id| SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id,
                    revision: if id == first && revision == 8 { 2 } else { 1 },
                    title: format!("Item {}", id.as_u128()),
                    update_count: 0,
                })
                .collect(),
            columns,
            status: None,
        }
    };
    let (handle, table) = visit_read(cx, structure(7));
    let (first_entity, other_entity, scroll, other_bounds) = cx
        .update_window(handle, |_, w, cx| {
            let initial = window(0, 7, &(59..107).map(Uuid::from_u128).collect::<Vec<_>>());
            table.update(cx, |board, cx| {
                board.set_column_structure(initial.columns.clone(), None, w, cx);
                board.complete_window_in_test(initial, w, cx);
            });
            w.render_frame(cx);
            w.click(format!("check-{first}"), cx);
            w.click("add-input-other", cx);
            w.input("Retain this draft", cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-24.))),
                cx,
            );
            let board = table.read(cx);
            let previous = (
                board.rows[&first].entity_id(),
                board.rows[&other].entity_id(),
                board.scroll.offset(),
                w.find(format!("row-{other}")).bounds(),
            );
            assert!(previous.2.y < px(0.));
            let command = TableCommand::Reorder {
                id: first,
                command: ItemReorder::new(Uuid::from_u128(700), "work", third, true, 7, 1),
            };
            table.update(cx, |board, cx| {
                board.binding = session::Session::with_windowed_command_for_tests(
                    structure(8),
                    window(1, 8, &[second, third, first]),
                    vec![],
                    command.clone(),
                    Ok(()),
                );
                board.submit(command, None, w, cx);
            });
            assert!(table.read(cx).pending);
            assert_eq!(table.read(cx).loaded_item(1), Some(first));
            previous
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert_eq!(board.read.revision(), 8);
        assert_eq!(board.read.groups()[1].item_count(), 503);
        assert_eq!(board.loaded_item(0), Some(other));
        assert_eq!(board.loaded_item(1), Some(second));
        assert_eq!(board.loaded_item(2), Some(third));
        assert_eq!(board.loaded_item(3), Some(first));
        assert_eq!(board.loaded_item(4), Some(Uuid::from_u128(63)));
        assert_eq!(board.rows[&first].entity_id(), first_entity);
        assert_eq!(board.rows[&other].entity_id(), other_entity);
        assert_eq!(board.scroll.offset(), scroll);
        assert_eq!(w.find(format!("row-{other}")).bounds(), other_bounds);
        assert_eq!(w.find("add-input-other").value(), Some("Retain this draft"));
        assert_eq!(board.selection, [first]);
        assert_eq!(w.find(format!("check-{first}")).checked(), Some(true));
        assert!(
            w.find(format!("row-{third}")).bounds().top()
                < w.find(format!("row-{first}")).bounds().top()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_reorder_acknowledgement_preserves_an_already_refreshed_live_projection(
    cx: &mut TestAppContext,
) {
    use boardcraft_mobile_edit_client::{ItemReorder, SavedItem, TableCommand, TableWindow};

    let first = Uuid::from_u128(59);
    let second = Uuid::from_u128(60);
    let structure = |revision| {
        let groups = serde_json::from_value(json!([{
            "id":"work", "name":"Work", "colour":"#443322", "revision":1,
            "collapsed":false, "item_count":503, "items":[]
        }]))
        .unwrap();
        MainTableRead::from_structure_response(groups, revision, 1, true, true).unwrap()
    };
    let window = |revision, ids: Vec<Uuid>| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = revision;
        columns.cells.clear();
        TableWindow {
            offset: 0,
            board_revision: revision,
            view_revision: 1,
            search_revision: None,
            items: ids
                .into_iter()
                .map(|id| SavedItem {
                    group_id: None,
                    id,
                    parent_item_id: None,
                    revision: if id == first { revision - 6 } else { 1 },
                    title: format!("Item {}", id.as_u128()),
                    update_count: 0,
                })
                .collect(),
            columns,
            status: None,
        }
    };
    let initial_ids: Vec<_> = (59..107).map(Uuid::from_u128).collect();
    let (handle, table) = visit_read(cx, structure(7));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |board, cx| {
            let initial = window(7, initial_ids.clone());
            board.set_column_structure(initial.columns.clone(), None, w, cx);
            board.complete_window_in_test(initial, w, cx);
            let command = TableCommand::Reorder {
                id: first,
                command: ItemReorder::new(Uuid::from_u128(700), "work", second, true, 7, 1),
            };
            board.binding = session::Session::with_windowed_command_for_tests(
                structure(8),
                window(8, vec![second, first]),
                vec![],
                command.clone(),
                Ok(()),
            );
            board.submit(command, None, w, cx);
            assert!(board.pending);
            // The live refresh has already installed a newer order by the time the write finishes.
            let live = window(9, initial_ids);
            board.finish_external_board(
                structure(9),
                Some((live.columns.clone(), None)),
                Some(live),
                w,
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert_eq!(board.read.revision(), 9);
        assert_eq!(board.loaded_item(0), Some(first));
        assert_eq!(board.loaded_item(1), Some(second));
        assert!(board.message.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn moving_one_item_to_another_group_keeps_the_large_board_windowed(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{SavedItem, TableCommand, TableWindow};

    let structure = |revision, moved: usize| {
        let groups = serde_json::from_value(json!([
            {"id":"target", "name":"Target", "colour":"#a25ddc", "revision":1,
                "collapsed":false, "item_count":moved, "items":[]},
            {"id":"source", "name":"Source", "colour":"#443322", "revision":1,
                "collapsed":false, "item_count":503 - moved, "items":[]}
        ]))
        .unwrap();
        MainTableRead::from_structure_response(groups, revision, 1, true, true).unwrap()
    };
    let first = Uuid::from_u128(59);
    let window = |revision| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = revision;
        columns.cells.clear();
        TableWindow {
            offset: 0,
            board_revision: revision,
            view_revision: 1,
            search_revision: None,
            items: (59..107)
                .map(|id| SavedItem {
                    group_id: None,
                    id: Uuid::from_u128(id),
                    parent_item_id: None,
                    revision: if id == 59 { revision - 6 } else { 1 },
                    title: format!("Item {id}"),
                    update_count: 0,
                })
                .collect(),
            columns,
            status: None,
        }
    };
    let (handle, table) = visit_read(cx, structure(7, 0));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |board, cx| {
            let initial = window(7);
            board.set_column_structure(initial.columns.clone(), None, w, cx);
            board.complete_window_in_test(initial, w, cx);
            board.binding = session::Session::with_windowed_command_for_tests(
                structure(8, 1),
                window(8),
                vec![],
                TableCommand::Move {
                    id: first,
                    group: "target".into(),
                    revision: 1,
                },
                Ok(()),
            );
            board.open_editor(super::Kind::Move(first), w, cx);
        });
        w.render_frame(cx);
        w.click("confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile && board.editor.is_none());
        assert!(board.read.is_structure());
        assert_eq!(board.read.revision(), 8);
        assert_eq!(board.read.groups()[0].items()[0].id, first);
        assert_eq!(board.read.groups()[1].item_count(), 502);
        assert_eq!(board.loaded_item(0), Some(first));
        assert_ne!(w.find(format!("check-{first}")).disabled(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn adding_an_item_inline_keeps_the_accepted_board_windowed(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{EditError, SavedItem, TableCommand, TableWindow};

    let title = "Sketch a draft";
    let other_draft = "Keep this draft";
    let first = Uuid::from_u128(59);
    let input = "add-input-work";
    let other_input = "add-input-other";
    let add = "create-work";
    let retry = "retry-create-work";
    let structure = |item_count| {
        let groups = serde_json::from_value(json!([
            {"id":"work","name":"Work","colour":"#443322","revision":1,
                "collapsed":false,"item_count":item_count,"items":[]},
            {"id":"other","name":"Other","colour":"#443322","revision":1,
                "collapsed":false,"item_count":0,"items":[]},
            {"id":"more","name":"More","colour":"#443322","revision":1,
                "collapsed":false,"item_count":503,"items":[]}
        ]))
        .unwrap();
        MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap()
    };
    let columns = || {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = 7;
        columns.actor_id = Uuid::nil();
        columns.cells.clear();
        columns
    };
    let create_session = |id, result| {
        session::Session::with_windowed_command_for_tests(
            structure(2),
            TableWindow {
                offset: 1,
                board_revision: 7,
                view_revision: 1,
                search_revision: None,
                items: vec![SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id,
                    revision: 1,
                    title: title.into(),
                    update_count: 0,
                }],
                columns: columns(),
                status: None,
            },
            vec![],
            TableCommand::Create {
                id,
                group: "work".into(),
                title: title.into(),
                parent: None,
            },
            result,
        )
    };

    let (handle, table) = visit_read(cx, structure(1));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |board, cx| {
            let initial = TableWindow {
                offset: 0,
                board_revision: 7,
                view_revision: 1,
                search_revision: None,
                items: (59..107)
                    .map(|item| SavedItem {
                        group_id: None,
                        parent_item_id: None,
                        id: Uuid::from_u128(item),
                        revision: 1,
                        title: format!("Item {item}"),
                        update_count: 0,
                    })
                    .collect(),
                columns: columns(),
                status: None,
            };
            board.set_column_structure(initial.columns.clone(), None, w, cx);
            board.complete_window_in_test(initial, w, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    let (id, existing, offset, bounds) = cx
        .update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find(add).is_none());
            w.click(format!("check-{first}"), cx);
            w.click(other_input, cx);
            w.input(other_draft, cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-24.))),
                cx,
            );
            w.click(input, cx);
            w.input("  ", cx);
            assert_eq!(w.find(add).label(), Some("Add"));
            w.press("enter", cx);
            assert!(!table.read(cx).pending);
            assert_eq!(w.find(input).value(), Some("  "));
            w.press("escape", cx);
            assert!(w.try_find(add).is_none());

            w.input(title, cx);
            assert_eq!(w.find(add).label(), Some("Add"));
            let id = table.read(cx).entries["work"].proposed;
            table.update(cx, |board, _| {
                board.binding = create_session(id, Err(EditError::Transport));
            });
            let existing = table.read(cx).rows[&first].entity_id();
            let offset = table.read(cx).scroll.offset();
            let bounds = w.find(format!("row-{first}")).bounds();
            assert!(offset.y < px(0.));
            w.click(add, cx);
            assert!(table.read(cx).pending);
            assert!(w.try_find("add-saving").is_none());
            assert_eq!(w.find(add).disabled(), Some(true));
            (id, existing, offset, bounds)
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).reconcile);
        assert_eq!(w.find(input).value(), Some(title));
        assert_eq!(w.find(retry).label(), Some("Retry"));
        table.update(cx, |board, _| {
            board.binding = create_session(id, Ok(()));
        });
        w.click(retry, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile);
        assert!(board.read.is_structure());
        assert_eq!(board.read.revision(), 7);
        assert_eq!(board.read.view_revision(), 1);
        assert_eq!(board.read.groups()[0].item_count(), 2);
        assert_eq!(board.read.groups()[2].item_count(), 503);
        assert_eq!(board.loaded_item(0), Some(first));
        assert_eq!(board.rows[&first].entity_id(), existing);
        assert_eq!(board.selection, [first]);
        assert_eq!(board.scroll.offset(), offset);
        assert_eq!(w.find(format!("row-{first}")).bounds(), bounds);
        assert_eq!(w.find(other_input).value(), Some(other_draft));
        assert_eq!(board.loaded_item(1), Some(id));
        assert_eq!(board.loaded_item(2), Some(Uuid::from_u128(60)));
        assert_eq!(board.item_title(id, cx).as_deref(), Some(title));
        assert_eq!(w.find(format!("item-{id}")).label(), Some(title));
        assert!(w.try_find(add).is_none());
        assert!(w.try_find(retry).is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn editing_a_group_on_a_large_board_keeps_the_draft_after_review(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{EditError, SavedItem, TableCommand, TableWindow};

    let draft = "Draft work ";
    let colour = "#00c875";
    let colour_button = "group-use-colour-#00c875";
    let first = Uuid::from_u128(59);
    let structure = |board_revision, group_revision, name, colour| {
        let groups = serde_json::from_value(json!([
            {"id":"work","name":name,"colour":colour,"revision":group_revision,
                "collapsed":false,"item_count":503,"items":[]},
            {"id":"empty","name":"Empty","colour":"#443322","revision":1,
                "collapsed":false,"item_count":0,"items":[]}
        ]))
        .unwrap();
        MainTableRead::from_structure_response(groups, board_revision, 1, true, true).unwrap()
    };
    let window = |board_revision| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = board_revision;
        columns.cells.clear();
        TableWindow {
            offset: 0,
            board_revision,
            view_revision: 1,
            search_revision: None,
            items: (59..107)
                .map(|item| SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: Uuid::from_u128(item),
                    revision: 1,
                    title: format!("Item {item}"),
                    update_count: 0,
                })
                .collect(),
            columns,
            status: None,
        }
    };
    let command = |board_revision, group_revision| TableCommand::GroupFields {
        id: "work".into(),
        revision: Some(group_revision),
        board_revision,
        name: draft.into(),
        colour: colour.into(),
    };

    let (handle, table) = visit_read(cx, structure(7, 1, "Work", "#443322"));
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |board, cx| {
            let initial = window(7);
            board.set_column_structure(initial.columns.clone(), None, w, cx);
            board.complete_window_in_test(initial, w, cx);
            board.binding = session::Session::with_windowed_command_for_tests(
                structure(8, 2, "Edited elsewhere", "#a25ddc"),
                window(8),
                vec![],
                command(7, 1),
                Err(EditError::Conflict),
            );
        });
        w.render_frame(cx);
        w.click("group-menu-work", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let rename = w.find_by_label("Rename group").bounds().center();
        w.pointer_down(rename, MouseButton::Left, cx);
        w.pointer_up(rename, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("group-name").value(), Some("Work"));
        w.press("ctrl-a", cx);
        let within_limit = "😀".repeat(80);
        w.input(&within_limit, cx);
        w.input("x", cx);
        assert_eq!(w.find("group-name").value(), Some(within_limit.as_str()));
        w.press("ctrl-a", cx);
        w.input(draft, cx);
        w.click(colour_button, cx);
        w.click("confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(table.read(cx).read.revision(), 7);
        let editor = table.read(cx).editor.as_ref().unwrap().read(cx);
        assert!(editor.message.contains("Board changed elsewhere"));
        assert_eq!(w.find("group-name").value(), Some(draft));
        assert_eq!(w.find(colour_button).checked(), Some(true));
        w.click("review", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(table.read(cx).read.revision(), 8);
        assert_eq!(w.find("group-name").value(), Some(draft));
        assert_eq!(w.find(colour_button).checked(), Some(true));
        w.click("adopt", cx);
        assert_eq!(table.read(cx).read.groups()[0].name(), "Edited elsewhere");
        assert_eq!(w.find("group-name").value(), Some(draft));
        assert_eq!(w.find(colour_button).checked(), Some(true));
        table.update(cx, |board, _| {
            board.binding = session::Session::with_windowed_command_for_tests(
                structure(9, 3, draft.trim(), colour),
                window(9),
                vec![],
                command(8, 2),
                Ok(()),
            );
        });
        w.click("confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile && board.editor.is_none());
        assert!(board.read.is_structure());
        assert_eq!(board.read.revision(), 9);
        assert_eq!(board.read.view_revision(), 1);
        let groups = board.read.groups();
        assert_eq!((groups[0].id(), groups[1].id()), ("work", "empty"));
        assert_eq!(groups[0].name(), draft.trim());
        assert_eq!(groups[0].colour(), colour);
        assert_eq!(groups[0].revision(), 3);
        assert_eq!(groups[0].item_count(), 503);
        assert_eq!(board.loaded_item(0), Some(first));
        assert!(w.find(format!("item-{first}")).visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn moving_selected_rows_on_a_large_board_keeps_the_destination_after_review(
    cx: &mut TestAppContext,
) {
    use boardcraft_mobile_edit_client::{
        EditError, SavedItem, SelectionAction, TableCommand, TableWindow,
    };

    let first = Uuid::from_u128(59);
    let second = Uuid::from_u128(60);
    let target = "target";
    let structure = |revision, source_count, target_count, target_name| {
        let source = json!({"id":"work","name":"Work","colour":"#443322","revision":revision,
            "collapsed":false,"item_count":source_count,"items":[]});
        let destination = json!({"id":target,"name":target_name,"colour":"#a25ddc","revision":revision,
            "collapsed":false,"item_count":target_count,"items":[]});
        let groups = serde_json::from_value(json!(if revision == 7 {
            [destination, source]
        } else {
            [source, destination]
        }))
        .unwrap();
        MainTableRead::from_structure_response(groups, revision, 1, true, true).unwrap()
    };
    let window = |board_revision, start: u128| {
        let mut columns = super::columns::tests::snapshot(240);
        columns.board_revision = board_revision;
        columns.cells.clear();
        TableWindow {
            offset: 0,
            board_revision,
            view_revision: 1,
            search_revision: None,
            items: (start..start + 48)
                .map(|item| SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: Uuid::from_u128(item),
                    revision: 1,
                    title: format!("Item {item}"),
                    update_count: 0,
                })
                .collect(),
            columns,
            status: None,
        }
    };
    let command = |board_revision, second_revision, first_revision| TableCommand::Selection {
        operation: Uuid::nil(),
        board_revision,
        items: vec![(second, second_revision), (first, first_revision)],
        action: SelectionAction::Move(target.into()),
    };

    let (handle, table) = visit_read(cx, structure(7, 503, 0, "Target"));
    cx.simulate_window_resize(handle, size(px(393.), px(800.)));
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |board, cx| {
            board.set_presentation(crate::UiPresentation::Mobile, cx);
            let initial = window(7, 59);
            board.set_column_structure(initial.columns.clone(), None, w, cx);
            board.complete_window_in_test(initial, w, cx);
            board.binding = session::Session::with_windowed_command_for_tests(
                structure(8, 503, 0, "Renamed target"),
                window(8, 61),
                vec![
                    SavedItem {
                        group_id: None,
                        parent_item_id: None,
                        id: first,
                        revision: 2,
                        title: "Edited first item".into(),
                        update_count: 0,
                    },
                    SavedItem {
                        group_id: None,
                        parent_item_id: None,
                        id: second,
                        revision: 3,
                        title: "Edited second item".into(),
                        update_count: 0,
                    },
                ],
                command(7, 1, 1),
                Err(EditError::Conflict),
            );
        });
        w.render_frame(cx);
        w.click(format!("check-{second}"), cx);
        w.click(format!("check-{first}"), cx);
        assert!(
            w.find("board-selection-bar").bounds().bottom()
                < w.find("content-scroll").bounds().bottom()
        );
        w.scroll(
            "board-selection-bar",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-320.), px(0.))),
            cx,
        );
        w.click("move-selected", cx);
        w.render_frame(cx);
        assert_eq!(w.find("move-destination-board").value(), Some("Review"));
        assert_eq!(w.find("confirm").label(), Some("Confirm"));
        assert_eq!(w.find("move-destination-group").value(), Some("Target"));
        w.click("confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(table.read(cx).read.revision(), 7);
        let editor = table.read(cx).editor.as_ref().unwrap().read(cx);
        assert!(editor.message.contains("Board changed elsewhere"));
        assert_eq!(w.find("move-destination-group").value(), Some("Target"));
        w.click("review", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(table.read(cx).read.revision(), 8);
        assert_eq!(table.read(cx).selection, [second, first]);
        let editor = table.read(cx).editor.as_ref().unwrap().read(cx);
        assert!(
            editor
                .message
                .contains("Edited second item revision 3 · Edited first item revision 2")
        );
        assert!(matches!(editor.phase, super::Phase::Reviewed));
        w.click("adopt", cx);
        w.render_frame(cx);
        assert_eq!(
            w.find("move-destination-group").value(),
            Some("Renamed target")
        );
        assert_eq!(table.read(cx).read.revision(), 8);
        assert!(!table.read(cx).pending);
        table.update(cx, |board, _| {
            board.binding = session::Session::with_windowed_command_for_tests(
                structure(9, 501, 2, "Renamed target"),
                window(9, 61),
                vec![],
                command(8, 3, 2),
                Ok(()),
            );
        });
        w.click("confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending && !board.reconcile && board.editor.is_none());
        assert!(board.read.is_structure());
        assert_eq!(board.read.revision(), 9);
        assert_eq!(board.read.groups()[0].item_count(), 501);
        assert_eq!(board.read.groups()[1].item_count(), 2);
        assert!(board.selection.is_empty());
        assert_eq!(board.loaded_item(0), Some(Uuid::from_u128(61)));
    })
    .unwrap();
}

#[gpui_kit::test]
fn scrolling_an_editing_row_out_and_back_keeps_its_unsaved_name(cx: &mut TestAppContext) {
    let first = Uuid::from_u128(1);
    let items: Vec<_> = (1..=45)
        .map(|id| json!({"id":Uuid::from_u128(id),"revision":1,"title":format!("Item {id}")}))
        .collect();
    let groups = serde_json::from_value(json!([{
        "id":"long","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":items
    }]))
    .unwrap();
    let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
    let (handle, table) = visit_read(cx, read);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.double_click(format!("item-{first}"), cx);
        w.press("ctrl-a", cx);
        w.input("Unsaved name", cx);
        let input = format!("edit-name-{first}");
        assert_eq!(w.find(input.clone()).value(), Some("Unsaved name"));
        let distance = table.read(cx).scroll.max_offset().y;
        for delta in [-distance, distance] {
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
                cx,
            );
            assert!(table.read(cx).rows[&first].read(cx).is_editing());
            assert_eq!(
                table.read(cx).rows[&first].read(cx).accepted_title(),
                "Item 1"
            );
        }
        assert_eq!(w.find(input).value(), Some("Unsaved name"));
    })
    .unwrap();
}

fn advance_search(cx: &mut TestAppContext, millis: u64) {
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(std::time::Duration::from_millis(millis));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn touch_updates_action_and_row_context_menu_keep_existing_commands(cx: &mut TestAppContext) {
    let (window, table) = visit(cx, true);
    cx.update(|cx| cx.set_reduce_motion(true));
    let item = Uuid::from_u128(59);
    cx.update_window(window, |_, window, cx| {
        table.update(cx, |table, cx| {
            table.set_presentation(crate::UiPresentation::Mobile, cx)
        });
        window.render_frame(cx);
        assert_eq!(window.find("fold-g-a").expanded(), Some(true));
        assert!(window.find("group-menu-g-a").visible());
        assert!(window.try_find(format!("item-menu-{item}")).is_none());
        assert_eq!(
            window.find(format!("item-updates-{item}")).label(),
            Some("Open updates for Ink")
        );
        assert_eq!(
            window.find(format!("grip-{item}")).label(),
            Some("Drag Ink")
        );
        assert!(
            window
                .find(format!("item-updates-{item}"))
                .bounds()
                .size
                .height
                >= px(40.)
        );
        window.right_click(format!("name-cell-{item}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find_by_label("Open updates").visible());
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("group-menu-g-a", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let rename = window.find_by_label("Rename group").bounds().center();
        window.pointer_down(rename, MouseButton::Left, cx);
        window.pointer_up(rename, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("group-name").visible());
        assert!(window.find("cancel").bounds().size.height >= px(40.));
        assert!(window.find("close").visible());
        window.click("close", cx);
        assert!(table.read(cx).editor.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn touch_fold_tracks_the_same_local_collapse_state(cx: &mut TestAppContext) {
    let (window, table) = visit(cx, false);
    cx.update_window(window, |_, window, cx| {
        table.update(cx, |table, cx| {
            table.set_presentation(crate::UiPresentation::Mobile, cx)
        });
        window.render_frame(cx);
        window.click("fold-g-b", cx);
        assert_eq!(window.find("fold-g-b").expanded(), Some(false));
        assert!(
            window
                .try_find(format!("item-{}", Uuid::from_u128(61)))
                .is_none()
        );
        window.click("fold-g-b", cx);
        assert_eq!(window.find("fold-g-b").expanded(), Some(true));
        assert!(!table.read(cx).pending);
    })
    .unwrap();
}

#[gpui_kit::test]
fn shared_dock_follows_mobile_editor_and_can_be_enabled_on_desktop(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(handle, size(px(390.), px(820.)));
    let ink = Uuid::from_u128(59);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.set_presentation(crate::UiPresentation::Mobile, cx)
        });
        w.render_frame(cx);
        assert!(w.try_find("mobile-quick-find").is_some());
        assert!(w.try_find("board-search-input").is_none());
        w.double_click(format!("item-{ink}"), cx);
        assert!(w.try_find(format!("edit-name-{ink}")).is_some());
        assert!(w.try_find("mobile-quick-find").is_none());
        w.press("escape", cx);
        assert!(w.try_find("mobile-quick-find").is_some());
        w.click("mobile-quick-find", cx);
        w.input("Sketch", cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(format!("item-{ink}")).is_none());
        assert!(w.try_find("mobile-find-cancel").is_some());
        w.press("tab", cx);
        assert!(w.try_find("mobile-find-cancel").is_some());
        table.update(cx, |table, cx| table.focus_item(ink, w, cx));
        w.render_frame(cx);
        assert_eq!(w.find("mobile-quick-find").value(), Some(""));
        assert_eq!(w.find(format!("check-{ink}")).checked(), Some(true));
        table.update(cx, |table, cx| {
            table.set_presentation(crate::UiPresentation::Desktop, cx);
            table.set_dock_visible(true, cx);
        });
        w.render_frame(cx);
        assert!(w.try_find("mobile-quick-find").is_some());
        assert!(w.try_find("board-search-input").is_none());
        table.update(cx, |table, cx| {
            table.set_host_busy(true, cx);
            assert!(table.dismiss_top(w, cx));
        });
        w.render_frame(cx);
        assert_eq!(w.find(format!("item-{ink}")).disabled(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn realtime_name_refresh_preserves_row_identity_and_sibling_draft(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    let ink = Uuid::from_u128(59);
    let sketch = Uuid::from_u128(61);
    let snapshot = |revision, title: &str| {
        let groups = serde_json::from_value(json!([
            {"id":"g-a","name":"Remote group","colour":"#443322","revision":9,
                "collapsed":true,"items":[{"id":ink,"revision":revision,"title":title}]},
            {"id":"g-b","name":"Other remote group","colour":"#443322","revision":9,
                "collapsed":true,"items":[{"id":sketch,"revision":9,"title":"Remote sibling"}]}
        ]))
        .unwrap();
        MainTableRead::from_response(groups, 99, 99, true, true).unwrap()
    };
    let identities = cx
        .update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click(format!("check-{ink}"), cx);
            w.double_click(format!("item-{sketch}"), cx);
            w.press("ctrl-a", cx);
            w.input("Unsubmitted sibling", cx);
            let table = table.read(cx);
            (
                table.rows[&ink].entity_id(),
                table.rows[&sketch].entity_id(),
                table.subscriptions.len(),
            )
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.folds.insert("g-a".into(), true);
            let offset = table.scroll.offset();
            table.finish_external_change(ink, Ok(snapshot(2, "Accepted elsewhere")), cx);
            assert_eq!(table.rows[&ink].entity_id(), identities.0);
            assert_eq!(table.rows[&sketch].entity_id(), identities.1);
            assert_eq!(table.subscriptions.len(), identities.2);
            assert_eq!(table.scroll.offset(), offset);
            assert_eq!(table.selection, [ink]);
            assert_eq!(table.folds.get("g-a"), Some(&true));
            assert_eq!(
                table.rows[&ink].read(cx).accepted_title(),
                "Accepted elsewhere"
            );
            assert_eq!(table.rows[&sketch].read(cx).accepted_title(), "Sketch");
            assert_eq!(table.read.groups()[0].name(), "Work");
            assert_eq!(table.read.revision(), 7);
            table.finish_external_change(ink, Ok(snapshot(1, "Stale")), cx);
            assert_eq!(
                table.rows[&ink].read(cx).accepted_title(),
                "Accepted elsewhere"
            );
        });
        w.render_frame(cx);
        assert_eq!(
            w.find(format!("edit-name-{sketch}")).value(),
            Some("Unsubmitted sibling")
        );
        assert_eq!(w.find(format!("edit-name-{sketch}")).focused(), Some(true));
        // An event for the edited target cannot replace its accepted baseline.
        table.update(cx, |table, cx| {
            table.finish_external_change(sketch, Ok(snapshot(3, "Later")), cx);
            assert_eq!(table.rows[&sketch].read(cx).accepted_title(), "Sketch");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_freshness_applies_a_peers_cell_and_title_without_touching_local_drafts(
    cx: &mut TestAppContext,
) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    let ink = Uuid::from_u128(59);
    let sketch = Uuid::from_u128(61);
    let identities = cx
        .update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            table.update(cx, |table, cx| {
                let mut columns = super::columns::tests::snapshot(560);
                columns.cells.clear();
                table.columns.accepted = Some(columns);
                table.folds.insert("g-a".into(), true);
                table.selection = vec![ink];
                cx.notify();
            });
            w.render_frame(cx);
            w.double_click(format!("item-{sketch}"), cx);
            w.press("ctrl-a", cx);
            w.input("Unsaved sibling", cx);
            let table = table.read(cx);
            (
                table.rows[&ink].entity_id(),
                table.rows[&sketch].entity_id(),
            )
        })
        .unwrap();
    cx.update_window(handle, |_, w, cx| {
        let groups = serde_json::from_value(json!([
            {"id":"g-a","name":"Work","colour":"#443322","revision":2,
                "collapsed":false,"items":[{"id":ink,"revision":2,"title":"Peer title"}]},
            {"id":"g-b","name":"Work","colour":"#443322","revision":1,
                "collapsed":false,"items":[{"id":sketch,"revision":1,"title":"Sketch"}]}
        ]))
        .unwrap();
        let read = MainTableRead::from_response(groups, 9, 1, true, true).unwrap();
        let mut columns = super::columns::tests::snapshot(560);
        columns.board_revision = 9;
        columns.cells = vec![boardcraft_mobile_edit_client::TypedCell {
            column_id: Uuid::from_u128(501),
            item_id: ink,
            revision: 2,
            value: boardcraft_mobile_edit_client::CellValue::Text(Some("Peer note".into())),
        }];
        table.update(cx, |table, cx| {
            table.finish_external_board(read, Some((columns, None)), None, w, cx);
            assert_eq!(table.rows[&ink].entity_id(), identities.0);
            assert_eq!(table.rows[&sketch].entity_id(), identities.1);
            assert_eq!(table.rows[&ink].read(cx).accepted_title(), "Peer title");
            assert_eq!(table.rows[&sketch].read(cx).accepted_title(), "Sketch");
            assert!(table.rows[&sketch].read(cx).is_editing());
            assert_eq!(table.folds.get("g-a"), Some(&true));
            assert_eq!(table.selection, [ink]);
            assert_eq!(table.read.revision(), 9);
            let cell = table
                .accepted_value(Uuid::from_u128(501), ink)
                .expect("peer cell");
            assert_eq!(
                cell.value,
                boardcraft_mobile_edit_client::CellValue::Text(Some("Peer note".into()))
            );
        });
        w.render_frame(cx);
        assert_eq!(
            w.find(format!("edit-name-{sketch}")).value(),
            Some("Unsaved sibling")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_peer_cell_edit_updates_only_that_item(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    let ink = Uuid::from_u128(59);
    let sketch = Uuid::from_u128(61);
    let identities = cx
        .update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            table.update(cx, |table, cx| {
                let mut columns = super::columns::tests::snapshot(560);
                for cell in &mut columns.cells {
                    cell.value =
                        boardcraft_mobile_edit_client::CellValue::Text(Some("Before".into()));
                }
                table.accept_columns(columns, w, cx);
                table.folds.insert("g-a".into(), true);
                table.selection = vec![ink];
                (
                    table.rows[&ink].entity_id(),
                    table.rows[&sketch].entity_id(),
                    table.scroll.offset(),
                )
            })
        })
        .unwrap();
    cx.update_window(handle, |_, w, cx| {
        let mut columns = super::columns::tests::snapshot(560);
        columns.cells = vec![
            boardcraft_mobile_edit_client::TypedCell {
                column_id: Uuid::from_u128(501),
                item_id: ink,
                revision: 2,
                value: boardcraft_mobile_edit_client::CellValue::Text(Some("Peer note".into())),
            },
            boardcraft_mobile_edit_client::TypedCell {
                column_id: Uuid::from_u128(501),
                item_id: sketch,
                revision: 1,
                value: boardcraft_mobile_edit_client::CellValue::Text(Some("Before".into())),
            },
        ];
        table.update(cx, |table, cx| {
            table.finish_external_cell(
                ink,
                boardcraft_mobile_edit_client::SavedItem {
                    group_id: None,
                    parent_item_id: None,
                    id: ink,
                    revision: 2,
                    title: "Ink".into(),
                    update_count: 0,
                },
                columns,
                Some(boardcraft_mobile_edit_client::StatusTable {
                    column_id: Uuid::from_u128(500),
                    title: "Status".into(),
                    choices: Vec::new(),
                    cells: vec![
                        boardcraft_mobile_edit_client::StatusCell {
                            item_id: ink,
                            revision: 2,
                            value: Some("done".into()),
                        },
                        boardcraft_mobile_edit_client::StatusCell {
                            item_id: sketch,
                            revision: 1,
                            value: None,
                        },
                    ],
                }),
                w,
                cx,
            );
            // Nothing across the board is remounted or re-read structurally.
            assert_eq!(
                table.status.snapshot().unwrap().cells[0].value.as_deref(),
                Some("done")
            );
            assert_eq!(table.rows[&ink].entity_id(), identities.0);
            assert_eq!(table.rows[&sketch].entity_id(), identities.1);
            assert_eq!(table.folds.get("g-a"), Some(&true));
            assert_eq!(table.selection, [ink]);
            assert_eq!(table.scroll.offset(), identities.2);
            assert_eq!(table.read.revision(), 7);
            assert_eq!(
                table
                    .accepted_value(Uuid::from_u128(501), ink)
                    .unwrap()
                    .value,
                boardcraft_mobile_edit_client::CellValue::Text(Some("Peer note".into()))
            );
            let sibling = table.accepted_value(Uuid::from_u128(501), sketch).unwrap();
            assert_eq!(sibling.revision, 1);
            assert_eq!(
                sibling.value,
                boardcraft_mobile_edit_client::CellValue::Text(Some("Before".into()))
            );
        });
        w.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn scoped_name_only_snapshot_uses_shared_editor_without_unsupported_controls(
    cx: &mut TestAppContext,
) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    let ink = Uuid::from_u128(59);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            let rows = table
                .read
                .groups()
                .iter()
                .flat_map(|group| group.items())
                .cloned()
                .collect();
            table.read = MainTableRead::from_flat_response(rows, true).unwrap();
            table.mount(w, cx);
        });
        w.render_frame(cx);
        for id in [
            "new-item",
            "board-filter",
            "board-views",
            "board-automate",
            "board-tools-menu",
            "heading-main",
            "fold-main",
        ] {
            assert!(w.try_find(id).is_none(), "unsupported control {id}");
        }
        assert!(w.try_find(format!("status-{ink}")).is_none());
        assert!(w.try_find(format!("check-{ink}")).is_none());
        assert!(w.try_find(format!("item-updates-{ink}")).is_none());
        w.double_click(format!("item-{ink}"), cx);
        assert_eq!(w.find(format!("edit-name-{ink}")).value(), Some("Ink"));
        w.press("escape", cx);
        assert_eq!(w.find(format!("item-{ink}")).label(), Some("Ink"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn selection_bar_overlays_scroll_without_reflow_and_returns_dialog_focus(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(handle, size(px(800.), px(450.)));
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let original_scroll = w.find("content-scroll").bounds();
        let original_item = w.find(format!("item-{}", Uuid::from_u128(59))).bounds();
        w.click(format!("check-{}", Uuid::from_u128(59)), cx);
        let bar = w.find("board-selection-bar").bounds();
        let scroll = w.find("content-scroll").bounds();
        assert_eq!(scroll, original_scroll);
        assert_eq!(
            w.find(format!("item-{}", Uuid::from_u128(59))).bounds(),
            original_item
        );
        assert!(bar.top() < scroll.bottom());
        assert!(bar.bottom() < scroll.bottom());
        assert!(bar.bottom() <= px(450.));
        assert_eq!(w.find("board-selection-count").label(), Some("1 selected"));
        for [first, next] in [
            ["duplicate-selected", "export-selected"],
            ["export-selected", "archive-selected"],
            ["archive-selected", "delete-selected"],
            ["delete-selected", "convert-selected"],
            ["convert-selected", "move-selected"],
        ] {
            assert!(w.find(first).bounds().right() <= w.find(next).bounds().left());
        }
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-320.))),
            cx,
        );
        assert!(table.read(cx).scroll.offset().y < px(0.));
        assert_eq!(w.find("board-selection-bar").bounds(), bar);
        assert!(w.find("add-input-g-b").bounds().bottom() < bar.top());
        w.click("archive-selected", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_some());
        assert_eq!(w.find("confirm").label(), Some("Confirm"));
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_none());
        assert_eq!(w.find("archive-selected").focused(), Some(true));
        w.press("tab", cx);
        assert_eq!(w.find("delete-selected").focused(), Some(true));
        w.press("tab", cx);
        assert_eq!(w.find("convert-selected").focused(), Some(true));
        w.press("tab", cx);
        assert_eq!(w.find("move-selected").focused(), Some(true));
        w.press("tab", cx);
        assert_eq!(w.find("clear-selected").focused(), Some(true));
        w.press("enter", cx);
        assert!(table.read(cx).selection.is_empty());
        assert!(w.try_find("board-selection-bar").is_none());
        assert_eq!(w.find("board-search-input").focused(), Some(true));
        assert!(table.read(cx).saves.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_recovery_dialog_fits_the_phone_width(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(handle, size(px(390.), px(820.)));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.set_presentation(crate::UiPresentation::Mobile, cx)
        });
        w.render_frame(cx);
        table.update(cx, |table, cx| table.open_archived_content(w, cx));
        w.render_frame(cx);
        let dialog = w.find("dialog-0").bounds();
        assert!(dialog.size.width <= px(390.), "recovery dialog {dialog:?}");
        assert!(
            dialog.size.width > px(300.),
            "phone recovery should use the available width: {dialog:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn mobile_selection_bar_sits_above_the_quick_find_dock(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(handle, size(px(390.), px(820.)));
    let ink = Uuid::from_u128(59);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.set_presentation(crate::UiPresentation::Mobile, cx)
        });
        w.render_frame(cx);
        // The dock's search pill is inset by its 0.5rem top padding.
        let dock_top = w.find("mobile-quick-find").bounds().top() - px(8.);
        w.click(format!("check-{ink}"), cx);
        w.render_frame(cx);
        let bar = w.find("board-selection-bar").bounds();
        assert!(
            bar.bottom() <= dock_top,
            "selection bar {bar:?} must clear the dock top {dock_top:?}"
        );
        assert!(bar.bottom() < px(820.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn phone_selection_bar_scrolls_the_count_and_reaches_the_last_actions(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(handle, size(px(360.), px(820.)));
    let ink = Uuid::from_u128(59);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.set_presentation(crate::UiPresentation::Mobile, cx)
        });
        w.render_frame(cx);
        w.click(format!("check-{ink}"), cx);
        let bar = w.find("board-selection-bar").bounds();
        assert!(w.find("board-selection-count").bounds().left() >= bar.left());
        w.scroll(
            "board-selection-bar",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-1000.), px(0.))),
            cx,
        );
        assert!(
            w.find("board-selection-count").bounds().right() <= bar.left(),
            "the count scrolls with the actions rather than pinning a narrow action viewport"
        );
        for action in [
            "delete-selected",
            "convert-selected",
            "move-selected",
            "clear-selected",
        ] {
            let bounds = w.find(action).bounds();
            assert!(
                bounds.left() >= bar.left() && bounds.right() <= bar.right(),
                "{action} fits after scrolling: {bounds:?} in {bar:?}"
            );
        }
    })
    .unwrap();
    for action in ["delete-selected", "convert-selected", "move-selected"] {
        cx.update_window(handle, |_, w, cx| w.click(action, cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert!(table.read(cx).editor.is_some(), "{action} opens its dialog");
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.read(|cx| assert!(table.read(cx).editor.is_none()));
    }
    cx.update_window(handle, |_, w, cx| {
        w.click("clear-selected", cx);
        assert!(table.read(cx).selection.is_empty());
        assert!(w.try_find("board-selection-bar").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn selection_bar_keeps_readonly_commands_disabled_and_clear_available(cx: &mut TestAppContext) {
    let (handle, table) = visit(cx, false);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("check-{}", Uuid::from_u128(59)), cx);
        for action in [
            "duplicate-selected",
            "archive-selected",
            "delete-selected",
            "convert-selected",
            "move-selected",
        ] {
            assert_eq!(w.find(action).disabled(), Some(true));
            w.click(action, cx);
            assert!(table.read(cx).editor.is_none());
        }
        assert_ne!(w.find("export-selected").disabled(), Some(true));
        w.click("clear-selected", cx);
        assert!(table.read(cx).selection.is_empty());
        assert_eq!(w.find("board-search-input").focused(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn selection_duplicate_copy_and_convert_controls_follow_item_hierarchy(cx: &mut TestAppContext) {
    let parent = Uuid::from_u128(59);
    let subitem = Uuid::from_u128(60);
    let groups = serde_json::from_value(json!([{
        "id":"g-a", "name":"Work", "colour":"#443322", "revision":1, "collapsed":false,
        "subitem_count":1,
        "items":[
            { "id":parent, "revision":1, "title":"Ink" },
            { "id":subitem, "revision":1, "title":"Sample", "parent_item_id":parent },
            { "id":Uuid::from_u128(61), "revision":1, "title":"Sketch" }
        ]
    }]))
    .unwrap();
    let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
    let (handle, table) = visit_read(cx, read);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("check-{parent}"), cx);
        w.click("duplicate-selected", cx);
        assert_eq!(w.find("batch-duplicate-note").label(), Some("The copies include column values and subitems. Updates and files stay on the original items. Duplication does not replay automations."));
        w.press("escape", cx);
        w.click("convert-selected", cx);
        assert_eq!(w.find("convert-parent-item").label(), Some("Parent item"));
        assert_eq!(w.find("confirm").disabled(), Some(true));
        w.press("escape", cx);
        table.update(cx, |table, cx| {
            table.clear_selection();
            table.toggle_subitems(parent, w, cx);
        });
        w.render_frame(cx);
        w.click(format!("check-{subitem}"), cx);
        w.click("convert-selected", cx);
        assert_eq!(w.find("convert-destination-group").value(), Some("Work"));
        assert_ne!(w.find("confirm").disabled(), Some(true));
    }).unwrap();
}

#[gpui_kit::test]
fn selection_export_keeps_the_checked_rows_and_shows_failure(cx: &mut TestAppContext) {
    let (handle, table) = visit(cx, false);
    let item = Uuid::from_u128(59);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("check-{item}"), cx);
        w.click("export-selected", cx);
        assert_eq!(w.find("export-selected").label(), Some("Exporting…"));
        assert_eq!(w.find("export-selected").disabled(), Some(true));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(table.read(cx).selection, [item]);
        assert_eq!(w.find("export-selected").label(), Some("Export"));
        assert_ne!(w.find("export-selected").disabled(), Some(true));
        assert_eq!(
            w.find("selection-export-error").label(),
            Some("The selected items could not be exported. Reload and retry.")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn cross_board_selection_rejection_retains_destination_and_column_choices(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{
        ColumnMapping, EditError, SavedItem, SelectionAction, TableCommand, TableWindow,
    };

    let source = Uuid::from_u128(201);
    let destination = Uuid::from_u128(202);
    let item = Uuid::from_u128(59);
    let status = Uuid::from_u128(500);
    let notes = Uuid::from_u128(501);
    let groups = serde_json::from_value(json!([{
        "id":"g-a", "name":"Work", "colour":"#443322", "revision":1, "collapsed":false,
        "item_count":1, "items":[]
    }]))
    .unwrap();
    let read = MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
    let mut columns = super::columns::tests::snapshot(240);
    columns.cells.clear();
    let window = TableWindow {
        offset: 0,
        board_revision: 7,
        view_revision: 1,
        search_revision: None,
        items: vec![SavedItem {
            group_id: None,
            id: item,
            parent_item_id: None,
            revision: 1,
            title: "Ink".into(),
            update_count: 0,
        }],
        columns,
        status: None,
    };
    let expected = TableCommand::Selection {
        operation: Uuid::nil(),
        board_revision: 7,
        items: vec![(item, 1)],
        action: SelectionAction::MoveToBoard {
            board: destination,
            group: "g-a".into(),
            mappings: vec![
                ColumnMapping {
                    source_column_id: status,
                    target_column_id: None,
                },
                ColumnMapping {
                    source_column_id: notes,
                    target_column_id: Some(notes),
                },
            ],
        },
    };
    let (handle, table) = visit_read(cx, read.clone());
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.set_selection_boards(vec![
                (source, "Main / Review".into()),
                (destination, "Main / Other".into()),
            ]);
            table.set_column_structure(window.columns.clone(), None, w, cx);
            table.complete_window_in_test(window.clone(), w, cx);
            table.binding = session::Session::with_windowed_command_for_tests(
                read,
                window,
                vec![],
                expected,
                Err(EditError::SelectionMapType),
            );
        });
        w.render_frame(cx);
        w.click(format!("check-{item}"), cx);
        w.click("move-selected", cx);
        w.within("move-destination-board").click("input", cx);
        w.press("down", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("move-destination-board").value(),
            Some("Main / Other")
        );
        assert_eq!(
            w.find("preserve-column-values").label(),
            Some("Preserve column values")
        );
        assert_eq!(
            w.find(format!("move-column-{status}")).value(),
            Some("Create equivalent new column")
        );
        w.within(format!("move-column-{notes}")).click("input", cx);
        assert_eq!(
            w.find(format!("move-column-{notes}")).expanded(),
            Some(true)
        );
        w.press("down", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find(format!("move-column-{notes}")).value(),
            Some("Notes")
        );
        w.click("confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("selection-dialog-error").label(),
            EditError::SelectionMapType.selection_message()
        );
        assert_eq!(
            w.find(format!("move-column-{notes}")).value(),
            Some("Notes")
        );
        assert_eq!(table.read(cx).selection, [item]);
    })
    .unwrap();
}

#[gpui_kit::test]
fn windowed_search_keeps_the_previous_projection_until_the_requested_page_is_ready(
    cx: &mut TestAppContext,
) {
    use boardcraft_mobile_edit_client::{SavedItem, TableWindow};

    let groups = |first, second| {
        serde_json::from_value(json!([
            {"id":"early","name":"Early","colour":"#443322","revision":1,
                "collapsed":false,"item_count":first,"items":[]},
            {"id":"late","name":"Late","colour":"#a25ddc","revision":1,
                "collapsed":false,"item_count":second,"items":[]}
        ]))
        .unwrap()
    };
    let structure = |first, second, stamp| {
        MainTableRead::from_structure_response(groups(first, second), 7, 1, true, true)
            .unwrap()
            .with_search_revision(stamp)
    };
    let mut columns = super::columns::tests::snapshot(240);
    columns.board_revision = 7;
    columns.cells.clear();
    let window = |items: Vec<SavedItem>, search_revision| TableWindow {
        offset: 0,
        board_revision: 7,
        view_revision: 1,
        search_revision,
        items,
        columns: columns.clone(),
        status: None,
    };
    let items = (59..107)
        .map(|item| SavedItem {
            group_id: None,
            parent_item_id: None,
            id: Uuid::from_u128(item),
            revision: 1,
            title: format!("Item {item}"),
            update_count: 0,
        })
        .collect::<Vec<_>>();
    let selected = items[0].id;
    let matched = Uuid::from_u128(909);
    let tag_result = SavedItem {
        group_id: None,
        parent_item_id: None,
        id: matched,
        revision: 3,
        title: "Shipment".into(),
        update_count: 0,
    };
    let tag_revision = Some(Uuid::from_u128(1));
    let stale_revision = Some(Uuid::from_u128(2));
    let (handle, table) = visit_read(cx, structure(503, 4, None));
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |board, cx| {
            board.set_column_structure(columns.clone(), None, w, cx);
            board.complete_window_in_test(window(items.clone(), None), w, cx);
            board.binding = session::Session::with_search_window_for_tests(
                "#Release",
                structure(0, 1, tag_revision),
                columns.clone(),
                window(vec![tag_result.clone()], tag_revision),
            );
        });
        w.render_frame(cx);
        w.click(format!("check-{selected}"), cx);
        w.click("board-search-input", cx);
        w.input(" #Release ", cx);
    })
    .unwrap();
    advance_search(cx, 249);
    cx.update(|cx| assert_eq!(table.read(cx).read.groups()[0].item_count(), 503));
    advance_search(cx, 1);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert_eq!(board.result_search, "#Release");
        assert_eq!(board.selection, [selected]);
        assert_eq!(board.read.groups()[0].item_count(), 0);
        assert_eq!(board.read.groups()[1].item_count(), 1);
        assert_eq!(board.loaded_item(0), Some(matched));
        assert!(w.try_find(format!("item-{matched}")).is_some());
        table.update(cx, |board, _| {
            board.binding = session::Session::with_search_window_for_tests(
                "absent",
                structure(0, 1, stale_revision),
                columns.clone(),
                window(vec![tag_result], tag_revision),
            );
        });
        w.press("ctrl-a", cx);
        w.input("absent", cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("retry-board-search").is_some());
        assert_eq!(w.find("board-search-input").value(), Some("absent"));
        assert!(w.try_find(format!("item-{matched}")).is_some());
        table.update(cx, |board, _| {
            board.binding = session::Session::with_search_window_for_tests(
                "absent",
                structure(0, 0, stale_revision),
                columns.clone(),
                window(Vec::new(), stale_revision),
            );
        });
        w.click("retry-board-search", cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("clear-board-search").is_some());
        assert!(w.try_find("review-board-search-filters").is_some());
        table.update(cx, |board, _| {
            board.binding = session::Session::with_search_window_for_tests(
                "",
                structure(503, 4, None),
                columns.clone(),
                window(items, None),
            );
        });
        w.click("clear-board-search", cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(board.result_search.is_empty());
        assert_eq!(board.selection, [selected]);
        assert_eq!(board.read.groups()[0].item_count(), 503);
        assert_eq!(board.loaded_item(0), Some(selected));
        assert!(w.try_find(format!("item-{selected}")).is_some());
        assert_eq!(w.find("board-search-input").focused(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn item_search_debounces_and_clear_restores_hidden_selection_and_entry_draft(
    cx: &mut TestAppContext,
) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    let ink = Uuid::from_u128(59);
    let sketch = Uuid::from_u128(61);
    let row = cx.update(|cx| table.read(cx).rows[&sketch].entity_id());
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("check-{sketch}"), cx);
        w.click("add-input-g-b", cx);
        w.input("Unsubmitted item", cx);
        w.click("board-search-input", cx);
        w.input(" iNk ", cx);
    })
    .unwrap();
    advance_search(cx, 249);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(format!("item-{sketch}")).is_some());
    })
    .unwrap();
    advance_search(cx, 1);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(format!("item-{ink}")).is_some());
        assert!(w.try_find(format!("item-{sketch}")).is_none());
        assert_eq!(table.read(cx).selection, [sketch]);
        w.click_with_modifiers(format!("check-{ink}"), gpui_kit::Modifiers::shift(), cx);
        assert_eq!(table.read(cx).selection, [sketch]);
        assert_eq!(
            table.read(cx).message,
            "An item left this view. Reload the board and select the range again."
        );
        w.click("board-search-input", cx);
        w.press("ctrl-a", cx);
        w.input("QXZ", cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(format!("item-{ink}")).is_none());
        assert_ne!(w.find("new-item").disabled(), Some(true));
        w.click("clear-board-search", cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("board-search-input").value(), Some(""));
        assert_eq!(w.find("board-search-input").focused(), Some(true));
        assert!(w.try_find(format!("item-{ink}")).is_some());
        assert_eq!(w.find(format!("check-{sketch}")).checked(), Some(true));
        assert_eq!(w.find("add-input-g-b").value(), Some("Unsubmitted item"));
        assert_eq!(table.read(cx).rows[&sketch].entity_id(), row);
        assert!(table.read(cx).saves.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn newest_search_wins_and_invalid_length_preserves_the_last_results(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, false, ["Ink", "Sketch"]);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("board-search-input", cx);
        w.input("Ink", cx);
    })
    .unwrap();
    advance_search(cx, 100);
    cx.update_window(handle, |_, w, cx| {
        w.press("ctrl-a", cx);
        w.input("Sketch", cx);
    })
    .unwrap();
    advance_search(cx, 150);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).result_search.is_empty());
    })
    .unwrap();
    advance_search(cx, 100);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(table.read(cx).result_search, "sketch");
        assert!(
            w.try_find(format!("item-{}", Uuid::from_u128(59)))
                .is_none()
        );
        w.press("ctrl-a", cx);
        // The reference's limit counts UTF-16 units, not Unicode scalar values.
        w.input(&"😀".repeat(121), cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).search_invalid);
        assert_eq!(table.read(cx).result_search, "sketch");
        assert!(
            w.try_find(format!("item-{}", Uuid::from_u128(61)))
                .is_some()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn group_checkbox_selects_unloaded_roots_and_keeps_other_selections(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{GroupSelection, SavedItem, TableWindow};

    let item = |id: u128| SavedItem {
        group_id: None,
        parent_item_id: None,
        id: Uuid::from_u128(id),
        revision: 1,
        title: format!("Item {id}"),
        update_count: 0,
    };
    let outside = item(1).id;
    let first = item(59).id;
    let descendant = item(60).id;
    let roots: Vec<_> = std::iter::once(item(59))
        .chain((105..165).map(item))
        .collect();
    let unloaded = roots.last().unwrap().id;
    let selected = std::iter::once(outside)
        .chain(roots.iter().map(|item| item.id))
        .collect::<Vec<_>>();
    let binding = |board_revision| {
        session::Session::with_group_selection_for_tests(Ok(GroupSelection {
            group_id: "work".into(),
            board_revision,
            view_revision: 1,
            search_revision: None,
            items: roots.clone(),
        }))
    };
    let groups = serde_json::from_value(json!([
        {"id":"outside","name":"Outside","colour":"#443322","revision":1,
            "collapsed":false,"item_count":1,"items":[]},
        {"id":"work","name":"Work","colour":"#a25ddc","revision":1,
            "collapsed":false,"item_count":503,"items":[]}
    ]))
    .unwrap();
    let read = MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
    let (handle, table) = visit_read(cx, read);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |board, cx| {
            let mut columns = super::columns::tests::snapshot(240);
            columns.board_revision = 7;
            columns.cells.clear();
            board.set_column_structure(columns.clone(), None, w, cx);
            board.complete_window_in_test(
                TableWindow {
                    offset: 0,
                    board_revision: 7,
                    view_revision: 1,
                    search_revision: None,
                    items: std::iter::once(item(1))
                        .chain((59..106).map(item))
                        .collect(),
                    columns,
                    status: None,
                },
                w,
                cx,
            );
            board.binding = binding(8);
        });
        w.render_frame(cx);
        w.click(format!("check-{outside}"), cx);
        w.click("check-group-work", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        let board = table.read(cx);
        assert_eq!(board.selection, [outside]);
        assert!(board.message.contains("Items changed"));
        table.update(cx, |board, _| board.binding = binding(7));
        w.render_frame(cx);
        w.click("check-group-work", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        let board = table.read(cx);
        assert_eq!(board.selection, selected);
        assert!(board.selection_records.contains_key(&unloaded));
        assert!(board.loaded_item(48).is_none());
        assert!(board.read.is_structure());
        assert_eq!(board.read.groups()[1].items().len(), 47);
        w.render_frame(cx);
        assert_eq!(w.find("check-group-work").checked(), Some(true));
        assert_eq!(w.find(format!("check-{first}")).checked(), Some(true));
        assert_eq!(w.find(format!("check-{descendant}")).checked(), Some(false));
        w.click("move-selected", cx);
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_some());
        assert_ne!(w.find("confirm").disabled(), Some(true));
        w.click("cancel", cx);
        w.render_frame(cx);
        w.click("check-group-work", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        let board = table.read(cx);
        assert_eq!(board.selection, [outside]);
        assert!(board.selection_records.is_empty());
        w.render_frame(cx);
        assert_eq!(w.find("check-group-work").checked(), Some(false));
        assert_eq!(w.find(format!("check-{outside}")).checked(), Some(true));
        w.click("clear-selected", cx);
        assert!(table.read(cx).selection.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn shift_selects_unloaded_rows_in_display_order_and_can_clear_the_range(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{
        RangeSelection, RangeSelectionGroup, SavedItem, TableWindow,
    };
    use gpui_kit::{App, Modifiers, ScrollDelta, Window, point};

    let item = |id: u128| SavedItem {
        group_id: None,
        parent_item_id: None,
        id: Uuid::from_u128(id),
        revision: 1,
        title: format!("Item {id}"),
        update_count: 0,
    };
    let outside = item(1).id;
    let target = item(2).id;
    let anchor = item(97).id;
    let unloaded = item(49).id;
    let focus_target = |w: &mut Window, cx: &mut App| {
        let checkbox = ElementId::from(format!("check-{target}"));
        for _ in 0..128 {
            if w.find(checkbox.clone()).focused() == Some(true) {
                return;
            }
            w.press("tab", cx);
        }
        panic!("Tab did not reach the target row checkbox");
    };
    let range = (2..=97).map(item).collect::<Vec<_>>();
    let selected = std::iter::once(outside)
        .chain(range.iter().map(|item| item.id))
        .collect::<Vec<_>>();
    let binding = |board_revision| {
        session::Session::with_range_selection_for_tests(Ok(RangeSelection {
            anchor_id: anchor,
            target_id: target,
            board_revision,
            view_revision: 1,
            search_revision: None,
            items: range.clone(),
            groups: vec![RangeSelectionGroup {
                group_id: "work".into(),
                item_ids: range.iter().map(|item| item.id).collect(),
            }],
        }))
    };
    let groups = serde_json::from_value(json!([
        {"id":"outside","name":"Outside","colour":"#443322","revision":1,
            "collapsed":false,"item_count":1,"items":[]},
        {"id":"work","name":"Work","colour":"#a25ddc","revision":1,
            "collapsed":false,"item_count":503,"items":[]}
    ]))
    .unwrap();
    let read = MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
    let (handle, table) = visit_read(cx, read);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |board, cx| {
            let mut columns = super::columns::tests::snapshot(240);
            columns.board_revision = 7;
            columns.cells.clear();
            board.set_column_structure(columns.clone(), None, w, cx);
            for offset in [0usize, 96] {
                let first = offset as u128 + 1;
                board.complete_window_in_test(
                    TableWindow {
                        offset,
                        board_revision: 7,
                        view_revision: 1,
                        search_revision: None,
                        items: (first..first + 48).map(item).collect(),
                        columns: columns.clone(),
                        status: None,
                    },
                    w,
                    cx,
                );
            }
            board.binding = binding(8);
        });
        w.render_frame(cx);
        w.click(format!("check-{outside}"), cx);
        let height = w.find(format!("row-{target}")).bounds().size.height;
        w.scroll(
            "content-scroll",
            ScrollDelta::Pixels(point(px(0.), -height * 95.)),
            cx,
        );
        w.click(format!("check-{anchor}"), cx);
        w.scroll(
            "content-scroll",
            ScrollDelta::Pixels(point(px(0.), height * 95.)),
            cx,
        );
        w.click_with_modifiers(format!("check-{target}"), Modifiers::shift(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        let board = table.read(cx);
        assert_eq!(board.selection, [outside, anchor]);
        assert_eq!(board.anchor, Some(anchor));
        assert!(board.message.contains("Items changed"));
        assert!(board.selection_groups.is_empty());
        table.update(cx, |board, _| board.binding = binding(7));
        w.render_frame(cx);
        focus_target(w, cx);
        w.press("shift-space", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        let board = table.read(cx);
        assert_eq!(board.selection, selected);
        assert_eq!(board.anchor, Some(anchor));
        assert!(board.selection_records.contains_key(&unloaded));
        assert!(board.loaded_item(48).is_none());
        assert!(board.read.is_structure());
        w.render_frame(cx);
        assert_eq!(w.find(format!("check-{target}")).checked(), Some(true));
        assert_eq!(w.find("check-group-work").checked(), Some(true));
        w.click("move-selected", cx);
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_some());
        assert_ne!(w.find("confirm").disabled(), Some(true));
        w.click("cancel", cx);
        w.render_frame(cx);
        focus_target(w, cx);
        w.press("shift-space", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        let board = table.read(cx);
        assert_eq!(board.selection, [outside]);
        assert_eq!(board.anchor, Some(anchor));
        assert!(board.selection_records.is_empty());
        w.render_frame(cx);
        assert_eq!(w.find(format!("check-{outside}")).checked(), Some(true));
        assert_eq!(w.find(format!("check-{target}")).checked(), Some(false));
        let header = w.find("check-group-work");
        assert_eq!(header.checked(), Some(false));
        assert_eq!(header.indeterminate(), Some(false));
        focus_target(w, cx);
        w.press("space", cx);
        assert_eq!(table.read(cx).selection, [outside, target]);
        assert_eq!(w.find("check-group-work").indeterminate(), Some(true));
        w.press("space", cx);
        assert_eq!(table.read(cx).selection, [outside]);

        table.update(cx, |board, cx| {
            board.set_presentation(crate::UiPresentation::Mobile, cx);
        });
        w.render_frame(cx);
        let nearby = item(3).id;
        w.click(format!("check-{nearby}"), cx);
        focus_target(w, cx);
        w.press("shift-space", cx);
        assert_eq!(table.read(cx).selection, [outside, nearby, target]);
        w.press("shift-space", cx);
        assert_eq!(table.read(cx).selection, [outside, nearby]);
        w.press("space", cx);
        assert_eq!(table.read(cx).selection, [outside, nearby, target]);
        w.press("space", cx);
        assert_eq!(table.read(cx).selection, [outside, nearby]);
    })
    .unwrap();
}

#[gpui_kit::test]
fn filtered_group_selection_keeps_hidden_rows_and_reference_header_count(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    let ink = Uuid::from_u128(59);
    let sketch = Uuid::from_u128(61);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            let groups = serde_json::from_value(json!([{
                "id":"g-a", "name":"Work", "colour":"#443322",
                "revision":1, "collapsed":false,
                "items":[
                    {"id":ink,"revision":1,"title":"Ink"},
                    {"id":sketch,"revision":1,"title":"Sketch"}
                ]
            }]))
            .unwrap();
            table.read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
            table.mount(w, cx);
            // Membership has already been resolved for this visit. This test
            // exercises the local checkbox gesture, not browser transport.
            table.selection_resolved = true;
        });
        w.render_frame(cx);
        w.click(format!("check-{sketch}"), cx);
        w.click("board-search-input", cx);
        w.input("Ink", cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(format!("item-{sketch}")).is_none());
        assert_eq!(w.find(format!("check-{ink}")).checked(), Some(false));
        // This apparently surprising state matches the reference app: the hidden Sketch
        // contributes one selected parent against one matching item (Ink).
        assert_eq!(w.find("check-group-g-a").checked(), Some(true));
        w.click("check-group-g-a", cx);
        assert_eq!(table.read(cx).selection, [sketch]);
        w.click(format!("check-{ink}"), cx);
        assert_eq!(table.read(cx).selection, [sketch, ink]);
        assert_eq!(w.find("check-group-g-a").checked(), Some(false));
        w.click("board-search-input", cx);
        w.press("ctrl-a", cx);
        w.press("backspace", cx);
    })
    .unwrap();
    advance_search(cx, 250);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("check-group-g-a").checked(), Some(true));
        assert_eq!(w.find(format!("check-{sketch}")).checked(), Some(true));
        w.click("check-group-g-a", cx);
        assert!(table.read(cx).selection.is_empty());
        assert!(table.read(cx).saves.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn board_tools_keep_reload_reachable_when_a_conflict_requires_reconciliation(
    cx: &mut TestAppContext,
) {
    let (handle, table) = visit(cx, true);
    cx.update_window(handle, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.reconcile = true;
            cx.notify();
        });
        w.render_frame(cx);
        assert_eq!(w.find("new-item").disabled(), Some(true));
        w.click("board-tools-menu", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_ne!(w.find_by_label("Reload board").disabled(), Some(true));
        let add = w.find_by_label("Add group").bounds().center();
        w.pointer_down(add, MouseButton::Left, cx);
        w.pointer_up(add, MouseButton::Left, cx);
        assert!(table.read(cx).editor.is_none());
        let recovery = w
            .find_by_label("Archived & deleted content")
            .bounds()
            .center();
        w.pointer_down(recovery, MouseButton::Left, cx);
        w.pointer_up(recovery, MouseButton::Left, cx);
        assert!(table.read(cx).recovery.is_none());
        w.press("escape", cx);
        assert!(table.read(cx).reconcile);
        assert!(!table.read(cx).pending);
    })
    .unwrap();
}

#[gpui_kit::test]
fn new_item_focuses_existing_entry_and_new_group_menu_opens_real_editor(cx: &mut TestAppContext) {
    let (handle, table) = visit(cx, true);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("new-item", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("add-input-g-a").focused(), Some(true));
        w.click("new-item-options", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find_by_label("New group of items").visible());
        w.press("down", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_some());
        assert!(w.try_find("group-name").is_some());
        let blue = "group-use-colour-#579bfc";
        let purple = "group-use-colour-#a25ddc";
        let gray = w.find("group-use-colour-#c4c4c4").bounds().center();
        let first = w.find(blue).bounds().center();
        assert!(first.x < gray.x);
        assert_eq!(first.y, gray.y);
        assert_eq!(w.find(blue).checked(), Some(true));
        w.click(purple, cx);
        w.render_frame(cx);
        assert_eq!(w.find(purple).checked(), Some(true));
        assert_eq!(w.find(blue).checked(), Some(false));
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_none());
        w.click("board-tools-menu", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find_by_label("Reload board").visible());
        assert!(w.find_by_label("Archived & deleted content").visible());
        w.press("escape", cx);
        assert!(!table.read(cx).pending);
    })
    .unwrap();
}

#[gpui_kit::test]
fn viewer_fold_keeps_the_hidden_anchor_and_the_other_duplicate_visible(cx: &mut TestAppContext) {
    let (handle, t) = visit(cx, false);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let first = format!("check-{}", Uuid::from_u128(59));
        let second = format!("check-{}", Uuid::from_u128(61));
        w.click(second.clone(), cx);
        assert_eq!(t.read(cx).anchor, Some(Uuid::from_u128(61)));
        w.click("fold-g-b", cx);
        assert_eq!(w.find("fold-g-b").expanded(), Some(false));
        assert!(w.try_find(second.clone()).is_none());
        assert_eq!(w.find(first).checked(), Some(false));
        assert_eq!(t.read(cx).selection, [Uuid::from_u128(61)]);
        w.click("clear-selected", cx);
        assert!(t.read(cx).selection.is_empty());
        assert_eq!(t.read(cx).anchor, Some(Uuid::from_u128(61)));
        w.click("fold-g-b", cx);
        assert_eq!(w.find(second).checked(), Some(false));
        assert!(!t.read(cx).pending);
    })
    .unwrap();
}

#[gpui_kit::test]
fn f2_edits_only_the_focused_duplicate_and_escape_returns_to_it(cx: &mut TestAppContext) {
    let (handle, t) = visit(cx, true);
    let first = Uuid::from_u128(59);
    let second = Uuid::from_u128(61);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("item-{second}"), cx);
        w.press("f2", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find(format!("edit-name-{second}")).value(), Some("Ink"));
        assert!(w.try_find(format!("edit-name-{first}")).is_none());
        w.input(" draft", cx);
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find(format!("item-{second}")).focused(), Some(true));
        assert!(w.try_find(format!("edit-name-{second}")).is_none());
        let t = t.read(cx);
        assert!(t.saves.is_empty());
        assert_eq!(t.rows[&first].read(cx).accepted_title(), "Ink");
        assert_eq!(t.rows[&second].read(cx).accepted_title(), "Ink");
    })
    .unwrap();
}

#[gpui_kit::test]
fn editing_the_second_heading_and_cancelling_keeps_both_groups(cx: &mut TestAppContext) {
    let (handle, t) = visit(cx, true);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("heading-g-b", cx);
        assert!(t.read(cx).editor.is_none());
        w.double_click("heading-g-b", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("group-name").focused(), Some(true));
        assert_eq!(w.find("group-name").value(), Some("Work"));
        w.input(" revised", cx);
        assert_eq!(w.find("group-name").value(), Some("Work revised"));
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("group-name").is_none());
        let t = t.read(cx);
        assert!(t.editor.is_none() && !t.pending);
        let groups: Vec<_> = t
            .read
            .groups()
            .iter()
            .map(|g| (g.id(), g.name(), g.revision()))
            .collect();
        assert_eq!(groups, [("g-a", "Work", 1), ("g-b", "Work", 1)]);
    })
    .unwrap();
}

#[gpui_kit::test]
fn active_name_drafts_guard_views_and_reload_without_blocking_live_reads(cx: &mut TestAppContext) {
    let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
    let ink = Uuid::from_u128(59);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.double_click(format!("item-{ink}"), cx);
        window.input("Draft", cx);
        assert!(table.read(cx).is_busy(cx));
        assert_eq!(window.find("board-filter").disabled(), Some(true));
        assert!(window.try_find("board-views").is_none());
        table.update(cx, |table, cx| {
            table.open_views(window, cx);
            table.open_filters(window, cx);
        });
        assert!(!table.read(cx).table_settings_open(cx));
        assert!(!table.read(cx).views_open);
        assert!(
            window
                .find(format!("edit-name-{ink}"))
                .value()
                .unwrap()
                .ends_with("Draft")
        );
        window.press("escape", cx);
        assert!(!table.read(cx).is_busy(cx));
        window.click("add-input-g-a", cx);
        window.input("New draft", cx);
        assert!(table.read(cx).is_busy(cx));
        assert!(
            !table.read(cx).view_actions_blocked(cx),
            "local filters retain New-item draft state"
        );
        window.press("escape", cx);
        assert!(!table.read(cx).is_busy(cx));
        table.update(cx, |table, cx| {
            table.external_change(
                boardcraft_mobile_edit_client::ChangeEvent {
                    cell: None,
                    seq: 1,
                    board_id: Uuid::from_u128(201),
                    item_id: ink,
                    kind: boardcraft_mobile_edit_client::ChangeKind::ItemRenamed,
                },
                window,
                cx,
            );
            assert!(!table.saves.is_empty());
            assert!(
                !table.is_busy(cx),
                "accepted-row reads do not own a name write"
            );
        });
        window.double_click(format!("item-{ink}"), cx);
        window.press("ctrl-a", cx);
        window.input("Pending", cx);
        window.press("enter", cx);
        table.update(cx, |table, cx| {
            table.reload(window, cx);
            assert!(
                !table.pending,
                "reload cannot replace a visit while a name request is unresolved"
            );
            assert!(table.is_busy(cx));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn accepted_saved_view_names_the_mobile_view_row(cx: &mut TestAppContext) {
    let (window, table) = visit(cx, true);
    cx.read(|cx| assert_eq!(table.read(cx).view_label(), "Main table"));
    cx.update_window(window, |_, window, cx| {
        table.update(cx, |table, cx| {
            table.mount_saved_view(
                &SavedView {
                    board_id: Uuid::nil(),
                    position: 0,
                    is_main: false,
                    issues: Vec::new(),
                    id: Uuid::from_u128(700),
                    name: "Blank sketches".into(),
                    filter: "Sketch".into(),
                    shared: false,
                    owner: Uuid::nil(),
                    filters: ViewFilters::default(),
                    kind: boardcraft_mobile_edit_client::ViewKind::Table,
                    settings: None,
                    revision: 1,
                },
                None,
                None,
                window,
                cx,
            );
        });
        assert_eq!(table.read(cx).view_label(), "Blank sketches");
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn parent_rows_expand_their_subitems_with_indent_and_an_add_row(cx: &mut TestAppContext) {
    let parent = Uuid::from_u128(901);
    let first = Uuid::from_u128(902);
    let second = Uuid::from_u128(903);
    let groups = serde_json::from_value(json!([{
        "id": "work",
        "name": "Work",
        "colour": "#443322",
        "revision": 1,
        "collapsed": false,
        "subitem_count": 2,
        "items": [
            {"id": parent, "title": "Parent", "revision": 1},
            {"id": first, "title": "First subitem", "revision": 1, "parent_item_id": parent},
            {"id": second, "title": "Second subitem", "revision": 1, "parent_item_id": parent}
        ]
    }]))
    .unwrap();
    let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
    assert_eq!(read.groups()[0].root_count(), 1);
    assert_eq!(read.groups()[0].subitem_count(), 2);
    let (window, table) = visit_read(cx, read);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(format!("row-{first}")).is_none());
        assert!(window.try_find(format!("row-{second}")).is_none());
        let parent_left = window.find(format!("name-cell-{parent}")).bounds().left();
        let header_left = window.find("name-header-work").bounds().left();

        table.update(cx, |table, cx| {
            table.toggle_subitems(parent, window, cx);
        });
        window.render_frame(cx);

        assert!(window.try_find(format!("row-{first}")).is_some());
        assert!(window.try_find(format!("row-{second}")).is_some());
        assert!(
            window
                .try_find(format!("subitem-columns-{parent}"))
                .is_some()
        );
        assert!(window.try_find(format!("add-subitem-{parent}")).is_some());
        assert!(
            window.find(format!("name-cell-{first}")).bounds().left() > parent_left,
            "subitem names are indented inside the frozen name lane"
        );
        assert_eq!(window.find("name-header-work").bounds().left(), header_left);
        assert_eq!(
            window
                .find(format!("subitem-count-{parent}"))
                .bounds()
                .size
                .height,
            px(16.),
            "the parent shows the subitem count beside its chevron"
        );

        // The open block keeps the reference tree geometry: a frozen 38px
        // leading cell, a 6px inner rail and a 32px group-coloured elbow.
        let row_left = window.find(format!("row-{first}")).bounds().left();
        let rail = window.find(format!("subitem-rail-{parent}")).bounds();
        assert_eq!(rail.left(), row_left + px(26.));
        assert_eq!(rail.size.width, px(6.));
        let header = window.find(format!("subitem-columns-{parent}")).bounds();
        let top_border = window.find(format!("subitem-top-border-{parent}")).bounds();
        assert_eq!(top_border.top(), header.top());
        assert_eq!(top_border.left(), rail.right());
        assert_eq!(top_border.size.height, px(1.));
        assert!(top_border.right() >= header.right() - px(1.));
        assert!(top_border.right() <= header.right());
        assert_eq!(
            window.find(format!("name-cell-{first}")).bounds().left(),
            parent_left + px(32.),
            "the subitem name follows the parent name with the same 32px inset"
        );
        let connector = window.find(format!("tree-connector-{first}")).bounds();
        assert_eq!(connector.left(), row_left - px(4.));
        assert_eq!(connector.size, size(px(30.), px(18.)));
        let add_connector = window.find(format!("tree-connector-add-{parent}")).bounds();
        assert_eq!(add_connector.left(), connector.left());
        assert_eq!(add_connector.size, connector.size);
        let add_check = window.find(format!("add-subitem-check-{parent}"));
        assert_eq!(add_check.checked(), Some(false));
        assert_eq!(add_check.disabled(), Some(true));
        assert_eq!(
            add_check.bounds().center().x,
            window.find(format!("check-{first}")).bounds().center().x,
            "the new-subitem square aligns with the populated rows' checkboxes"
        );

        window.right_click(format!("name-cell-{first}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find_by_label("Add subitem").visible());
        assert!(window.find_by_label("Convert to item").visible());
        click_menu_label(window, "Add subitem", cx);
        window.render_frame(cx);
        assert_ne!(
            window.find(format!("add-subitem-input-{parent}")).focused(),
            Some(true)
        );
        window.press("escape", cx);

        table.update(cx, |table, cx| {
            table.toggle_subitems(parent, window, cx);
        });
        window.render_frame(cx);
        assert!(window.try_find(format!("row-{first}")).is_none());
        assert!(
            window
                .try_find(format!("subitem-columns-{parent}"))
                .is_none()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn expanded_empty_subitems_keep_the_connector_and_new_row_checkbox(cx: &mut TestAppContext) {
    let parent = Uuid::from_u128(901);
    for presentation in [
        crate::UiPresentation::Desktop,
        crate::UiPresentation::Mobile,
    ] {
        let groups = serde_json::from_value(json!([{
            "id": "work",
            "name": "Work",
            "colour": "#443322",
            "revision": 1,
            "collapsed": false,
            "subitem_count": 0,
            "items": [{"id": parent, "title": "Empty parent", "revision": 1}]
        }]))
        .unwrap();
        let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
        let (handle, table) = visit_read(cx, read);
        cx.update_window(handle, |_, window, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(presentation, cx);
                table.toggle_subitems(parent, window, cx);
            });
            window.render_frame(cx);
            let rail = window.find(format!("subitem-rail-{parent}")).bounds();
            let header = window.find(format!("subitem-columns-{parent}")).bounds();
            let top_border = window.find(format!("subitem-top-border-{parent}")).bounds();
            assert_eq!(top_border.top(), header.top());
            assert_eq!(top_border.left(), rail.right());
            assert_eq!(top_border.size.height, px(1.));
            assert!(top_border.right() >= header.right() - px(1.));
            assert!(top_border.right() <= header.right());
            let connector = window.find(format!("tree-connector-add-{parent}")).bounds();
            let add_row = window.find(format!("add-subitem-{parent}")).bounds();
            assert_eq!(connector.right(), rail.left());
            assert_eq!(connector.top(), add_row.top());
            assert_eq!(connector.size, size(px(30.), px(18.)));
            let check = window.find(format!("add-subitem-check-{parent}"));
            assert!(check.visible());
            assert_eq!(check.checked(), Some(false));
            assert_eq!(check.disabled(), Some(true));
            assert!(check.bounds().left() >= rail.right());
            assert!(
                check.bounds().right()
                    <= window
                        .find(format!("add-subitem-input-{parent}"))
                        .bounds()
                        .left()
            );
            window.click(format!("add-subitem-check-{parent}"), cx);
            assert!(table.read(cx).selection.is_empty());
            assert!(!table.read(cx).pending);
            table.update(cx, |table, cx| table.toggle_subitems(parent, window, cx));
            window.render_frame(cx);
            assert!(
                window
                    .try_find(format!("tree-connector-add-{parent}"))
                    .is_none()
            );
            assert!(
                window
                    .try_find(format!("add-subitem-check-{parent}"))
                    .is_none()
            );
            assert!(
                window
                    .try_find(format!("subitem-top-border-{parent}"))
                    .is_none()
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn subitems_expanded_blocks_restore_item_and_add_row_top_edges(cx: &mut TestAppContext) {
    let parent = Uuid::from_u128(901);
    let child = Uuid::from_u128(902);
    let next = Uuid::from_u128(903);
    let last = Uuid::from_u128(904);
    for presentation in [
        crate::UiPresentation::Desktop,
        crate::UiPresentation::Mobile,
    ] {
        for populated in [false, true] {
            let mut items = vec![json!({"id": parent, "title": "Parent", "revision": 1})];
            if populated {
                items.push(
                    json!({"id": child, "title": "Child", "revision": 1, "parent_item_id": parent}),
                );
            }
            items.extend([
                json!({"id": next, "title": "Next root", "revision": 1}),
                json!({"id": last, "title": "Final root", "revision": 1}),
            ]);
            let groups = serde_json::from_value(json!([{
                "id": "work", "name": "Work", "colour": "#443322",
                "revision": 1, "collapsed": false,
                "subitem_count": usize::from(populated), "items": items
            }]))
            .unwrap();
            let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
            let (handle, table) = visit_read(cx, read);
            cx.update_window(handle, |_, window, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    table.toggle_subitems(parent, window, cx);
                    table.toggle_subitems(last, window, cx);
                });
                window.render_frame(cx);
                let row = window.find(format!("row-{next}")).bounds();
                let top = window.find(format!("root-item-top-border-{next}")).bounds();
                assert_eq!(top.top(), row.top());
                assert_eq!(top.left(), row.left());
                assert_eq!(top.size.height, px(1.));
                assert!(top.size.width > px(0.));
                assert!(
                    window
                        .try_find(format!("root-item-top-border-{parent}"))
                        .is_none()
                );
                assert!(
                    window
                        .try_find(format!("root-item-top-border-{last}"))
                        .is_none()
                );
                let add = window.find("add-row-work").bounds();
                let add_top = window.find("add-item-top-border-work").bounds();
                assert_eq!(add_top.top(), add.top());
                assert_eq!(add_top.left(), top.left());
                assert_eq!(add_top.size.height, px(1.));
                assert_eq!(add_top.right(), top.right());
                table.update(cx, |table, cx| {
                    table.toggle_subitems(parent, window, cx);
                    table.toggle_subitems(last, window, cx);
                });
                window.render_frame(cx);
                assert!(
                    window
                        .try_find(format!("root-item-top-border-{next}"))
                        .is_none()
                );
                assert!(window.try_find("add-item-top-border-work").is_none());
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn bulk_archive_dialog_matches_the_reference_copy(cx: &mut TestAppContext) {
    let (handle, _) = visit_titles(cx, true, ["Ink", "Sketch"]);
    let first = Uuid::from_u128(59);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("check-{first}"), cx);
        w.click("archive-selected", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("batch-summary").label(),
            Some("1 selected item. Any subitems move with their parent.")
        );
        assert_eq!(
            w.find("batch-restore-note").label(),
            Some("These items and their subitems will be hidden. Restore them from Archived & deleted content on this board.")
        );
        assert_eq!(w.find("confirm").label(), Some("Confirm"));
        w.press("escape", cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn bulk_archive_shows_an_undo_notice_and_dismisses(cx: &mut TestAppContext) {
    use boardcraft_mobile_edit_client::{SavedItem, SelectionAction, TableCommand, TableWindow};

    let first = Uuid::from_u128(59);
    let second = Uuid::from_u128(61);
    let post = |revision| {
        let groups = serde_json::from_value(json!([
            {"id":"g-a","name":"Work","colour":"#443322","revision":1,
                "collapsed":false,"items":[]},
            {"id":"g-b","name":"Work","colour":"#443322","revision":1,
                "collapsed":false,"items":[{"id":second,"revision":1,"title":"Sketch"}]}
        ]))
        .unwrap();
        MainTableRead::from_response(groups, revision, 1, true, true).unwrap()
    };
    let mut columns = super::columns::tests::snapshot(240);
    columns.board_revision = 8;
    columns.cells.clear();
    let window = TableWindow {
        offset: 0,
        board_revision: 8,
        view_revision: 1,
        search_revision: None,
        items: vec![SavedItem {
            group_id: None,
            parent_item_id: None,
            id: second,
            revision: 1,
            title: "Sketch".into(),
            update_count: 0,
        }],
        columns,
        status: None,
    };
    let binding = session::Session::with_windowed_command_for_tests(
        post(8),
        window,
        vec![],
        TableCommand::Selection {
            operation: Uuid::nil(),
            board_revision: 7,
            items: vec![(first, 1)],
            action: SelectionAction::Archive,
        },
        Ok(()),
    );
    let (handle, table) = visit_session_titles(cx, true, ["Ink", "Sketch"], binding);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(format!("check-{first}"), cx);
        w.click("archive-selected", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(w.find("confirm").label(), Some("Confirm"));
        w.click("confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let board = table.read(cx);
        assert!(!board.pending);
        assert!(board.selection.is_empty());
        assert_eq!(
            w.find("undo-selection-message").label(),
            Some("1 item was archived")
        );
        assert_eq!(w.find("undo-selection").label(), Some("Undo"));
        w.click("dismiss-undo-selection", cx);
        assert!(w.try_find("undo-selection-notice").is_none());
    })
    .unwrap();
}

#[test]
fn selection_undo_commands_restore_each_root_in_order() {
    use boardcraft_mobile_edit_client::{RootAction, TableCommand};

    let first = Uuid::from_u128(59);
    let second = Uuid::from_u128(61);
    let commands = super::selection_undo_commands(&super::SelectionUndo {
        deleted: false,
        items: vec![(first, 2), (second, 3)],
        board_revision: 9,
    });
    assert_eq!(commands.len(), 2);
    match &commands[0] {
        TableCommand::Root {
            id,
            board_revision,
            revision,
            action: RootAction::Restore,
            ..
        } => {
            assert_eq!((*id, *board_revision, *revision), (first, 9, 2));
        }
        _ => panic!("first undo restores the first root"),
    }
    match &commands[1] {
        TableCommand::Root {
            id,
            board_revision,
            revision,
            action: RootAction::Restore,
            ..
        } => {
            assert_eq!((*id, *board_revision, *revision), (second, 10, 3));
        }
        _ => panic!("second undo restores the second root"),
    }
    let deleted = super::selection_undo_commands(&super::SelectionUndo {
        deleted: true,
        items: vec![(first, 2)],
        board_revision: 4,
    });
    match &deleted[0] {
        TableCommand::Root {
            action: RootAction::RestoreDeleted,
            ..
        } => {}
        _ => panic!("deleted items are restored from Trash"),
    }
}

#[gpui_kit::test]
fn item_menu_matches_reference_order_and_owner_only_archive(cx: &mut TestAppContext) {
    let item = Uuid::from_u128(59);
    let (window, table) = visit(cx, false);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.right_click(format!("name-cell-{item}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let mut previous = None;
        for label in [
            "Open updates",
            "Copy link to item",
            "Open item in new tab",
            "Add subitem",
            "Duplicate",
            "Move to",
            "Convert to subitem",
            "Export",
            "Archive",
            "Delete",
        ] {
            let top = w.find_by_label(label).bounds().top();
            if let Some(previous) = previous {
                assert!(previous < top, "{label} keeps the reference order");
            }
            previous = Some(top);
        }
        click_menu_label(w, "Archive", cx);
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_none());
        click_menu_label(w, "Delete", cx);
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_none());
        w.press("escape", cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn open_updates_routes_to_the_shared_item_screen_for_each_presentation(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    for presentation in [
        crate::UiPresentation::Desktop,
        crate::UiPresentation::Mobile,
    ] {
        let (window, table) = visit(cx, false);
        let events = Rc::new(RefCell::new(Vec::new()));
        let observations = events.clone();
        let _updates = cx.update(|cx| {
            cx.subscribe(&table, move |_, event: &super::OpenUpdates, _| {
                observations
                    .borrow_mut()
                    .push(("updates", event.item, event.title.clone()));
            })
        });
        let observations = events.clone();
        let _activity = cx.update(|cx| {
            cx.subscribe(&table, move |_, _: &super::OpenActivity, _| {
                observations
                    .borrow_mut()
                    .push(("activity", Uuid::nil(), String::new()));
            })
        });
        cx.update_window(window, |_, window, cx| {
            table.update(cx, |table, cx| table.set_presentation(presentation, cx));
            window.render_frame(cx);
            let item = Uuid::from_u128(59);
            assert!(window.try_find(format!("item-menu-{item}")).is_none());
            window.click(format!("item-updates-{item}"), cx);
            table.update(cx, |table, cx| {
                table.pending = true;
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("item-updates-{item}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            &*events.borrow(),
            &[("updates", Uuid::from_u128(59), "Ink".to_owned())]
        );
    }
}

#[gpui_kit::test]
fn row_updates_bubble_badge_and_description_follow_the_saved_item_count(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    let item = Uuid::from_u128(59);
    let quiet = Uuid::from_u128(61);
    for presentation in [
        crate::UiPresentation::Desktop,
        crate::UiPresentation::Mobile,
    ] {
        let group = json!({
            "id": "g-a",
            "name": "Work",
            "colour": "#443322",
            "revision": 1,
            "collapsed": false,
            "items": [
                {"id": item, "revision": 1, "title": "Ink", "updateCount": 3},
                {"id": quiet, "revision": 1, "title": "Sketch", "updateCount": 0},
            ]
        });
        let groups = serde_json::from_value(json!([group])).unwrap();
        let read = MainTableRead::from_response(groups, 7, 1, false, false).unwrap();
        let (window, table) = visit_read(cx, read);
        let events = Rc::new(RefCell::new(Vec::new()));
        let observed = events.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&table, move |_, event: &super::OpenUpdates, _| {
                observed.borrow_mut().push(event.item);
            })
        });
        cx.update_window(window, |_, window, cx| {
            table.update(cx, |table, cx| table.set_presentation(presentation, cx));
            window.render_frame(cx);

            let bubble = window.find(format!("updates-bubble-{item}")).bounds();
            let open = window.find(format!("item-updates-{item}"));
            assert_eq!(open.label(), Some("Open updates for Ink"));
            assert_eq!(open.description(), Some("3 updates"));
            let badge = window.find(format!("updates-count-{item}")).bounds();
            assert_eq!(badge.size.height, px(13.));
            assert!(badge.size.width >= px(13.));
            assert_eq!(badge.left(), bubble.left() + px(13.));
            assert_eq!(badge.top(), bubble.top() + px(11.));
            assert!(
                gpui_kit::base::test_support::texts(window)
                    .iter()
                    .any(|text| text.text() == "3" && text.bounds().intersects(&badge)),
                "the badge paints the numeric count"
            );

            let quiet_open = window.find(format!("item-updates-{quiet}"));
            assert_eq!(quiet_open.label(), Some("Open updates for Sketch"));
            assert_eq!(quiet_open.description(), Some("0 updates"));
            assert!(window.try_find(format!("updates-count-{quiet}")).is_none());
            assert!(window.try_find(format!("updates-bubble-{quiet}")).is_some());
            window.click(format!("item-updates-{item}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(&*events.borrow(), &[item]);
    }
}

#[gpui_kit::test]
fn owner_item_delete_opens_the_batch_dialog_with_only_that_item_selected(cx: &mut TestAppContext) {
    let item = Uuid::from_u128(59);
    let (window, table) = visit(cx, true);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.right_click(format!("name-cell-{item}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        click_menu_label(w, "Delete", cx);
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_some());
        assert_eq!(w.find("confirm").label(), Some("Confirm"));
        assert_eq!(
            w.find("batch-summary").label(),
            Some("1 selected item. Any subitems move with their parent.")
        );
        w.press("escape", cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn group_menu_adds_delete_after_archive_and_keeps_it_owner_only(cx: &mut TestAppContext) {
    let (window, table) = visit(cx, false);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("group-menu-g-a", cx);
        assert!(
            w.find_by_label("Archive group").bounds().top()
                < w.find_by_label("Delete group").bounds().top()
        );
        click_menu_label(w, "Archive group", cx);
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_none());
        click_menu_label(w, "Delete group", cx);
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn group_delete_opens_the_reference_removal_dialog(cx: &mut TestAppContext) {
    let (window, table) = visit(cx, true);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("group-menu-g-a", cx);
        click_menu_label(w, "Delete group", cx);
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_some());
        assert_eq!(
            w.find("delete-group-description").label(),
            Some("Work will be hidden. Its items stay with the group unless you choose a destination below. Restore it from Archived & deleted content.")
        );
        assert_eq!(w.find("confirm").label(), Some("Delete group"));
        assert_ne!(w.find("confirm").disabled(), Some(true));
        assert_eq!(
            w.find("delete-group-destination").value(),
            Some("Keep with deleted group for recovery")
        );
        w.within("delete-group-destination").click("input", cx);
        w.render_frame(cx);
        w.press("escape", cx);
        w.press("escape", cx);
    })
    .unwrap();
}

/// Danger menu items render a custom element, so click the observed label in
/// its popup scope instead of the item container.
fn click_menu_label(w: &mut gpui_kit::Window, label: &str, cx: &mut gpui_kit::App) {
    let node = w.find_by_label(label);
    let menu = node
        .path()
        .iter()
        .rev()
        .find(|id| matches!(id, ElementId::View(_)))
        .unwrap()
        .clone();
    let target = node.path().last().unwrap().clone();
    w.within(menu).click(target, cx);
}

fn visit_group_delete_with_expected(
    cx: &mut TestAppContext,
    move_items_to_group_id: Option<&str>,
    move_to_next: bool,
) -> (AnyWindowHandle, Entity<Table>) {
    use boardcraft_mobile_edit_client::{SavedItem, TableCommand, TableWindow};

    let groups = serde_json::from_value(json!([
        {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,
            "items":[{"id":Uuid::from_u128(59),"revision":1,"title":"Ink"}]},
        {"id":"g-b","name":"Work","colour":"#443322","revision":1,"collapsed":false,
            "items":[{"id":Uuid::from_u128(61),"revision":1,"title":"Ink"}]}
    ]))
    .unwrap();
    let read = MainTableRead::from_response(groups, 7, 1, true, true).unwrap();
    let mut columns = super::columns::tests::snapshot(240);
    columns.board_revision = 7;
    columns.cells.clear();
    let window = TableWindow {
        offset: 0,
        board_revision: 7,
        view_revision: 1,
        search_revision: None,
        items: vec![
            SavedItem {
                group_id: None,
                parent_item_id: None,
                id: Uuid::from_u128(59),
                revision: 1,
                title: "Ink".into(),
                update_count: 0,
            },
            SavedItem {
                group_id: None,
                parent_item_id: None,
                id: Uuid::from_u128(61),
                revision: 1,
                title: "Ink".into(),
                update_count: 0,
            },
        ],
        columns,
        status: None,
    };
    let binding = session::Session::with_windowed_command_for_tests(
        read.clone(),
        window,
        vec![],
        TableCommand::Group {
            id: "g-a".into(),
            board_revision: 7,
            restore: false,
            delete: true,
            move_items_to_group_id: move_items_to_group_id.map(str::to_owned),
        },
        Ok(()),
    );
    let (handle, table) = visit_session_read(cx, read, binding);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("group-menu-g-a", cx);
        click_menu_label(w, "Delete group", cx);
        w.render_frame(cx);
        if move_to_next {
            let editor = table.read(cx).editor.clone().unwrap();
            editor.update(cx, |editor, cx| {
                editor.choose_delete_group_destination("g-b", w, cx)
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("delete-group-destination").value(),
                Some("Move to Work")
            );
        }
        w.click("confirm", cx);
    })
    .unwrap();
    (handle, table)
}

#[gpui_kit::test]
fn delete_group_confirm_moves_items_to_the_chosen_group(cx: &mut TestAppContext) {
    let (handle, table) = visit_group_delete_with_expected(cx, Some("g-b"), true);
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn delete_group_confirm_keeps_items_with_the_deleted_group(cx: &mut TestAppContext) {
    let (handle, table) = visit_group_delete_with_expected(cx, None, false);
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(table.read(cx).editor.is_none());
    })
    .unwrap();
}

/// A heading drag held when a dialog opens must not consume the dialog's
/// release; the dialog button's click still has to reach it.
#[gpui_kit::test]
fn a_held_heading_drag_does_not_swallow_a_dialog_button_click(cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    let (handle, table) = visit(cx, true);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let heading = w.find("heading-g-a").bounds().center();
        w.dispatch_event(
            gpui_kit::MouseDownEvent {
                button: MouseButton::Left,
                position: heading,
                modifiers: w.modifiers(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                pressed_button: Some(MouseButton::Left),
                position: heading + gpui_kit::point(px(12.), px(0.)),
                modifiers: w.modifiers(),
            }
            .to_platform_input(),
            cx,
        );
        w.draw(cx).clear(cx);
        table.update(cx, |table, cx| {
            table.open_editor(super::editor::Kind::Group(Some("g-a".into())), w, cx)
        });
        w.render_frame(cx);
        assert!(w.try_find("cancel").is_some(), "the group editor opened");
        w.click("cancel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(
            table.read(cx).editor.is_none(),
            "the dialog Cancel click must not be swallowed by the held heading drag"
        )
    });
}
