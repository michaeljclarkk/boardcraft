use super::*;
use crate::groups::OpenView;
use boardcraft_mobile_edit_client::{InboxNotification, MainTableRead, SavedView, ViewFilters};
use gpui_kit::{
    AnyWindowHandle, Bounds, TestAppContext, WindowBounds, WindowOptions, px, size,
    test::TestWindowExt,
};

struct Services;

impl WorkspaceTransport for Services {
    fn list_boards(&self) -> WorkspaceFuture<Vec<BoardSummary>> {
        Box::pin(async {
            Ok(vec![BoardSummary {
                id: Uuid::from_u128(201),
                workspace_id: Uuid::from_u128(1),
                name: "Review".into(),
            }])
        })
    }
    fn notifications(&self) -> WorkspaceFuture<NotificationInbox> {
        Box::pin(async {
            Ok(NotificationInbox {
                unread: 1,
                notifications: vec![InboxNotification {
                    id: Uuid::from_u128(900),
                    board_id: Uuid::from_u128(201),
                    item_id: Uuid::from_u128(61),
                    automation_id: None,
                    kind: "automation".into(),
                    title: "Review ready".into(),
                    message: "Changed".into(),
                    board_name: "Review".into(),
                    item_name: "Review".into(),
                    automation_name: None,
                    created_at: "2026-11-28T11:00:00Z".into(),
                    read_at: None,
                    seen_at: None,
                }],
            })
        })
    }
    fn notification_action(&self, _: NotificationAction) -> WorkspaceFuture<()> {
        Box::pin(async { Ok(()) })
    }
    fn mark_seen(&self, _: Vec<Uuid>) -> WorkspaceFuture<()> {
        Box::pin(async { Ok(()) })
    }
    fn activity(&self, _: Uuid, _: Uuid) -> WorkspaceFuture<Vec<ActivityEntry>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn people(&self, _: String) -> WorkspaceFuture<Vec<DirectoryUser>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn board_link(&self, board: Uuid) -> String {
        format!("http://127.0.0.1:4321/boards/{board}")
    }
}

struct Visit {
    workspace: Entity<Workspace>,
    rejected: usize,
    _events: Subscription,
}
impl Render for Visit {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.workspace.clone()
    }
}

fn read() -> MainTableRead {
    let groups = serde_json::from_value(serde_json::json!([{
        "id":"work", "name":"Work", "colour":"#579bfc", "revision":1, "collapsed":true,
        "items":[
            {"id":Uuid::from_u128(59),"title":"Review","revision":1},
            {"id":Uuid::from_u128(61),"title":"Review","revision":1}
        ]
    }]))
    .unwrap();
    MainTableRead::from_response(groups, 1, 1, true, true).unwrap()
}

fn visit(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Visit>) {
    visit_with(cx, Session::with_snapshot_for_tests(read()), None)
}

fn visit_with(
    cx: &mut TestAppContext,
    session: Session,
    destination: Option<BoardDestination>,
) -> (AnyWindowHandle, Entity<Visit>) {
    let destination = destination.or_else(|| Some(BoardDestination::board(Uuid::from_u128(201))));
    cx.update(gpui_kit::init);
    let pair = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1000.), px(1000.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let previous_password = cx.new(|cx| InputState::new(window, cx).masked(true));
                    previous_password.update(cx, |input, cx| input.focus(window, cx));
                    let workspace = cx.new(|cx| {
                        Workspace::new(
                            session,
                            Rc::new(Services),
                            UiPresentation::Mobile,
                            destination,
                            window,
                            cx,
                        )
                    });
                    let events = cx.subscribe(&workspace, |visit: &mut Visit, _, event, _| {
                        if matches!(event, WorkspaceEvent::SessionRejected) {
                            visit.rejected += 1;
                        }
                    });
                    Visit {
                        workspace,
                        rejected: 0,
                        _events: events,
                    }
                })
            },
        )
        .unwrap()
    });
    cx.run_until_parked();
    pair
}

#[gpui_kit::test]
fn linked_preview_board_destination_uses_shared_workspace_navigation(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let target = Uuid::from_u128(202);
    cx.update_window(window, |_, _, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| cx.emit(OpenBoard(target)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            workspace.read(cx).destination,
            Some(BoardDestination::board(target))
        );
        assert!(workspace.read(cx).pending_item.is_none());
    })
    .unwrap();
}

#[test]
fn browser_route_matches_reference_board_paths() {
    let board = Uuid::from_u128(201);
    let view = Uuid::from_u128(301);
    let board_only = BoardDestination::board(board);
    let with_view = BoardDestination::view(board, Some(view));
    assert_eq!(board_only.web_path(), format!("/web/boards/{board}"));
    assert_eq!(
        with_view.web_path(),
        format!("/web/boards/{board}/views/{view}")
    );
    assert_eq!(
        BoardDestination::parse_web_path(&board_only.web_path()),
        Some(board_only)
    );
    assert_eq!(
        BoardDestination::parse_web_path(&with_view.web_path()),
        Some(with_view)
    );
    assert_eq!(BoardDestination::parse_web_path("/web/"), None);
    assert_eq!(
        BoardDestination::parse_web_path(&format!("/web/boards/{board}/views/not-a-uuid")),
        None
    );
    assert_eq!(
        BoardDestination::parse_web_path(&format!("/web/boards/{board}/views/{view}/extra")),
        None
    );
}

#[gpui_kit::test]
fn picking_a_saved_view_raises_it_through_the_shared_destination(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let view = Uuid::from_u128(301);
    cx.update_window(window, |_, _, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| cx.emit(OpenView(view)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).destination,
            Some(BoardDestination::view(Uuid::from_u128(201), Some(view)))
        );
    });
}

#[gpui_kit::test]
fn deep_linked_view_applies_its_saved_filters(cx: &mut TestAppContext) {
    let view = Uuid::from_u128(302);
    let (window, visit) = visit_with(
        cx,
        Session::with_snapshot_and_views_for_tests(
            read(),
            vec![SavedView {
                id: view,
                name: "Blank".into(),
                filter: String::new(),
                shared: false,
                owner: Uuid::from_u128(1),
                filters: ViewFilters {
                    include_empty_status: true,
                    ..Default::default()
                },
            }],
        ),
        Some(BoardDestination::view(Uuid::from_u128(201), Some(view))),
    );
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            workspace.read(cx).destination,
            Some(BoardDestination::view(Uuid::from_u128(201), Some(view)))
        );
        assert!(matches!(workspace.read(cx).page, Page::Board));
        let table = workspace.read(cx).table.clone().unwrap();
        assert!(
            table.read(cx).filters().include_empty_status,
            "the deep-linked view's saved filters must reach the shared table"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn workspace_takes_focus_from_the_removed_sign_in_field(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(visit.read(cx).workspace.read(cx).focus.is_focused(window));
        window.press("tab", cx);
        assert!(!visit.read(cx).workspace.read(cx).focus.is_focused(window));
    })
    .unwrap();
}

#[gpui_kit::test]
fn permission_loss_keeps_session_while_rejection_requests_sign_in(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, _, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| cx.emit(AccessLost(EditError::PermissionDenied)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        assert_eq!(visit.read(cx).rejected, 0);
        assert!(matches!(workspace.read(cx).page, Page::Failed));
        assert_eq!(workspace.read(cx).message, "Destination unavailable");
        workspace.update(cx, |workspace, cx| {
            workspace.show_snapshot(Uuid::from_u128(201), "Review".into(), read(), window, cx)
        });
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |_, cx| cx.emit(AccessLost(EditError::SessionRejected)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(visit.read(cx).rejected, 1));
}

#[gpui_kit::test]
fn back_cancels_inbox_read_without_populating_the_returned_board(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("notifications", cx);
        assert!(matches!(workspace.read(cx).page, Page::Inbox));
        assert!(workspace.read(cx).pending);
        window.press("escape", cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(matches!(workspace.page, Page::Board));
        assert!(!workspace.pending);
        assert!(workspace.inbox.is_none());
    });
}

#[gpui_kit::test]
fn notification_opens_its_item_uuid_and_unfolds_the_group(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("notifications", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("notification-open-{}", Uuid::from_u128(900)), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            window
                .find(format!("item-{}", Uuid::from_u128(61)))
                .focused(),
            Some(true)
        );
        assert_ne!(
            window
                .find(format!("item-{}", Uuid::from_u128(59)))
                .focused(),
            Some(true)
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn name_submission_blocks_logout_navigation_and_back_until_it_settles(cx: &mut TestAppContext) {
    let (window, visit) = visit(cx);
    let workspace = cx.read(|cx| visit.read(cx).workspace.clone());
    let item = Uuid::from_u128(59);
    cx.update_window(window, |_, window, cx| {
        let table = workspace.read(cx).table.clone().unwrap();
        table.update(cx, |table, cx| table.focus_item(item, window, cx));
        window.render_frame(cx);
        window.double_click(format!("item-{item}"), cx);
        assert!(workspace.read(cx).is_busy(cx));
        assert_eq!(window.find("logout").disabled(), Some(true));
        window.press("ctrl-a", cx);
        window.input("Pending name", cx);
        window.press("enter", cx);
        assert!(workspace.read(cx).is_busy(cx));
        assert_eq!(window.find("logout").disabled(), Some(true));
        workspace.update(cx, |workspace, cx| workspace.navigate(None, window, cx));
        assert!(matches!(workspace.read(cx).page, Page::Board));
        assert_eq!(
            workspace.read(cx).destination,
            Some(BoardDestination::board(Uuid::from_u128(201)))
        );
        window.press("escape", cx);
        assert!(matches!(workspace.read(cx).page, Page::Board));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!workspace.read(cx).is_busy(cx));
        assert_ne!(window.find("logout").disabled(), Some(true));
    })
    .unwrap();
}
