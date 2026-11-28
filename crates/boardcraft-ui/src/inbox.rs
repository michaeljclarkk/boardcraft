//! Notification inbox presentation shared by every shell.
use boardcraft_mobile_edit_client::InboxNotification;
use gpui_kit::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Window,
    component::{Disableable, Sizable, button::Button, label::Label},
    div,
};
use std::rc::Rc;
use uuid::Uuid;

#[derive(Clone, Copy, Debug)]
pub enum NotificationAction {
    Read { id: Uuid, read: bool },
    Delete(Uuid),
    ReadAll,
    Open { id: Uuid, board: Uuid, item: Uuid },
}

type InboxAction = Rc<dyn Fn(&NotificationAction, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct InboxContent {
    notifications: Vec<InboxNotification>,
    unread: i64,
    loaded: bool,
    loading: bool,
    disabled: bool,
    message: SharedString,
    touch: bool,
    action: Option<InboxAction>,
}

impl InboxContent {
    pub fn new(notifications: Vec<InboxNotification>, unread: i64) -> Self {
        Self {
            notifications,
            unread,
            loaded: true,
            loading: false,
            disabled: false,
            message: SharedString::default(),
            touch: false,
            action: None,
        }
    }

    pub fn loaded(mut self, loaded: bool) -> Self {
        self.loaded = loaded;
        self
    }
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = message.into();
        self
    }
    pub fn touch(mut self, touch: bool) -> Self {
        self.touch = touch;
        self
    }
    pub fn on_action(
        mut self,
        listener: impl Fn(&NotificationAction, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(Rc::new(listener));
        self
    }
}

impl RenderOnce for InboxContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let button = |id: SharedString, label: &'static str, action, disabled| {
            let listener = self.action.clone();
            let button = Button::new(id)
                .label(label)
                .disabled(self.disabled || disabled || listener.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(listener) = &listener {
                        listener(&action, window, cx);
                    }
                });
            if self.touch { button.large() } else { button }
        };
        let mut inbox = div()
            .id("notification-inbox")
            .role(Role::Region)
            .aria_label("Notifications")
            .flex()
            .flex_col()
            .gap_3()
            .child(Label::new("Notifications").text_lg());
        if self.loaded {
            inbox = inbox.child(Label::new(if self.unread == 0 {
                "You're all caught up".to_owned()
            } else {
                format!("{} unread", self.unread)
            }));
        }
        inbox = inbox.child(button(
            "notifications-read-all".into(),
            "Mark all as read",
            NotificationAction::ReadAll,
            self.unread == 0,
        ));
        if self.loading {
            inbox = inbox.child(Label::new("Loading notifications…"));
        }
        if !self.message.is_empty() {
            inbox = inbox.child(Label::new(self.message.clone()));
        }
        for notification in &self.notifications {
            let id = notification.id;
            let unread = notification.read_at.is_none();
            let mut heading = div()
                .id(SharedString::from(format!("notification-heading-{id}")))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Label::new(notification.title.clone())
                        .id(SharedString::from(format!("notification-title-{id}"))),
                );
            if unread {
                heading = heading.child(
                    Label::new("Unread")
                        .id(SharedString::from(format!("notification-unread-{id}"))),
                );
            }
            inbox = inbox.child(
                div()
                    .id(SharedString::from(format!("notification-{id}")))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(heading)
                    .child(
                        Label::new(notification.message.clone())
                            .id(SharedString::from(format!("notification-message-{id}"))),
                    )
                    .child(
                        Label::new(format!(
                            "{} — {}",
                            notification.board_name, notification.item_name
                        ))
                        .id(SharedString::from(format!("notification-context-{id}"))),
                    )
                    .child(
                        Label::new(notification.created_at.clone())
                            .id(SharedString::from(format!("notification-created-{id}"))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(button(
                                format!("notification-read-{id}").into(),
                                if unread { "Mark read" } else { "Mark unread" },
                                NotificationAction::Read { id, read: unread },
                                false,
                            ))
                            .child(button(
                                format!("notification-delete-{id}").into(),
                                "Delete",
                                NotificationAction::Delete(id),
                                false,
                            ))
                            .child(button(
                                format!("notification-open-{id}").into(),
                                "Open",
                                NotificationAction::Open {
                                    id,
                                    board: notification.board_id,
                                    item: notification.item_id,
                                },
                                false,
                            )),
                    ),
            );
        }
        inbox
    }
}
