//! Scheduled item updates and replies, managed from their own shared item tab.
use super::updates;
use crate::session::{self, Session};
use boardcraft_mobile_edit_client::{EditError, ScheduledPost, ScheduledPostState};
use gpui_kit::component::{
    ActiveTheme, Disableable, WindowExt,
    button::Button,
    date_picker::{DatePicker, DatePickerState},
    label::Label,
    spinner::Spinner,
    text::TextView,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, Role, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    TestSupportExt, Window, div, px,
};
use uuid::Uuid;

type Work = std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), EditError>>>>;

pub(super) struct Scheduled {
    session: Session,
    board: Uuid,
    item: Uuid,
    updates: Entity<updates::Updates>,
    posts: Vec<ScheduledPost>,
    has_more: bool,
    loading: bool,
    loaded: bool,
    busy: bool,
    error: Option<String>,
    generation: u64,
    request: Option<Task<()>>,
    action: Option<Task<()>>,
    rescheduling: Option<Uuid>,
    reschedule_input: Entity<DatePickerState>,
    reschedule_error: Option<String>,
    _updates_observe: Subscription,
    _updates_events: Subscription,
}

impl Scheduled {
    pub(super) fn new(
        session: Session,
        board: Uuid,
        item: Uuid,
        updates: Entity<updates::Updates>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reschedule_input = updates::schedule_picker(&session, window, cx);
        let updates_observe = cx.observe(&updates, |_, _, cx| cx.notify());
        let updates_events = cx.subscribe_in(
            &updates,
            window,
            |view: &mut Scheduled, _, event: &updates::UpdatesEvent, window, cx| {
                if matches!(event, updates::UpdatesEvent::PostScheduled) {
                    view.refresh(window, cx);
                }
            },
        );
        Self {
            session,
            board,
            item,
            updates,
            posts: Vec::new(),
            has_more: false,
            loading: false,
            loaded: false,
            busy: false,
            error: None,
            generation: 0,
            request: None,
            action: None,
            rescheduling: None,
            reschedule_input,
            reschedule_error: None,
            _updates_observe: updates_observe,
            _updates_events: updates_events,
        }
    }

    pub(super) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rescheduling = None;
        self.reschedule_error = None;
        self.load(0, window, cx);
    }

    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loaded {
            self.load(0, window, cx);
        }
    }

    fn load(&mut self, offset: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.request = None;
        self.loading = true;
        self.loaded = true;
        self.error = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(window, async move |owner, cx| {
            let result =
                session::read_scheduled_updates(&session, board, item, offset, &executor).await;
            let _ = owner.update_in(cx, |view, _, cx| {
                if view.generation != generation {
                    return;
                }
                view.loading = false;
                view.request = None;
                match result {
                    Ok(page) => {
                        if offset == 0 {
                            view.posts = page.posts;
                        } else {
                            for post in page.posts {
                                if let Some(existing) = view
                                    .posts
                                    .iter_mut()
                                    .find(|existing| existing.id == post.id)
                                {
                                    *existing = post;
                                } else {
                                    view.posts.push(post);
                                }
                            }
                        }
                        view.has_more = page.has_more;
                        let posts = view.posts.clone();
                        view.updates
                            .update(cx, |updates, _| updates.refresh_scheduled_edit(&posts));
                    }
                    Err(error) => {
                        view.error = Some(format!(
                            "Scheduled updates could not load. {}",
                            crate::home::reason(&error)
                        ));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>, work: Work) {
        if self.busy || !self.updates.read(cx).write_permission().unwrap_or(false) {
            return;
        }
        self.busy = true;
        self.error = None;
        let updates = self.updates.clone();
        self.action = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.busy = false;
                view.action = None;
                match result {
                    Ok(()) => {
                        view.rescheduling = None;
                        view.reschedule_error = None;
                        view.load(0, window, cx);
                        updates.update(cx, |updates, cx| updates.refresh(window, cx));
                    }
                    Err(error) => {
                        view.error = Some(format!(
                            "The scheduled update could not be changed. {}",
                            crate::home::reason(&error)
                        ));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn publish(&mut self, id: Uuid, revision: u32, window: &mut Window, cx: &mut Context<Self>) {
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        let work = Box::pin(async move {
            session::publish_scheduled_post(&session, board, item, id, revision, &executor)
                .await
                .map(|_| ())
        });
        self.start(window, cx, work);
    }

    fn cancel(&mut self, id: Uuid, revision: u32, window: &mut Window, cx: &mut Context<Self>) {
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        let work = Box::pin(async move {
            session::cancel_scheduled_post(&session, board, item, id, revision, &executor)
                .await
                .map(|_| ())
        });
        self.start(window, cx, work);
    }

    fn retry(
        &mut self,
        id: Uuid,
        revision: u32,
        scheduled_at: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        let work = Box::pin(async move {
            session::retry_scheduled_post(
                &session,
                board,
                item,
                id,
                revision,
                scheduled_at,
                &executor,
            )
            .await
            .map(|_| ())
        });
        self.start(window, cx, work);
    }

    fn reschedule(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if !self.updates.read(cx).write_permission().unwrap_or(false) {
            return;
        }
        let Some(post) = self.posts.iter().find(|post| post.id == id) else {
            return;
        };
        self.rescheduling = Some(id);
        self.reschedule_error = None;
        updates::set_schedule_picker(
            &self.session,
            &self.reschedule_input,
            &post.scheduled_at,
            window,
            cx,
        );
        cx.notify();
    }

    fn dismiss_reschedule(&mut self, cx: &mut Context<Self>) {
        self.rescheduling = None;
        self.reschedule_error = None;
        cx.notify();
    }

    fn submit_reschedule(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(post) = self.posts.iter().find(|post| post.id == id) else {
            return;
        };
        let revision = post.revision;
        let value =
            updates::schedule_value(&self.session, &self.reschedule_input, cx).unwrap_or_default();
        let Some(instant) = crate::inbox::instant_millis(&value) else {
            self.reschedule_error = Some("Choose a valid date and time.".into());
            cx.notify();
            return;
        };
        if instant <= crate::inbox::now_millis() {
            self.reschedule_error = Some("Choose a time in the future.".into());
            cx.notify();
            return;
        }
        self.reschedule_error = None;
        self.retry(id, revision, value, window, cx);
    }

    fn delete(&mut self, post: ScheduledPost, window: &mut Window, cx: &mut Context<Self>) {
        if !self.updates.read(cx).write_permission().unwrap_or(false) {
            return;
        }
        let owner = cx.weak_entity();
        let id = post.id;
        let revision = post.revision;
        let title = if post.parent_id.is_some() {
            "Delete scheduled reply?"
        } else {
            "Delete scheduled update?"
        };
        window.open_dialog(cx, move |dialog, _, _| {
            let owner = owner.clone();
            dialog
                .title(title)
                .child(
                    div()
                        .id("scheduled-delete-message")
                        .test_support()
                        .aria_label("This scheduled message will not be sent.")
                        .child("This scheduled message will not be sent."),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("scheduled-delete-dismiss")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("scheduled-delete-confirm")
                                .label("Delete")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let _ = owner.update(cx, |view, cx| {
                                        view.cancel(id, revision, window, cx)
                                    });
                                }),
                        ),
                )
        });
    }

    fn reschedule_panel(&self, post: &ScheduledPost, cx: &mut Context<Self>) -> AnyElement {
        let id = post.id;
        div()
            .id(SharedString::from(format!(
                "scheduled-reschedule-panel-{id}"
            )))
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(6.))
            .bg(cx.theme().muted)
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(if post.parent_id.is_some() {
                        "Reschedule reply"
                    } else {
                        "Reschedule update"
                    }),
            )
            .child(Label::new("Send at"))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "scheduled-reschedule-input-{id}"
                    )))
                    .test_support()
                    .aria_label("Reschedule date and time")
                    .child(
                        DatePicker::new(&self.reschedule_input)
                            .w_full()
                            .placeholder("Select date and time")
                            .disabled(self.busy),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(cx.theme().muted_foreground)
                    .child("Enter a future date and time in your device’s time zone."),
            )
            .when_some(self.reschedule_error.clone(), |panel, error| {
                panel.child(
                    div()
                        .id("scheduled-reschedule-error")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .text_color(cx.theme().danger)
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!(
                            "scheduled-reschedule-submit-{id}"
                        )))
                        .label("Schedule")
                        .disabled(
                            self.busy
                                || self.reschedule_input.read(cx).date_time().start().is_none(),
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| view.submit_reschedule(id, window, cx),
                        )),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "scheduled-reschedule-cancel-{id}"
                        )))
                        .label("Cancel")
                        .on_click(cx.listener(|view, _, _, cx| view.dismiss_reschedule(cx))),
                    ),
            )
            .into_any_element()
    }
}

fn timestamp(session: &Session, raw: &str) -> Option<String> {
    use gpui_kit::component::calendar::Date;
    let instant = crate::inbox::instant_millis(raw)?;
    let minutes = instant.div_euclid(60_000);
    let local = minutes + i64::from(session.utc_offset_minutes_at(instant).unwrap_or(0));
    let Date::Single(Some(day)) = Date::Single(raw.get(..10)?.parse().ok()) else {
        return None;
    };
    let day = match local.div_euclid(1440) - minutes.div_euclid(1440) {
        1 => day.tomorrow().ok()?,
        -1 => day.yesterday().ok()?,
        _ => day,
    };
    let time = format!(
        "{:02}:{:02}",
        local.rem_euclid(1440) / 60,
        local.rem_euclid(60)
    );
    crate::item_value::local_timestamp_caption(
        &day.to_string(),
        &time,
        &session.user_presentation(),
        true,
    )
}

impl Render for Scheduled {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let can_write = self.updates.read(cx).write_permission().unwrap_or(false);
        let editing_id = self.updates.read(cx).scheduled_edit_id();
        if self.posts.is_empty() && self.error.is_none() {
            let loading = self.loading || !self.loaded;
            return div()
                .id("scheduled-updates-empty")
                .test_support()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .py(px(60.))
                .px(px(20.))
                .text_center()
                .child(
                    div()
                        .id("scheduled-updates-empty-title")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(if loading {
                            "Loading scheduled updates…"
                        } else {
                            "Schedule updates for later"
                        })
                        .text_size(px(18.))
                        .font_weight(FontWeight::BOLD)
                        .child(if loading {
                            "Loading scheduled updates…"
                        } else {
                            "Schedule updates for later"
                        }),
                )
                .when(loading, |body| body.child(Spinner::new()))
                .when(!loading, |body| {
                    body.child(
                        div()
                            .id("scheduled-updates-empty-body")
                            .test_support()
                            .aria_label("Write updates and replies in advance. They stay here until their scheduled time.")
                            .max_w(px(420.))
                            .line_height(px(21.))
                            .text_color(muted)
                            .child("Write updates and replies in advance. They stay here until their scheduled time."),
                    )
                })
                .into_any_element();
        }
        let mut section = div()
            .id("item-scheduled-updates")
            .test_support()
            .role(Role::Region)
            .aria_label("Scheduled updates")
            .flex()
            .flex_col()
            .mb(px(20.))
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(8.))
            .p(px(12.))
            .child(
                div()
                    .id("scheduled-updates-heading")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(format!("Scheduled updates {}", self.posts.len()))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .mb(px(10.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .child("Scheduled updates")
                    .child(
                        div()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(muted)
                            .child(self.posts.len().to_string()),
                    ),
            );
        if let Some(error) = &self.error {
            section = section.child(
                div()
                    .id("scheduled-updates-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .mb(px(10.))
                    .text_color(cx.theme().danger)
                    .child(error.clone())
                    .child(
                        Button::new("scheduled-updates-retry")
                            .label("Retry")
                            .disabled(self.loading)
                            .on_click(cx.listener(|view, _, window, cx| view.load(0, window, cx))),
                    ),
            );
        }
        if self.loading && !self.posts.is_empty() {
            section = section.child(
                div()
                    .id("scheduled-updates-loading")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mb(px(8.))
                    .child(Spinner::new())
                    .child("Refreshing scheduled updates…"),
            );
        }
        for post in &self.posts {
            let id = post.id;
            let is_reply = post.parent_id.is_some();
            let kind = if is_reply {
                "Scheduled reply"
            } else {
                "Scheduled update"
            };
            let time = timestamp(&self.session, &post.scheduled_at)
                .unwrap_or_else(|| post.scheduled_at.clone());
            let html = if post.html.trim().is_empty() {
                post.body_source.clone()
            } else {
                post.html.clone()
            };
            let plain = updates::scheduled_plain_text(&html);
            let body = if post.html.trim().is_empty() && post.body_format == "markdown" {
                TextView::markdown(SharedString::from(format!("scheduled-text-{id}")), html)
            } else {
                TextView::html(SharedString::from(format!("scheduled-text-{id}")), html)
            }
            .style(updates::post_text_style(false, cx))
            .into_any_element();
            let body = div()
                .id(SharedString::from(format!("scheduled-content-{id}")))
                .test_support()
                .aria_label(plain)
                .min_w_0()
                .w_full()
                .child(body);
            let failed = post.state == ScheduledPostState::Failed;
            let revision = post.revision;
            let editing_this = editing_id == Some(id);
            let locked = self.busy || !can_write || editing_this;
            let editable = matches!(
                post.state,
                ScheduledPostState::Pending | ScheduledPostState::Failed
            ) && can_write
                && !self.busy
                && !editing_this;
            let content = if editing_this {
                self.updates
                    .update(cx, |updates, cx| updates.scheduled_editor(window, cx))
            } else {
                body.into_any_element()
            };
            let mut card = div()
                .id(SharedString::from(format!("scheduled-update-{id}")))
                .test_support()
                .role(Role::ListItem)
                .flex()
                .flex_col()
                .gap_2()
                .py(px(10.))
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .child(
                            div()
                                .id(SharedString::from(format!("scheduled-update-kind-{id}")))
                                .test_support()
                                .aria_label(kind.to_owned())
                                .font_weight(FontWeight::BOLD)
                                .child(kind),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("scheduled-update-time-{id}")))
                                .test_support()
                                .aria_label(time.clone())
                                .text_color(muted)
                                .child(time),
                        ),
                )
                .child(content);
            if let Some(file) = post.files.first() {
                let attachment = file.clone();
                card = card.child(
                    Button::new(SharedString::from(format!("scheduled-attachment-{id}")))
                        .accessibility_label(format!("Open attachment {} {}", file.name, file.id))
                        .label(format!("Attachment: {}", file.name))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.updates.update(cx, |_, cx| {
                                cx.emit(updates::UpdatesEvent::OpenFile(attachment.clone()))
                            });
                        })),
                );
            }
            if let Some(error) = post.error.as_deref().filter(|error| !error.is_empty()) {
                card = card.child(
                    div()
                        .id(SharedString::from(format!("scheduled-update-error-{id}")))
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error.to_owned())
                        .text_color(cx.theme().danger)
                        .child(error.to_owned()),
                );
            }
            if self.rescheduling == Some(id) && !editing_this {
                card = card.child(self.reschedule_panel(post, cx));
            }
            let delete_post = post.clone();
            let edit_post = post.clone();
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(
                        Button::new(SharedString::from(format!("scheduled-publish-{id}")))
                            .label(if is_reply {
                                "Post reply"
                            } else {
                                "Post update"
                            })
                            .disabled(locked)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.publish(id, revision, window, cx)
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("scheduled-edit-{id}")))
                            .label("Edit")
                            .disabled(!editable)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.rescheduling = None;
                                view.reschedule_error = None;
                                let post = edit_post.clone();
                                view.updates.update(cx, |updates, cx| {
                                    updates.begin_scheduled_edit(post, window, cx)
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("scheduled-reschedule-{id}")))
                            .label(if failed {
                                "Retry / reschedule"
                            } else {
                                "Reschedule"
                            })
                            .disabled(locked)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.reschedule(id, window, cx)
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("scheduled-delete-{id}")))
                            .label("Delete")
                            .disabled(locked)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.delete(delete_post.clone(), window, cx)
                            })),
                    ),
            );
            section = section.child(card);
        }
        if self.has_more {
            section = section.child(
                div().pt(px(10.)).child(
                    Button::new("scheduled-load-more")
                        .label("Load more scheduled updates")
                        .loading(self.loading)
                        .disabled(self.loading)
                        .on_click(cx.listener(|view, _, window, cx| {
                            let offset = view.posts.len() as u32;
                            view.load(offset, window, cx);
                        })),
                ),
            );
        }
        section.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{AutomationFuture, AutomationTransport};
    use crate::session::{BoardFuture, BoardTransport};
    use boardcraft_mobile_edit_client::{
        AutomationCatalog, AutomationHistory, AutomationRule, ConversationPage, SaveAutomationRule,
        ScheduledPostPage,
    };
    use gpui_kit::{
        AnyWindowHandle, AppContext, Bounds, TestAppContext, WindowBounds, WindowOptions, size,
        test::TestWindowExt,
    };
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::rc::Rc;

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Action {
        Publish(Uuid, u32),
        Cancel(Uuid, u32),
        Retry(Uuid, u32, String),
    }

    struct Transport {
        pages: RefCell<VecDeque<Result<ScheduledPostPage, EditError>>>,
        results: RefCell<VecDeque<Result<ScheduledPost, EditError>>>,
        reads: RefCell<Vec<u32>>,
        actions: RefCell<Vec<Action>>,
        conversation_reads: RefCell<usize>,
        can_write: Cell<bool>,
        edits: RefCell<Vec<(Uuid, u32, String, String)>>,
        edit_results: RefCell<VecDeque<Result<ScheduledPost, EditError>>>,
    }

    impl Transport {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                pages: RefCell::new(VecDeque::new()),
                results: RefCell::new(VecDeque::new()),
                reads: RefCell::new(Vec::new()),
                actions: RefCell::new(Vec::new()),
                conversation_reads: RefCell::new(0),
                can_write: Cell::new(true),
                edits: RefCell::new(Vec::new()),
                edit_results: RefCell::new(VecDeque::new()),
            })
        }
    }

    impl AutomationTransport for Transport {
        fn catalog(&self, _: Uuid) -> AutomationFuture<AutomationCatalog> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn rules(&self, _: Uuid, _: bool, _: i64) -> AutomationFuture<Vec<AutomationRule>> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn history(
            &self,
            _: Uuid,
            _: Option<String>,
            _: i64,
        ) -> AutomationFuture<AutomationHistory> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn save(&self, _: Uuid, _: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_enabled(
            &self,
            _: Uuid,
            _: String,
            _: i64,
            _: bool,
        ) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_archived(
            &self,
            _: Uuid,
            _: String,
            _: i64,
            _: bool,
        ) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
    }

    impl BoardTransport for Transport {
        fn table(&self, _: Uuid) -> BoardFuture<boardcraft_mobile_edit_client::MainTableRead> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn command(
            &self,
            _: Uuid,
            _: boardcraft_mobile_edit_client::TableCommand,
        ) -> BoardFuture<()> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn recovery(
            &self,
            _: Uuid,
            _: boardcraft_mobile_edit_client::RecoveryRequest,
        ) -> BoardFuture<boardcraft_mobile_edit_client::ArchiveRead> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn name_for_retry(
            &self,
            _: Uuid,
            _: Uuid,
        ) -> BoardFuture<boardcraft_mobile_edit_client::SavedItem> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn rename(
            &self,
            _: Uuid,
            _: Uuid,
            _: boardcraft_mobile_edit_client::NameEdit,
        ) -> BoardFuture<boardcraft_mobile_edit_client::SavedItem> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_status(&self, _: Uuid) -> BoardFuture<boardcraft_mobile_edit_client::StatusTable> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_status(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: boardcraft_mobile_edit_client::StatusEdit,
        ) -> BoardFuture<boardcraft_mobile_edit_client::StatusCell> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_status_labels(
            &self,
            _: Uuid,
            _: Uuid,
        ) -> BoardFuture<boardcraft_mobile_edit_client::StatusLabels> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn save_status_label(
            &self,
            _: Uuid,
            _: Uuid,
            _: String,
            _: boardcraft_mobile_edit_client::StatusLabelEdit,
        ) -> BoardFuture<boardcraft_mobile_edit_client::SavedStatusLabel> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_label_draft(&self, _: String) -> BoardFuture<Option<String>> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn update_label_draft(
            &self,
            _: String,
            _: Option<String>,
            _: Option<String>,
        ) -> BoardFuture<bool> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_conversation(&self, _: Uuid, _: Uuid, _: u32) -> BoardFuture<ConversationPage> {
            *self.conversation_reads.borrow_mut() += 1;
            let can_write = self.can_write.get();
            Box::pin(async move {
                Ok(ConversationPage {
                    board_id: Uuid::from_u128(1),
                    item_id: Uuid::from_u128(2),
                    item_revision: 1,
                    total_count: 0,
                    offset: 0,
                    has_more: false,
                    can_write,
                    mention_targets: Vec::new(),
                    posts: Vec::new(),
                })
            })
        }
        fn read_scheduled_updates(
            &self,
            _: Uuid,
            _: Uuid,
            offset: u32,
        ) -> BoardFuture<ScheduledPostPage> {
            self.reads.borrow_mut().push(offset);
            let result = self
                .pages
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(EditError::Transport));
            Box::pin(async move { result })
        }
        fn publish_scheduled_post(
            &self,
            _: Uuid,
            _: Uuid,
            id: Uuid,
            revision: u32,
        ) -> BoardFuture<ScheduledPost> {
            self.actions
                .borrow_mut()
                .push(Action::Publish(id, revision));
            let result = self
                .results
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(EditError::Transport));
            Box::pin(async move { result })
        }
        fn cancel_scheduled_post(
            &self,
            _: Uuid,
            _: Uuid,
            id: Uuid,
            revision: u32,
        ) -> BoardFuture<ScheduledPost> {
            self.actions.borrow_mut().push(Action::Cancel(id, revision));
            let result = self
                .results
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(EditError::Transport));
            Box::pin(async move { result })
        }
        fn retry_scheduled_post(
            &self,
            _: Uuid,
            _: Uuid,
            id: Uuid,
            revision: u32,
            scheduled_at: String,
        ) -> BoardFuture<ScheduledPost> {
            self.actions
                .borrow_mut()
                .push(Action::Retry(id, revision, scheduled_at));
            let result = self
                .results
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(EditError::Transport));
            Box::pin(async move { result })
        }
        fn edit_scheduled_post(
            &self,
            _: Uuid,
            _: Uuid,
            id: Uuid,
            expected_revision: u32,
            html: String,
            format: String,
        ) -> BoardFuture<ScheduledPost> {
            self.edits
                .borrow_mut()
                .push((id, expected_revision, html.clone(), format.clone()));
            let result = self
                .edit_results
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| {
                    let mut saved = post(id.as_u128(), None, ScheduledPostState::Pending);
                    saved.revision = expected_revision + 1;
                    saved.html = html;
                    saved.body_source = saved.html.clone();
                    saved.body_format = format;
                    Ok(saved)
                });
            Box::pin(async move { result })
        }
    }

    fn post(id: u128, parent: Option<u128>, state: ScheduledPostState) -> ScheduledPost {
        ScheduledPost {
            id: Uuid::from_u128(id),
            item_id: Uuid::from_u128(2),
            parent_id: parent.map(Uuid::from_u128),
            author_id: Uuid::from_u128(3),
            html: "<p>Hello <strong>scheduled</strong> world</p>".into(),
            body_source: "Hello scheduled world".into(),
            body_format: "html".into(),
            scheduled_at: "2099-01-01T00:00:00Z".into(),
            state,
            revision: 1,
            created_at: "2026-12-16T00:00:00Z".into(),
            published_at: None,
            next_attempt_at: None,
            attempts: 0,
            automatic_attempts: 0,
            error: None,
            files: Vec::new(),
        }
    }

    fn page(posts: Vec<ScheduledPost>, has_more: bool) -> ScheduledPostPage {
        ScheduledPostPage { posts, has_more }
    }

    fn visit(
        cx: &mut TestAppContext,
        transport: Rc<Transport>,
    ) -> (AnyWindowHandle, Entity<Scheduled>) {
        cx.update(gpui_kit::init);
        let session = Session::new(transport);
        cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(640.), px(800.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    let session = session.clone();
                    let board = Uuid::from_u128(1);
                    let item = Uuid::from_u128(2);
                    let updates = cx
                        .new(|cx| updates::Updates::new(session.clone(), board, item, window, cx));
                    updates.update(cx, |updates, cx| {
                        updates.use_desktop(cx);
                        updates.activate(window, cx);
                    });
                    cx.new(|cx| Scheduled::new(session, board, item, updates, window, cx))
                },
            )
            .unwrap()
        })
    }

    fn start(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<Scheduled>) {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.activate(window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_tab_starts_with_loading_then_empty_copy(cx: &mut TestAppContext) {
        let transport = Transport::new();
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![], false)));
        let (window, view) = visit(cx, transport.clone());
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("scheduled-updates-empty-title").label(),
                Some("Loading scheduled updates…")
            );
            view.update(cx, |view, cx| view.activate(window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("scheduled-updates-empty-title").label(),
                Some("Schedule updates for later")
            );
            assert_eq!(
                window.find("scheduled-updates-empty-body").label(),
                Some("Write updates and replies in advance. They stay here until their scheduled time.")
            );
            assert_eq!(&*transport.reads.borrow(), &[0]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_cards_render_kind_time_content_error_and_actions(cx: &mut TestAppContext) {
        let transport = Transport::new();
        let update = post(10, None, ScheduledPostState::Pending);
        let mut reply = post(11, Some(10), ScheduledPostState::Failed);
        reply.error = Some("Delivery failed".into());
        reply.scheduled_at = "2099-02-03T04:05:06Z".into();
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![update, reply], false)));
        let (window, view) = visit(cx, transport);
        start(cx, window, &view);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("scheduled-updates-heading").label(),
                Some("Scheduled updates 2")
            );
            assert_eq!(
                window
                    .find(format!("scheduled-update-kind-{}", Uuid::from_u128(10)))
                    .label(),
                Some("Scheduled update")
            );
            assert_eq!(
                window
                    .find(format!("scheduled-update-kind-{}", Uuid::from_u128(11)))
                    .label(),
                Some("Scheduled reply")
            );
            assert!(
                window
                    .find(format!("scheduled-update-time-{}", Uuid::from_u128(10)))
                    .label()
                    .is_some()
            );
            let content = window
                .find(format!("scheduled-content-{}", Uuid::from_u128(10)))
                .label()
                .unwrap()
                .to_owned();
            assert!(
                content.contains("Hello")
                    && content.contains("scheduled")
                    && content.contains("world")
            );
            assert_eq!(
                window
                    .find(format!("scheduled-update-error-{}", Uuid::from_u128(11)))
                    .label(),
                Some("Delivery failed")
            );
            assert_eq!(
                window
                    .find(format!("scheduled-publish-{}", Uuid::from_u128(10)))
                    .label(),
                Some("Post update")
            );
            assert_eq!(
                window
                    .find(format!("scheduled-publish-{}", Uuid::from_u128(11)))
                    .label(),
                Some("Post reply")
            );
            assert_ne!(
                window
                    .find(format!("scheduled-edit-{}", Uuid::from_u128(10)))
                    .disabled(),
                Some(true)
            );
            assert_eq!(
                window
                    .find(format!("scheduled-reschedule-{}", Uuid::from_u128(10)))
                    .label(),
                Some("Reschedule")
            );
            assert_eq!(
                window
                    .find(format!("scheduled-reschedule-{}", Uuid::from_u128(11)))
                    .label(),
                Some("Retry / reschedule")
            );
            assert!(window.try_find("scheduled-updates-error").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_list_pages_merge_more_updates(cx: &mut TestAppContext) {
        let transport = Transport::new();
        transport.pages.borrow_mut().push_back(Ok(page(
            vec![post(10, None, ScheduledPostState::Pending)],
            true,
        )));
        transport.pages.borrow_mut().push_back(Ok(page(
            vec![post(11, None, ScheduledPostState::Pending)],
            false,
        )));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("scheduled-updates-heading").label(),
                Some("Scheduled updates 1")
            );
            assert_eq!(
                window.find("scheduled-load-more").label(),
                Some("Load more scheduled updates")
            );
            window.click("scheduled-load-more", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(&*transport.reads.borrow(), &[0, 1]);
            assert_eq!(
                window.find("scheduled-updates-heading").label(),
                Some("Scheduled updates 2")
            );
            assert!(
                window
                    .find(format!("scheduled-update-{}", Uuid::from_u128(10)))
                    .visible()
            );
            assert!(
                window
                    .find(format!("scheduled-update-{}", Uuid::from_u128(11)))
                    .visible()
            );
            assert!(window.try_find("scheduled-load-more").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_publish_and_delete_reload_rows_and_refresh_item_updates(cx: &mut TestAppContext) {
        let transport = Transport::new();
        let current = || post(10, None, ScheduledPostState::Pending);
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![current()], false)));
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![current()], false)));
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![], false)));
        transport
            .results
            .borrow_mut()
            .push_back(Ok(post(10, None, ScheduledPostState::Published)));
        transport
            .results
            .borrow_mut()
            .push_back(Ok(post(10, None, ScheduledPostState::Cancelled)));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(*transport.conversation_reads.borrow(), 1);
            window.click(format!("scheduled-publish-{}", Uuid::from_u128(10)), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                &*transport.actions.borrow(),
                &[Action::Publish(Uuid::from_u128(10), 1)]
            );
            assert_eq!(&*transport.reads.borrow(), &[0, 0]);
            assert_eq!(*transport.conversation_reads.borrow(), 2);
            assert_eq!(
                window.find("scheduled-updates-heading").label(),
                Some("Scheduled updates 1")
            );
            window.click(format!("scheduled-delete-{}", Uuid::from_u128(10)), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("scheduled-delete-message").label(),
                Some("This scheduled message will not be sent.")
            );
            window.click("scheduled-delete-confirm", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                &*transport.actions.borrow(),
                &[
                    Action::Publish(Uuid::from_u128(10), 1),
                    Action::Cancel(Uuid::from_u128(10), 1)
                ]
            );
            assert_eq!(&*transport.reads.borrow(), &[0, 0, 0]);
            assert_eq!(*transport.conversation_reads.borrow(), 3);
            assert_eq!(
                window.find("scheduled-updates-empty-title").label(),
                Some("Schedule updates for later")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_load_and_action_failures_keep_retry(cx: &mut TestAppContext) {
        let transport = Transport::new();
        transport.pages.borrow_mut().push_back(Ok(page(
            vec![post(10, None, ScheduledPostState::Pending)],
            false,
        )));
        transport
            .pages
            .borrow_mut()
            .push_back(Err(EditError::Transport));
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![], false)));
        transport
            .results
            .borrow_mut()
            .push_back(Err(EditError::Transport));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(format!("scheduled-publish-{}", Uuid::from_u128(10)), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("scheduled-updates-error")
                    .label()
                    .unwrap()
                    .starts_with("The scheduled update could not be changed.")
            );
            assert!(window.find("scheduled-updates-retry").visible());
            assert_eq!(
                window.find("scheduled-updates-heading").label(),
                Some("Scheduled updates 1")
            );
            window.click("scheduled-updates-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("scheduled-updates-error")
                    .label()
                    .unwrap()
                    .starts_with("Scheduled updates could not load.")
            );
            window.click("scheduled-updates-retry", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("scheduled-updates-error").is_none());
            assert_eq!(
                window.find("scheduled-updates-empty-title").label(),
                Some("Schedule updates for later")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_reschedule_requires_a_future_local_time_and_retries(cx: &mut TestAppContext) {
        let transport = Transport::new();
        let mut failed = post(10, None, ScheduledPostState::Failed);
        failed.error = Some("Delivery failed".into());
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![failed], false)));
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![], false)));
        transport
            .results
            .borrow_mut()
            .push_back(Ok(post(10, None, ScheduledPostState::Pending)));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(format!("scheduled-reschedule-{}", Uuid::from_u128(10)), cx);
            window.render_frame(cx);
            assert!(
                window
                    .find(format!(
                        "scheduled-reschedule-panel-{}",
                        Uuid::from_u128(10)
                    ))
                    .visible()
            );
            assert!(
                window
                    .find(format!(
                        "scheduled-reschedule-input-{}",
                        Uuid::from_u128(10)
                    ))
                    .visible()
            );
            let picker = view.read(cx).reschedule_input.clone();
            assert!(picker.read(cx).date_time().start().is_some());
            picker.update(cx, |state, cx| {
                state.set_date_time(
                    gpui_kit::component::date_picker::DateTime::Single(
                        "2000-01-01T00:00:00".parse().ok(),
                    ),
                    window,
                    cx,
                )
            });
            window.render_frame(cx);
            window.click(
                format!("scheduled-reschedule-submit-{}", Uuid::from_u128(10)),
                cx,
            );
            window.render_frame(cx);
            assert_eq!(
                window.find("scheduled-reschedule-error").label(),
                Some("Choose a time in the future.")
            );
            assert!(transport.actions.borrow().is_empty());
            picker.update(cx, |state, cx| {
                state.set_date_time(
                    gpui_kit::component::date_picker::DateTime::Single(
                        "2099-02-03T04:05:00".parse().ok(),
                    ),
                    window,
                    cx,
                )
            });
            window.render_frame(cx);
            window.click(
                format!("scheduled-reschedule-submit-{}", Uuid::from_u128(10)),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                &*transport.actions.borrow(),
                &[Action::Retry(
                    Uuid::from_u128(10),
                    1,
                    "2099-02-03T04:05:00Z".into()
                )]
            );
            assert_eq!(&*transport.reads.borrow(), &[0, 0]);
            assert!(window.try_find("scheduled-updates-error").is_none());
            assert_eq!(
                window.find("scheduled-updates-empty-title").label(),
                Some("Schedule updates for later")
            );
        })
        .unwrap();
    }

    fn edit_key(id: Uuid) -> String {
        format!("scheduled-{id}")
    }

    #[gpui_kit::test]
    fn scheduled_edit_initializes_from_editor_source_and_saves_exact_payload(
        cx: &mut TestAppContext,
    ) {
        let transport = Transport::new();
        let mut source_post = post(10, None, ScheduledPostState::Pending);
        source_post.body_format = "editor".into();
        source_post.body_source = "<p>Source <strong>one</strong></p>".into();
        source_post.html = "<p>Different rendered</p>".into();
        source_post.revision = 7;
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![source_post.clone()], false)));
        let mut saved = source_post.clone();
        saved.revision = 8;
        saved.html = "<p>Saved source</p>".into();
        saved.body_source = "<p>Saved source</p>".into();
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![saved], false)));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        let id = Uuid::from_u128(10);
        let key = edit_key(id);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_ne!(
                window.find(format!("scheduled-edit-{id}")).disabled(),
                Some(true)
            );
            window.click(format!("scheduled-edit-{id}"), cx);
            window.render_frame(cx);
            assert!(window.find(format!("{key}-updates-composer")).visible());
            assert!(window.try_find(format!("scheduled-content-{id}")).is_none());
            window.click(format!("{key}-updates-submit"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                &*transport.edits.borrow(),
                &[(
                    id,
                    7,
                    "<p>Source <strong>one</strong></p>".to_owned(),
                    "editor".to_owned()
                )]
            );
            assert!(window.try_find(format!("{key}-updates-composer")).is_none());
            assert!(window.find(format!("scheduled-content-{id}")).visible());
            assert!(
                window
                    .find(format!("scheduled-content-{id}"))
                    .label()
                    .unwrap()
                    .contains("Saved source")
            );
            assert_eq!(&*transport.reads.borrow(), &[0, 0]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_edit_cancel_leaves_row_and_payload_untouched(cx: &mut TestAppContext) {
        let transport = Transport::new();
        let mut row = post(10, None, ScheduledPostState::Failed);
        row.body_format = "html".into();
        row.html = "<p>Cancel me intact</p>".into();
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![row], false)));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        let id = Uuid::from_u128(10);
        let key = edit_key(id);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_ne!(
                window.find(format!("scheduled-edit-{id}")).disabled(),
                Some(true)
            );
            window.click(format!("scheduled-edit-{id}"), cx);
            window.render_frame(cx);
            assert!(window.find(format!("{key}-updates-composer")).visible());
            window.click(format!("{key}-updates-cancel"), cx);
            window.render_frame(cx);
            assert!(window.try_find(format!("{key}-updates-composer")).is_none());
            assert!(
                window
                    .find(format!("scheduled-content-{id}"))
                    .label()
                    .unwrap()
                    .contains("Cancel me intact")
            );
            assert!(transport.edits.borrow().is_empty());
            assert_eq!(&*transport.reads.borrow(), &[0]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_edit_failure_retains_draft_and_error_then_retry_saves(cx: &mut TestAppContext) {
        let transport = Transport::new();
        let mut row = post(10, None, ScheduledPostState::Pending);
        row.body_format = "editor".into();
        row.body_source = "<p>Keep draft</p>".into();
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![row.clone()], false)));
        transport
            .edit_results
            .borrow_mut()
            .push_back(Err(EditError::Transport));
        let mut saved = row.clone();
        saved.revision = 2;
        saved.html = "<p>Keep draft edited</p>".into();
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![saved], false)));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        let id = Uuid::from_u128(10);
        let key = edit_key(id);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(format!("scheduled-edit-{id}"), cx);
            window.render_frame(cx);
            window.click(format!("{key}-input-state"), cx);
            window.input(" edited", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(format!("{key}-updates-submit"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("scheduled-edit-error")
                    .label()
                    .unwrap()
                    .starts_with("Could not save scheduled update. Your draft is retained.")
            );
            assert!(window.find(format!("{key}-updates-composer")).visible());
            window.click(format!("{key}-updates-submit"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(transport.edits.borrow().len(), 2);
            assert!(transport.edits.borrow()[1].2.contains("edited"));
            assert!(window.try_find(format!("{key}-updates-composer")).is_none());
            assert!(window.find(format!("scheduled-content-{id}")).visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_edit_conflict_refreshes_revision_and_retry_succeeds(cx: &mut TestAppContext) {
        let transport = Transport::new();
        let mut first = post(10, None, ScheduledPostState::Pending);
        first.body_format = "editor".into();
        first.body_source = "<p>Initial</p>".into();
        first.revision = 1;
        let mut second = first.clone();
        second.revision = 2;
        let mut third = first.clone();
        third.revision = 3;
        third.html = "<p>Final</p>".into();
        for row in [first, second, third] {
            transport
                .pages
                .borrow_mut()
                .push_back(Ok(page(vec![row], false)));
        }
        transport
            .edit_results
            .borrow_mut()
            .push_back(Err(EditError::Conflict));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        let id = Uuid::from_u128(10);
        let key = edit_key(id);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(format!("scheduled-edit-{id}"), cx);
            window.render_frame(cx);
            window.click(format!("{key}-updates-submit"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("scheduled-edit-error")
                    .label()
                    .unwrap()
                    .starts_with("This scheduled update changed.")
            );
            assert!(window.find(format!("{key}-updates-composer")).visible());
            assert_eq!(&*transport.reads.borrow(), &[0, 0]);
            window.click(format!("{key}-updates-submit"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let edits = transport.edits.borrow();
            assert_eq!(edits.len(), 2);
            assert_eq!(edits[0].1, 1);
            assert_eq!(edits[1].1, 2);
            drop(edits);
            assert!(window.try_find(format!("{key}-updates-composer")).is_none());
            assert!(
                window
                    .find(format!("scheduled-content-{id}"))
                    .label()
                    .unwrap()
                    .contains("Final")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_read_only_disables_all_management_actions(cx: &mut TestAppContext) {
        let transport = Transport::new();
        transport.can_write.set(false);
        transport.pages.borrow_mut().push_back(Ok(page(
            vec![post(10, None, ScheduledPostState::Pending)],
            false,
        )));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        let id = Uuid::from_u128(10);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for suffix in ["publish", "edit", "reschedule", "delete"] {
                assert_eq!(
                    window.find(format!("scheduled-{suffix}-{id}")).disabled(),
                    Some(true),
                    "{suffix} is disabled for a read-only item"
                );
            }
            assert!(transport.edits.borrow().is_empty());
            let _ = &view;
            let _ = cx;
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_attachment_is_displayed_with_its_id_while_editing(cx: &mut TestAppContext) {
        let transport = Transport::new();
        let file_id = Uuid::from_u128(700);
        let mut row = post(10, None, ScheduledPostState::Pending);
        row.files = vec![boardcraft_mobile_edit_client::FileEntry::new(
            file_id,
            "photo.png".into(),
            4,
            "image/png".into(),
            Uuid::from_u128(3),
            "2026-12-16T00:00:00Z".into(),
            Some(Uuid::from_u128(10)),
            false,
        )];
        transport
            .pages
            .borrow_mut()
            .push_back(Ok(page(vec![row], false)));
        let (window, view) = visit(cx, transport.clone());
        start(cx, window, &view);
        let id = Uuid::from_u128(10);
        let key = edit_key(id);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let attachment = window.find(format!("scheduled-attachment-{id}"));
            assert!(attachment.label().unwrap().contains("photo.png"));
            assert!(attachment.label().unwrap().contains(&file_id.to_string()));
            window.click(format!("scheduled-edit-{id}"), cx);
            window.render_frame(cx);
            assert!(
                window
                    .find(format!("scheduled-attachment-{id}"))
                    .label()
                    .unwrap()
                    .contains(&file_id.to_string())
            );
            assert_eq!(
                window.find(format!("{key}-updates-attach")).disabled(),
                Some(true),
                "scheduled editing cannot add attachments"
            );
        })
        .unwrap();
    }
}
