//! The retained Quick Search screen shown from mobile Home.

use std::{rc::Rc, time::Duration};

use boardcraft_mobile_edit_client::{EditError, QuickSearchKind, QuickSearchRow, ThemePalette};
use gpui_kit::{
    App, AppContext, Context, Entity, EventEmitter, Focusable, FontWeight, InteractiveElement,
    IntoElement, ListSizingBehavior, ParentElement, Pixels, Render, Role, SharedString, Size,
    StatefulInteractiveElement, Styled, Subscription, Task, TestSupportExt, TextInputAction,
    Window,
    assets::IconName,
    component::{
        Disableable, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        spinner::Spinner,
        v_virtual_list,
    },
    div, px, size,
};

use crate::{home::Palette, workspace::WorkspaceTransport};

const DEBOUNCE: Duration = Duration::from_millis(250);
const MAXIMUM_QUERY_LENGTH: usize = 240;
const PLACEHOLDER: &str = "Find boards, items or workspaces";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum QuickSearchEvent {
    Back,
    Open(QuickSearchRow),
    Everything(String),
    SessionRejected,
}

pub(crate) struct QuickSearch {
    input: Entity<InputState>,
    _input_events: Subscription,
    services: Option<Rc<dyn WorkspaceTransport>>,
    palette: Option<Palette>,
    scroll: VirtualListScrollHandle,
    request: Option<Task<()>>,
    bottom_inset: gpui_kit::Pixels,
    generation: u64,
    recents: Vec<String>,
    rows: Vec<QuickSearchRow>,
    loaded: bool,
    has_more: bool,
    retry: bool,
    status: SharedString,
}

impl EventEmitter<QuickSearchEvent> for QuickSearch {}

impl QuickSearch {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(PLACEHOLDER)
                .input_action(TextInputAction::Search)
                .validate(|value, _| value.encode_utf16().count() <= MAXIMUM_QUERY_LENGTH)
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if this.services.is_some() {
                match event {
                    InputEvent::Change => this.load(false, true, cx),
                    InputEvent::PressEnter { .. } => {
                        this.blur(window, cx);
                        this.load(false, false, cx);
                    }
                    _ => {}
                }
            }
        });
        Self {
            input,
            _input_events: events,
            services: None,
            palette: None,
            scroll: VirtualListScrollHandle::new(),
            request: None,
            bottom_inset: px(0.),
            generation: 0,
            recents: Vec::new(),
            rows: Vec::new(),
            loaded: false,
            has_more: false,
            retry: false,
            status: SharedString::default(),
        }
    }

    pub(crate) fn set_theme(&mut self, theme: &ThemePalette, cx: &mut Context<Self>) {
        self.palette = Some(Palette::from_server_screen(theme));
        cx.notify();
    }

    pub(crate) fn set_bottom_inset(&mut self, inset: gpui_kit::Pixels, cx: &mut Context<Self>) {
        self.bottom_inset = inset;
        cx.notify();
    }

    pub(crate) fn activate(
        &mut self,
        services: Rc<dyn WorkspaceTransport>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.services = Some(services);
        if !self.loaded && self.request.is_none() {
            self.load(false, false, cx);
        }
    }

    pub(crate) fn deactivate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.services = None;
        self.cancel_request();
        self.blur(window, cx);
        cx.notify();
    }

    pub(crate) fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub(crate) fn retry(&mut self, cx: &mut Context<Self>) {
        self.load(false, false, cx);
    }

    fn blur(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).focus_handle(cx).is_focused(window) {
            window.blur(cx);
        }
    }

    fn cancel_request(&mut self) {
        self.generation += 1;
        self.request = None;
    }

    fn clear_results(&mut self) {
        self.recents.clear();
        self.rows.clear();
        self.loaded = false;
        self.has_more = false;
        self.scroll.set_offset(Default::default());
    }

    fn load(&mut self, append: bool, debounce: bool, cx: &mut Context<Self>) {
        let Some(services) = self.services.clone() else {
            return;
        };
        self.cancel_request();
        let generation = self.generation;
        self.retry = false;
        self.status = SharedString::default();
        if !append {
            self.clear_results();
        }
        let offset = self.rows.len();
        let query = self.query(cx);
        let is_blank = query.trim().is_empty();
        self.request = Some(cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor().timer(DEBOUNCE).await;
            }
            let page = services.quick_search(query, offset).await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.request = None;
                match page {
                    Ok(page) => {
                        this.recents.extend(page.recents);
                        this.rows.extend(page.rows);
                        this.has_more = page.has_more;
                        this.loaded = true;
                        this.status = if is_blank {
                            if this.recents.is_empty() && this.rows.is_empty() {
                                "Search across your workspaces to get started.".into()
                            } else {
                                "Recent searches and recently visited".into()
                            }
                        } else if page.total == 0 {
                            "No matches. Try another name or Search Everything.".into()
                        } else {
                            format!(
                                "{} matches · {} shown",
                                count_label(page.total),
                                count_label(this.rows.len()),
                            )
                            .into()
                        };
                    }
                    Err(EditError::SessionRejected) => cx.emit(QuickSearchEvent::SessionRejected),
                    Err(error) => {
                        this.status = match error {
                            EditError::Transport => {
                                "Cannot reach Boardcraft. Your search is kept. Reconnect and tap Retry."
                            }
                            EditError::InvalidDraft => {
                                "Search supports up to 240 characters without control characters."
                            }
                            EditError::HostFault => "Boardcraft could not complete this action. Retry.",
                            _ => crate::home::reason(&error),
                        }
                        .into();
                        this.retry = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_recent(&mut self, recent: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.query(cx) != recent {
            self.input.update(cx, |input, cx| {
                input.set_value(recent.to_owned(), window, cx);
            });
            self.load(false, true, cx);
        }
    }

    fn render_header(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let clear = Button::new("mobile-search-clear")
            .ghost()
            .accessibility_label("Clear search")
            .size(px(32.))
            .text_color(p.secondary)
            .tab_stop(false)
            .child(Icon::new(IconName::Close).with_size(px(20.)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
            }));
        let input = Input::new(&self.input)
            .id("mobile-search-input")
            .role(Role::SearchInput)
            .aria_label("Search Boardcraft boards, items and workspaces")
            .appearance(false)
            .prefix(
                Icon::new(IconName::Search)
                    .with_size(px(20.))
                    .text_color(p.secondary),
            )
            .pl(px(20.))
            .pr(px(8.))
            .rounded(px(18.))
            .bg(p.surface)
            .text_color(p.foreground)
            .text_size(px(15.));
        let input = if self.query(cx).is_empty() {
            input
        } else {
            input.suffix(clear)
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(64.))
            .flex_shrink_0()
            .pl(px(4.))
            .pr(px(16.))
            .child(
                Button::new("mobile-search-back")
                    .ghost()
                    .accessibility_label("Go back")
                    .size(px(48.))
                    .text_color(p.foreground)
                    .child(Icon::new(IconName::ArrowLeft).with_size(px(24.)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.blur(window, cx);
                        cx.emit(QuickSearchEvent::Back);
                    })),
            )
            .child(div().flex_1().min_w_0().child(Styled::h(input, px(48.))))
    }

    fn render_recent(&self, recent: &str, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let query = recent.to_owned();
        Button::new(SharedString::from(format!("mobile-search-recent-{recent}")))
            .ghost()
            .accessibility_label(recent.to_owned())
            .w_full()
            .min_h(px(48.))
            .h_auto()
            .px(px(0.))
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(4.))
                    .child(
                        div().w(px(28.)).flex_shrink_0().child(
                            Icon::new(IconName::Clock)
                                .with_size(px(14.))
                                .text_color(p.secondary),
                        ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(17.))
                            .text_color(p.foreground)
                            .whitespace_normal()
                            .line_clamp(2)
                            .child(recent.to_owned()),
                    ),
            )
            .on_click(
                cx.listener(move |this, _, window, cx| this.select_recent(&query, window, cx)),
            )
    }

    fn render_row(&self, row: &QuickSearchRow, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let (kind, symbol) = match row.kind {
            QuickSearchKind::Board => ("BOARD", "▤"),
            QuickSearchKind::Item => ("ITEM", "○"),
            QuickSearchKind::Workspace => ("WORKSPACE", "▦"),
        };
        let destination = row.clone();
        Button::new(SharedString::from(format!("{kind}-{}", row.id)))
            .ghost()
            .accessibility_label(row.title.clone())
            .w_full()
            .h(px(100.))
            .px(px(0.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .size_full()
                    .border_b_1()
                    .border_color(p.surface)
                    .gap(px(12.))
                    .px(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(56.))
                            .flex_shrink_0()
                            .rounded(px(12.))
                            .bg(p.surface)
                            .text_size(px(26.))
                            .text_color(p.accent)
                            .child(symbol),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .py(px(6.))
                            .child(div().text_size(px(10.)).text_color(p.accent).child(kind))
                            .child(
                                div()
                                    .whitespace_normal()
                                    .line_clamp(2)
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.foreground)
                                    .child(row.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(p.secondary)
                                    .child(row.subtitle.clone()),
                            ),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.blur(window, cx);
                cx.emit(QuickSearchEvent::Open(destination.clone()));
            }))
    }

    fn render_footer(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .px(px(12.))
            .pb(px(8.) + self.bottom_inset)
            .children(self.retry.then(|| {
                footer_button("mobile-search-retry", "Retry", p)
                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx)))
            }))
            .children(self.has_more.then(|| {
                footer_button("mobile-search-more", "Load more", p)
                    .disabled(self.request.is_some())
                    .opacity(if self.request.is_some() { 0.55 } else { 1.0 })
                    .on_click(cx.listener(|this, _, _, cx| this.load(true, false, cx)))
            }))
            .child(
                footer_button(
                    "mobile-search-everything",
                    "Search Everything · filters and previews",
                    p,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.blur(window, cx);
                    cx.emit(QuickSearchEvent::Everything(this.query(cx)));
                })),
            )
    }
}

impl Render for QuickSearch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette.unwrap_or_else(|| Palette::from_theme(cx));
        let loading = self.request.is_some();
        let status_label = if loading {
            SharedString::from("Searching Boardcraft")
        } else {
            self.status.clone()
        };
        let width = window.viewport_size().width;
        let mut sizes: Vec<Size<Pixels>> = Vec::with_capacity(self.recents.len() + self.rows.len());
        for recent in &self.recents {
            sizes.push(size(px(0.), recent_height(recent, width, window)));
        }
        for _ in &self.rows {
            sizes.push(size(px(0.), px(100.)));
        }
        let sizes = Rc::new(sizes);
        let results = v_virtual_list(
            cx.entity(),
            "mobile-search-results-list",
            sizes,
            move |this, visible, _window, cx| {
                visible
                    .map(|index| {
                        if index < this.recents.len() {
                            this.render_recent(&this.recents[index], p, cx)
                                .into_any_element()
                        } else {
                            let row = &this.rows[index - this.recents.len()];
                            this.render_row(row, p, cx).into_any_element()
                        }
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        div()
            .id("mobile-search")
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(p.background)
            .child(self.render_header(p, cx))
            .child(
                div()
                    .id("mobile-search-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(status_label)
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(4.))
                    .min_h(px(24.))
                    .text_size(px(13.))
                    .text_color(p.secondary)
                    .children(loading.then(|| Spinner::new().with_size(px(24.)).color(p.accent)))
                    .child(self.status.clone()),
            )
            .child(
                div()
                    .id("mobile-search-results")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(results),
            )
            .child(self.render_footer(p, cx))
    }
}

/// The recent-search Button uses the Medium Button line height (1.25 × 17px = 21px),
/// 4px of vertical padding inside its row and a 48px minimum height.
fn recent_height(text: &str, width: Pixels, window: &Window) -> Pixels {
    let text_width = (width - px(72.)).max(px(1.));
    let lines = wrapped_line_count(window, text, px(17.), FontWeight::NORMAL, 2, text_width);
    px(48.).max(px(lines as f32 * 21. + 8.))
}

fn wrapped_line_count(
    window: &Window,
    text: &str,
    font_size: Pixels,
    weight: FontWeight,
    clamp: usize,
    width: Pixels,
) -> usize {
    if text.is_empty() {
        return 1;
    }
    let mut style = window.text_style().clone();
    style.font_size = font_size.into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            font_size,
            &[run],
            Some(width),
            Some(clamp),
        )
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.wrap_boundaries.len() + 1)
                .sum::<usize>()
                .max(1)
        })
        .unwrap_or(1)
}

fn footer_button(id: &'static str, label: &'static str, p: Palette) -> Button {
    Button::new(id)
        .ghost()
        .label(label)
        .my(px(3.))
        .h(px(48.))
        .rounded(px(12.))
        .bg(p.surface)
        .text_color(p.accent)
}

fn count_label(count: usize) -> String {
    let mut digits = count.to_string();
    let mut separator = digits.len();
    while separator > 3 {
        separator -= 3;
        digits.insert(separator, ',');
    }
    digits
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use std::{cell::RefCell, rc::Rc, time::Duration};

    use boardcraft_mobile_edit_client::{
        BoardRecord, DirectoryUser, EditError, NotificationInbox, QuickSearchKind, QuickSearchPage,
        QuickSearchRow,
    };
    use gpui_kit::{
        AppContext, Bounds, TestAppContext, WindowBounds, WindowOptions, px, size,
        test::TestWindowExt,
    };
    use uuid::Uuid;

    use super::{QuickSearch, QuickSearchEvent};
    use crate::{
        NotificationAction,
        workspace::{WorkspaceFuture, WorkspaceTransport},
    };

    #[derive(Default)]
    struct Services {
        calls: RefCell<Vec<(String, usize)>>,
    }

    impl WorkspaceTransport for Services {
        fn quick_search(&self, query: String, offset: usize) -> WorkspaceFuture<QuickSearchPage> {
            let failed = query == "Review" && self.calls.borrow().len() == 1;
            self.calls.borrow_mut().push((query.clone(), offset));
            Box::pin(async move {
                if query.is_empty() {
                    return Ok(QuickSearchPage {
                        recents: vec!["Review".into()],
                        ..QuickSearchPage::default()
                    });
                }
                if failed {
                    return Err(EditError::Transport);
                }
                Ok(QuickSearchPage {
                    rows: vec![QuickSearchRow {
                        kind: QuickSearchKind::Board,
                        id: Uuid::from_u128(offset as u128 + 1),
                        board_id: None,
                        title: query,
                        subtitle: "Workspace".into(),
                    }],
                    recents: Vec::new(),
                    total: 2,
                    has_more: offset == 0,
                })
            })
        }

        fn list_boards(&self) -> WorkspaceFuture<Vec<BoardRecord>> {
            unimplemented!()
        }

        fn notifications(&self) -> WorkspaceFuture<NotificationInbox> {
            unimplemented!()
        }

        fn notification_action(&self, _: NotificationAction) -> WorkspaceFuture<()> {
            unimplemented!()
        }

        fn mark_seen(&self, _: Vec<Uuid>) -> WorkspaceFuture<()> {
            unimplemented!()
        }

        fn people(&self, _: String) -> WorkspaceFuture<Vec<DirectoryUser>> {
            unimplemented!()
        }

        fn board_link(&self, _: Uuid) -> String {
            unimplemented!()
        }
    }

    #[gpui_kit::test]
    fn quick_search_replays_recents_retries_pages_and_submits_on_enter(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let services = Rc::new(Services::default());
        let events = Rc::new(RefCell::new(Vec::new()));
        let (handle, search, _events) = cx.update(|cx| {
            let (handle, search) = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(420.), px(760.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        let mut search = QuickSearch::new(window, cx);
                        search.activate(services.clone(), window, cx);
                        search
                    })
                },
            )
            .unwrap();
            let captured = events.clone();
            let subscription = cx.subscribe(&search, move |_, event: &QuickSearchEvent, _| {
                captured.borrow_mut().push(event.clone());
            });
            (handle, search, subscription)
        });

        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_ne!(w.find("mobile-search-input").focused(), Some(true));
            assert_eq!(
                w.find("mobile-search-status").label(),
                Some("Recent searches and recently visited")
            );
            w.click("mobile-search-recent-Review", cx);
            assert_eq!(w.find("mobile-search-input").value(), Some("Review"));
            assert_eq!(
                w.find("mobile-search-status").label(),
                Some("Searching Boardcraft")
            );
        })
        .unwrap();

        cx.run_until_parked();
        cx.background_executor
            .advance_clock(Duration::from_millis(249));
        cx.run_until_parked();
        assert_eq!(&*services.calls.borrow(), &[(String::new(), 0)]);
        cx.background_executor
            .advance_clock(Duration::from_millis(1));
        cx.run_until_parked();

        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("mobile-search-status").label(),
                Some("Cannot reach Boardcraft. Your search is kept. Reconnect and tap Retry.")
            );
            w.click("mobile-search-retry", cx);
        })
        .unwrap();

        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("mobile-search-status").label(),
                Some("2 matches · 1 shown")
            );
            w.click("mobile-search-more", cx);
        })
        .unwrap();

        cx.run_until_parked();
        assert_eq!(services.calls.borrow().last(), Some(&("Review".into(), 1)));
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("mobile-search-status").label(),
                Some("2 matches · 2 shown")
            );
            assert!(w.try_find("mobile-search-more").is_none());
            w.click("mobile-search-input", cx);
            w.press("end", cx);
            w.input("s", cx);
            assert_eq!(w.find("mobile-search-input").focused(), Some(true));
            w.press("enter", cx);
        })
        .unwrap();

        cx.run_until_parked();
        assert_eq!(services.calls.borrow().last(), Some(&("Reviews".into(), 0)));
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_ne!(w.find("mobile-search-input").focused(), Some(true));
        })
        .unwrap();
        cx.background_executor
            .advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        assert_eq!(
            &*services.calls.borrow(),
            &[
                (String::new(), 0),
                ("Review".into(), 0),
                ("Review".into(), 0),
                ("Review".into(), 1),
                ("Reviews".into(), 0),
            ]
        );

        cx.update_window(handle, |_, w, cx| {
            search.update(cx, |search, cx| {
                search.deactivate(w, cx);
                search.activate(services.clone(), w, cx);
            });
            w.render_frame(cx);
            assert_eq!(w.find("mobile-search-input").value(), Some("Reviews"));
            assert_eq!(
                w.find("mobile-search-status").label(),
                Some("2 matches · 1 shown")
            );
            w.click(format!("BOARD-{}", Uuid::from_u128(1)), cx);
            w.click("mobile-search-everything", cx);
            w.click("mobile-search-back", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(services.calls.borrow().len(), 5);
        assert!(matches!(
            events.borrow().as_slice(),
            [QuickSearchEvent::Open(row), QuickSearchEvent::Everything(query), QuickSearchEvent::Back]
                if row.id == Uuid::from_u128(1) && query == "Reviews"
        ));
    }
}
