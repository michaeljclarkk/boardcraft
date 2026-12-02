use super::*;
use crate::{NotificationAction, workspace::WorkspaceFuture};
use boardcraft_mobile_edit_client::{
    ActivityEntry, BoardSummary, DirectoryUser, MyWorkBoard, MyWorkPerson, NotificationInbox,
};
use gpui_kit::{
    AnyWindowHandle, Bounds, Context, IntoElement, Render, TestAppContext, WindowBounds,
    WindowOptions, size, test::TestWindowExt,
};
use std::cell::{Cell, RefCell};

const BOARD: Uuid = Uuid::from_u128(21);

#[derive(Default)]
struct Services {
    revision: Cell<i64>,
    conflict: Cell<bool>,
    fail_create: Cell<bool>,
    saves: RefCell<Vec<SaveMyWorkPreferences>>,
    creates: RefCell<Vec<CreateMyWorkItem>>,
}

impl WorkspaceTransport for Services {
    fn my_work(&self, input: MyWorkInput) -> WorkspaceFuture<MyWorkData> {
        let data = MyWorkData {
            preferences: MyWorkPreferences {
                revision: self.revision.get(),
                ..Default::default()
            },
            boards: vec![MyWorkBoard {
                id: BOARD,
                name: "Review".into(),
                workspace_name: "Projects".into(),
                can_create: true,
            }],
            people: vec![MyWorkPerson {
                id: "alex".into(),
                name: "Alex".into(),
            }],
            can_create: true,
            buckets: MyWorkBucketKind::ALL
                .into_iter()
                .filter(|kind| input.bucket.is_none_or(|requested| requested == *kind))
                .map(|kind| {
                    let today = kind == MyWorkBucketKind::Today;
                    MyWorkBucket {
                        kind,
                        total_count: usize::from(today),
                        next_offset: None,
                        items: today
                            .then(|| MyWorkItem {
                                id: Uuid::from_u128(22),
                                name: "Review agenda".into(),
                                board_id: BOARD,
                                board_name: "Review".into(),
                                group_id: "active".into(),
                                group_name: "Active".into(),
                                parent_item_id: None,
                                due: None,
                                status: None,
                                date_column: None,
                                status_column: None,
                                people: Vec::new(),
                                is_done: false,
                            })
                            .into_iter()
                            .collect(),
                    }
                })
                .collect(),
        };
        Box::pin(async move { Ok(data) })
    }

    fn save_my_work_preferences(
        &self,
        input: SaveMyWorkPreferences,
    ) -> WorkspaceFuture<MyWorkPreferences> {
        self.saves.borrow_mut().push(input.clone());
        let conflict = self.conflict.replace(false);
        let revision = self.revision.get() + 1;
        self.revision.set(revision);
        Box::pin(async move {
            if conflict {
                Err(EditError::Conflict)
            } else {
                Ok(MyWorkPreferences {
                    revision,
                    board_ids: input.board_ids,
                    person_ids: input.person_ids,
                    hide_done: input.hide_done,
                })
            }
        })
    }

    fn my_work_create_groups(&self, _: Uuid) -> WorkspaceFuture<Vec<MyWorkGroup>> {
        Box::pin(async {
            Ok(vec![MyWorkGroup {
                id: "active".into(),
                name: "Active".into(),
            }])
        })
    }

    fn create_my_work_item(&self, input: CreateMyWorkItem) -> WorkspaceFuture<CreatedMyWorkItem> {
        self.creates.borrow_mut().push(input.clone());
        let fail = self.fail_create.replace(false);
        Box::pin(async move {
            if fail {
                Err(EditError::Transport)
            } else {
                Ok(CreatedMyWorkItem {
                    id: input.id,
                    board_id: input.board_id,
                    group_id: input.group_id,
                    name: input.name,
                    revision: 1,
                })
            }
        })
    }

    fn list_boards(&self) -> WorkspaceFuture<Vec<BoardSummary>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn notifications(&self) -> WorkspaceFuture<NotificationInbox> {
        Box::pin(async { Err(EditError::Transport) })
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
    fn board_link(&self, _: Uuid) -> String {
        String::new()
    }
}

struct WorkWindow {
    work: Entity<MyWork>,
    events: Vec<MyWorkEvent>,
    _events: Subscription,
}

impl Render for WorkWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.work.clone()
    }
}

fn visit(
    presentation: UiPresentation,
    services: Rc<Services>,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<WorkWindow>) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(400.), px(800.)),
                ))),
                ..WindowOptions::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let work = cx.new(|cx| {
                        let mut work = MyWork::new(services, presentation, window, cx);
                        work.refresh(cx);
                        work
                    });
                    let events = cx.subscribe(&work, |view: &mut WorkWindow, _, event, _| {
                        view.events.push(event.clone());
                    });
                    WorkWindow {
                        work,
                        events: Vec::new(),
                        _events: events,
                    }
                })
            },
        )
        .unwrap()
    })
}

#[gpui_kit::test]
fn a_narrow_desktop_opens_the_item_without_mobile_controls(cx: &mut TestAppContext) {
    let (window, view) = visit(UiPresentation::Desktop, Rc::default(), cx);
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("my-work-refresh").is_some());
        assert!(window.try_find("my-work-buckets").is_none());
        assert!(window.try_find("my-work-add").is_none());
        window.click(format!("my-work-item-{}", Uuid::from_u128(22)), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(
            view.read(cx).events,
            vec![MyWorkEvent::OpenItem {
                board_id: BOARD,
                item_id: Uuid::from_u128(22),
            }]
        );
    });
}

#[gpui_kit::test]
fn following_conflict_keeps_the_selection_until_the_user_retries(cx: &mut TestAppContext) {
    let services = Rc::new(Services::default());
    services.conflict.set(true);
    let (window, view) = visit(UiPresentation::Mobile, services.clone(), cx);
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).work.read(cx).selected,
            Some(MyWorkBucketKind::Today)
        );
        window.click("my-work-following", cx);
        window.click("my-work-choice-alex", cx);
        window.click("my-work-apply", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(services.saves.borrow().len(), 1);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("my-work-choice-status").is_some());
        let picker = view.read(cx).work.read(cx).picker.as_ref().unwrap();
        assert_eq!(picker.baseline.as_ref().unwrap().revision, 1);
        assert!(picker.selected.contains("alex"));
        window.click("my-work-apply", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let saves = services.saves.borrow();
    assert_eq!(saves.len(), 2);
    assert_eq!(saves[1].expected_revision, 1);
    assert_eq!(saves[1].person_ids, ["alex"]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("my-work-choices").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn another_attempt_with_the_same_create_draft_reuses_the_item_id(cx: &mut TestAppContext) {
    let services = Rc::new(Services::default());
    services.fail_create.set(true);
    let (window, _) = visit(UiPresentation::Mobile, services.clone(), cx);
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("my-work-add", cx);
        window.click("my-work-item-name", cx);
        window.input("Review checklist", cx);
        window.click("my-work-create-board", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("my-work-choice-{BOARD}"), cx);
        window.click("my-work-create-group", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("my-work-choice-active", cx);
        window.click("my-work-create-save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("my-work-item-name").value(),
            Some("Review checklist")
        );
        assert!(window.try_find("my-work-create-error").is_some());
        window.click("my-work-create-save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let creates = services.creates.borrow();
    assert_eq!(creates.len(), 2);
    assert_eq!(creates[0], creates[1]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("my-work-created-open").is_some());
    })
    .unwrap();
}
