//! One activity-log surface for sheets, full pages and touch presentations.
use boardcraft_mobile_edit_client::ActivityEntry;
use gpui_kit::{
    App, Entity, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Window,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::Button,
        input::{Input, InputState},
        label::Label,
    },
    div,
};
use std::rc::Rc;

pub(crate) const PAGE_SIZE: usize = 50;
type PageChange = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

enum ActivityRead {
    Loading,
    Failed(SharedString),
    Ready(Vec<ActivityEntry>),
}

#[derive(IntoElement)]
pub struct ActivityContent {
    search: Entity<InputState>,
    title: Option<SharedString>,
    read: ActivityRead,
    offset: usize,
    page: Option<PageChange>,
    retry: Option<Button>,
    disabled: bool,
    touch: bool,
    board: bool,
    has_more: bool,
}

impl ActivityContent {
    pub fn new(search: &Entity<InputState>) -> Self {
        Self {
            search: search.clone(),
            title: None,
            read: ActivityRead::Loading,
            offset: 0,
            page: None,
            retry: None,
            disabled: false,
            touch: false,
            board: false,
            has_more: false,
        }
    }

    /// The host has older entries than the loaded window. The board log reads
    /// its next page when the reader asks for it, so the list is never capped
    /// by the first read.
    pub fn has_more(mut self, has_more: bool) -> Self {
        self.has_more = has_more;
        self
    }

    pub fn board(mut self, board: bool) -> Self {
        self.board = board;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn entries(mut self, entries: Vec<ActivityEntry>) -> Self {
        self.read = ActivityRead::Ready(entries);
        self
    }

    pub fn error(mut self, error: impl Into<SharedString>, retry: Button) -> Self {
        self.read = ActivityRead::Failed(error.into());
        self.retry = Some(retry);
        self
    }

    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = offset;
        self
    }

    pub fn on_page(mut self, listener: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.page = Some(Rc::new(listener));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn touch(mut self, touch: bool) -> Self {
        self.touch = touch;
        self
    }
}

impl RenderOnce for ActivityContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let input = Input::new(&self.search)
            .id("activity-search")
            .aria_label("Search activity")
            .disabled(self.disabled);
        let mut body = div()
            .id("activity-log")
            .role(Role::Region)
            .aria_label("Activity Log")
            .flex()
            .flex_col()
            .gap_3()
            .py_3()
            .child(Label::new("Activity Log").text_lg());
        if let Some(title) = self.title {
            body = body.child(Label::new(title));
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Label::new("Search activity").text_sm())
                .child(if self.touch { input.large() } else { input }),
        );
        let entries = match self.read {
            ActivityRead::Loading => {
                return body.child(
                    div()
                        .id("activity-loading")
                        .role(Role::Status)
                        .child(Label::new("Loading captured activity…")),
                );
            }
            ActivityRead::Failed(message) => {
                body = body.child(
                    div()
                        .id("activity-error")
                        .role(Role::Alert)
                        .child(Label::new(message)),
                );
                if let Some(retry) = self.retry {
                    let retry = retry.label("Retry activity").disabled(self.disabled);
                    body = body.child(if self.touch { retry.large() } else { retry });
                }
                return body;
            }
            ActivityRead::Ready(entries) => entries,
        };
        let query = self.search.read(cx).value().trim().to_lowercase();
        let filtered: Vec<_> = entries
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || [&entry.actor_name, &entry.field, &entry.before, &entry.after]
                        .into_iter()
                        .any(|value| value.to_lowercase().contains(&query))
            })
            .collect();
        let count = filtered.len();
        body = body.child(
            Label::new(format!("{count} changes"))
                .text_sm()
                .text_color(cx.theme().muted_foreground),
        );
        if count == 0 {
            return body
                .child(Label::new(if query.is_empty() {
                    if self.board {
                        "No captured activity on this board"
                    } else {
                        "No captured activity for this item"
                    }
                } else {
                    "No matching activity"
                }))
                .child(
                    Label::new(if query.is_empty() {
                        if self.board {
                            "Board changes appear here after an item is edited."
                        } else {
                            "The imported source history may cover only a limited period."
                        }
                    } else {
                        "Try another person, change or value."
                    })
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
                );
        }
        let offset = self.offset.min((count - 1) / PAGE_SIZE * PAGE_SIZE);
        let mut list = div()
            .id("activity-entries")
            .role(Role::List)
            .flex()
            .flex_col();
        for entry in filtered.into_iter().skip(offset).take(PAGE_SIZE) {
            list = list.child(activity_entry(entry, cx));
        }
        body = body.child(list);
        if count > PAGE_SIZE || (self.has_more && count > 0) {
            let end = (offset + PAGE_SIZE).min(count);
            let page_button = |id, label, next, disabled| {
                let listener = self.page.clone();
                let button = Button::new(id)
                    .label(label)
                    .disabled(self.disabled || disabled || listener.is_none())
                    .on_click(move |_, window, cx| {
                        if let Some(listener) = &listener {
                            listener(&next, window, cx);
                        }
                    });
                if self.touch {
                    button.large()
                } else {
                    button.small()
                }
            };
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(page_button(
                        "activity-newer",
                        "Newer changes",
                        offset.saturating_sub(PAGE_SIZE),
                        offset == 0,
                    ))
                    .child(Label::new(if self.has_more && end == count {
                        format!("{}–{end}", offset + 1)
                    } else {
                        format!("{}–{end} of {count}", offset + 1)
                    }))
                    .child(page_button(
                        "activity-older",
                        "Older changes",
                        end,
                        end == count && !self.has_more,
                    )),
            );
        }
        body
    }
}

fn activity_entry(entry: &ActivityEntry, cx: &App) -> impl IntoElement {
    let value = |value: &str| {
        Label::new(if value.is_empty() { "Empty" } else { value }.to_owned())
            .bg(cx.theme().muted)
            .px_2()
            .py_1()
            .min_w_0()
    };
    let time = entry
        .occurred_at
        .strip_suffix('Z')
        .map(|iso| format!("{} UTC", iso.replace('T', " ")))
        .unwrap_or_else(|| entry.occurred_at.clone());
    div()
        .id(SharedString::from(format!("activity-{}", entry.id)))
        .role(Role::ListItem)
        .flex()
        .gap_3()
        .py_4()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .size_8()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(cx.theme().accent)
                .text_color(cx.theme().accent_foreground)
                .child(
                    entry
                        .actor_name
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_default(),
                ),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(Label::new(entry.actor_name.clone()))
                        .child(
                            Label::new(time)
                                .text_sm()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(Label::new(format!("Changed {}", entry.field)).id("activity-change"))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap_2()
                        .child(value(&entry.before).id("previous-value"))
                        .child("→")
                        .child(value(&entry.after).id("new-value")),
                ),
        )
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::test::TestQueryExt;
    use gpui_kit::{
        AppContext, Context, InputEvent as NativeInputEvent, Render, ScrollDelta, ScrollEvent,
        ScrollSource, Subscription, TestAppContext, TouchPhase, WindowOptions,
        component::input::InputEvent, point, px, test::TestWindowExt,
    };
    use uuid::Uuid;

    struct Log {
        search: Entity<InputState>,
        entries: Vec<ActivityEntry>,
        offset: usize,
        scroll: gpui_kit::ScrollHandle,
        _search: Subscription,
    }

    impl Render for Log {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("activity-test-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    ActivityContent::new(&self.search)
                        .touch(true)
                        .entries(self.entries.clone())
                        .offset(self.offset)
                        .on_page(cx.listener(|log, offset: &usize, _, cx| {
                            log.offset = *offset;
                            log.scroll.set_offset(Default::default());
                            cx.notify();
                        })),
                )
        }
    }

    #[gpui_kit::test]
    fn shared_activity_shows_status_changes_and_filters_pages_with_touch_controls(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (window, log) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let search = cx.new(|cx| InputState::new(window, cx));
                    let events = cx.subscribe(&search, |log: &mut Log, _, event, cx| {
                        if matches!(event, InputEvent::Change) {
                            log.offset = 0;
                            cx.notify();
                        }
                    });
                    let entries = (1..=51)
                        .rev()
                        .map(|revision| ActivityEntry {
                            id: Uuid::from_u128(revision as u128),
                            board_id: Uuid::from_u128(8),
                            item_id: Uuid::from_u128(42),
                            actor_id: Uuid::from_u128(9),
                            actor_name: if revision == 51 { "Casey" } else { "Jess" }.into(),
                            occurred_at: "2026-11-28T11:00:00Z".into(),
                            field: if revision >= 50 { "Status" } else { "name" }.into(),
                            before: if revision == 51 {
                                "Working on it"
                            } else {
                                "Review"
                            }
                            .into(),
                            after: if revision == 51 { "" } else { "Ready" }.into(),
                            revision: if revision == 50 { 51 } else { revision },
                        })
                        .collect();
                    Log {
                        search,
                        entries,
                        offset: 0,
                        scroll: gpui_kit::ScrollHandle::new(),
                        _search: events,
                    }
                })
            })
            .unwrap()
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window
                    .within("activity-00000000-0000-0000-0000-000000000033")
                    .find("previous-value")
                    .value(),
                Some("Working on it")
            );
            assert_eq!(
                window
                    .within("activity-00000000-0000-0000-0000-000000000033")
                    .find("activity-change")
                    .value(),
                Some("Changed Status")
            );
            assert_eq!(
                window
                    .within("activity-00000000-0000-0000-0000-000000000033")
                    .find("new-value")
                    .value(),
                Some("Empty")
            );
            assert_eq!(
                window
                    .within("activity-00000000-0000-0000-0000-000000000032")
                    .find("activity-change")
                    .value(),
                Some("Changed Status")
            );
            window.dispatch_event(
                ScrollEvent {
                    position: point(px(200.), px(200.)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-10000.))),
                    modifiers: Default::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
            window.click("activity-older", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(log.read(cx).offset, 50);
            assert!(
                window
                    .within("activity-00000000-0000-0000-0000-000000000001")
                    .try_find("previous-value")
                    .is_some()
            );
            assert!(
                !window
                    .elements()
                    .iter()
                    .any(|element| element.value() == Some("Casey"))
            );
            window.click("activity-search", cx);
            window.input("casey", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(log.read(cx).offset, 0);
            assert!(
                window
                    .within("activity-00000000-0000-0000-0000-000000000033")
                    .try_find("previous-value")
                    .is_some()
            );
            assert!(
                !window
                    .elements()
                    .iter()
                    .any(|element| element.value() == Some("Jess"))
            );
            assert!(window.try_find("activity-older").is_none());
        })
        .unwrap();
    }
}
