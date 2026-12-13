//! Captured source history retained inside the shared item pane.
use crate::session::{self, Session};
use boardcraft_mobile_edit_client::CapturedActivityPage;
use gpui_kit::component::{
    ActiveTheme, Disableable,
    button::Button,
    input::{Input, InputEvent, InputState},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Role,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, TestSupportExt, Window,
    div, px,
};
use uuid::Uuid;

pub(super) struct Activity {
    session: Session,
    board: Uuid,
    item: Uuid,
    search: Entity<InputState>,
    term: String,
    offset: u32,
    page: Option<CapturedActivityPage>,
    loading: bool,
    loaded: bool,
    error: Option<String>,
    generation: u64,
    request: Option<Task<()>>,
    debounce: Option<Task<()>>,
    _search: Subscription,
}

impl Activity {
    pub(super) fn new(
        session: Session,
        board: Uuid,
        item: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Person, change or value"));
        let subscription = cx.subscribe_in(&search, window, |view, _, event, window, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            view.debounce = Some(cx.spawn_in(window, async move |owner, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                let _ = owner.update_in(cx, |view, window, cx| {
                    let term = view.search.read(cx).value().trim().to_owned();
                    if term != view.term {
                        view.term = term;
                        view.page = None;
                        view.offset = 0;
                        view.load(window, cx);
                    }
                });
            }));
        });
        Self {
            session,
            board,
            item,
            search,
            term: String::new(),
            offset: 0,
            page: None,
            loading: false,
            loaded: false,
            error: None,
            generation: 0,
            request: None,
            debounce: None,
            _search: subscription,
        }
    }

    pub(super) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.debounce = None;
        self.term.clear();
        self.offset = 0;
        self.page = None;
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.load(window, cx);
    }

    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loaded {
            self.load(window, cx);
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.request = None;
        self.loading = true;
        self.loaded = true;
        self.error = None;
        if self.term.encode_utf16().count() > 200 || self.offset > 200_000 {
            self.loading = false;
            self.error = Some("Invalid activity page or search.".into());
            cx.notify();
            return;
        }
        let (session, board, item, offset, term) = (
            self.session.clone(),
            self.board,
            self.item,
            self.offset,
            self.term.clone(),
        );
        self.request = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = session::captured_item_activity(&session, board, item, offset, term).await;
            let _ = owner.update_in(cx, |view, _, cx| {
                if view.generation != generation {
                    return;
                }
                view.loading = false;
                view.request = None;
                match result {
                    Ok(page) => view.page = Some(page),
                    Err(error) => view.error = Some(crate::home::reason(&error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for Activity {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let mut body = div()
            .id("item-captured-activity")
            .test_support()
            .role(Role::Region)
            .aria_label("Activity log")
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .py(px(12.))
            .px(px(2.));
        body = body.child(
            div()
                .flex()
                .items_end()
                .gap(px(16.))
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .text_size(px(13.))
                        .child(Label::new("Search activity"))
                        .child(
                            Input::new(&self.search)
                                .id("item-activity-search")
                                .h(px(35.))
                                .text_size(px(13.))
                                .rounded(px(4.))
                                .aria_label("Search activity"),
                        ),
                )
                .when(window.viewport_size().width > px(600.), |toolbar| {
                    toolbar.child(
                        Label::new(self.page.as_ref().map_or(String::new(), |page| {
                            format!("{} changes", page.total_count)
                        }))
                        .text_size(px(12.))
                        .text_color(muted),
                    )
                }),
        );
        if let Some(page) = &self.page {
            if !page.notice.is_empty() {
                body = body.child(
                    Label::new(page.notice.clone())
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(muted)
                        .my(px(16.)),
                );
            }
        }
        if self.loading {
            body = body.child(
                div()
                    .id("item-activity-loading")
                    .test_support()
                    .role(Role::Status)
                    .child(Label::new(if self.page.is_some() {
                        "Refreshing activity…"
                    } else {
                        "Loading captured activity…"
                    })),
            );
        }
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("item-activity-error")
                    .test_support()
                    .role(Role::Alert)
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(Label::new(error.clone()).text_color(cx.theme().danger))
                    .child(
                        Button::new("item-activity-retry")
                            .label("Retry activity")
                            .on_click(cx.listener(|view, _, window, cx| view.load(window, cx))),
                    ),
            );
        }
        if let Some(page) = &self.page {
            if !self.loading && self.error.is_none() && page.entries.is_empty() {
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .text_center()
                        .py(px(65.))
                        .px(px(20.))
                        .child(
                            Label::new(if self.term.is_empty() {
                                "No captured activity for this item"
                            } else {
                                "No matching activity"
                            })
                            .text_size(px(18.))
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .mt(px(26.))
                            .mb(px(8.)),
                        )
                        .child(
                            Label::new(if self.term.is_empty() {
                                "The imported source history may cover only a limited period."
                            } else {
                                "Try another person, change or value."
                            })
                            .my(px(14.))
                            .line_height(px(21.)),
                        ),
                );
            }
            let personal = self.session.user_presentation();
            let mut list = div().id("item-activity-list").role(Role::List);
            for entry in &page.entries {
                let time = entry
                    .occurred_at
                    .as_ref()
                    .map(|raw| {
                        entry
                            .local_date
                            .as_ref()
                            .zip(entry.local_time.as_ref())
                            .and_then(|(date, time)| {
                                crate::item_value::local_timestamp_caption(
                                    date, time, &personal, false,
                                )
                            })
                            .unwrap_or_else(|| raw.clone())
                    })
                    .unwrap_or_else(|| "Time not captured".into());
                let mut value = div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(12.))
                            .justify_between()
                            .child(
                                Label::new(entry.actor_name.clone())
                                    .font_weight(gpui_kit::FontWeight::BOLD),
                            )
                            .child(Label::new(time).text_size(px(12.)).text_color(muted)),
                    )
                    .child(Label::new(entry.description.clone()).my(px(7.)));
                if !entry.previous_value.is_empty() || !entry.current_value.is_empty() {
                    value = value.child(
                        div()
                            .id("item-activity-values")
                            .role(Role::Group)
                            .aria_label("Value change")
                            .flex()
                            .items_start()
                            .gap(px(10.))
                            .text_size(px(13.))
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(gpui_kit::relative(0.46))
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(4.))
                                    .bg(cx.theme().muted)
                                    .child(Label::new(if entry.previous_value.is_empty() {
                                        "Empty".into()
                                    } else {
                                        entry.previous_value.clone()
                                    })),
                            )
                            .child(Label::new("→").pt(px(5.)))
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(gpui_kit::relative(0.46))
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(4.))
                                    .bg(cx.theme().muted)
                                    .child(Label::new(if entry.current_value.is_empty() {
                                        "Empty".into()
                                    } else {
                                        entry.current_value.clone()
                                    })),
                            ),
                    );
                }
                list = list.child(
                    div()
                        .id(SharedString::from(format!(
                            "item-captured-activity-{}",
                            entry.id
                        )))
                        .test_support()
                        .role(Role::ListItem)
                        .flex()
                        .gap(px(12.))
                        .py(px(20.))
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .size(px(30.))
                                .flex_shrink_0()
                                .rounded_full()
                                // The reference activity avatar uses this product
                                // color in both themes, independently of selection.
                                .bg(gpui_kit::rgb(0x675cd0))
                                .text_color(gpui_kit::rgb(0xffffff))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(14.))
                                .child(
                                    entry
                                        .actor_name
                                        .chars()
                                        .next()
                                        .map(|ch| ch.to_uppercase().to_string())
                                        .unwrap_or_default(),
                                ),
                        )
                        .child(value),
                );
            }
            body = body.child(list);
            if self.offset > 0 || page.has_more {
                let newer = self.offset.saturating_sub(50);
                let older = self.offset.saturating_add(50);
                body = body.child(
                    div()
                        .id("item-activity-pages")
                        .role(Role::Navigation)
                        .aria_label("Activity pages")
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .pt(px(18.))
                        .text_size(px(12.))
                        .child(
                            Button::new("item-activity-newer")
                                .label("Newer changes")
                                .disabled(self.loading || self.offset == 0)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.offset = newer;
                                    view.load(window, cx);
                                })),
                        )
                        .child(Label::new(format!(
                            "{}–{} of {}",
                            (self.offset + 1).min(page.total_count),
                            (self.offset + page.entries.len() as u32).min(page.total_count),
                            page.total_count
                        )))
                        .child(
                            Button::new("item-activity-older")
                                .label("Older changes")
                                .disabled(self.loading || !page.has_more)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.offset = older;
                                    view.load(window, cx);
                                })),
                        ),
                );
            }
        }
        body
    }
}
