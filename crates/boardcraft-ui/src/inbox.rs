//! Notification inbox presentation shared by every shell.
//!
//! The desktop workspace inbox and the mobile application's Notifications page are one
//! screen: the same rows, actions and loaded state, laid out by presentation.
//! Mobile owns a filter, a loaded-row search and a swipe tray; the transport,
//! mark-seen and row data stay with the workspace.
use crate::home::Palette;
use boardcraft_client::{InboxNotification, UserDateFormat, UserPresentation, UserTimeFormat};
use gpui_kit::{
    AnyElement, App, Bounds, Context, DispatchPhase, Entity, FontWeight, HighlightStyle, Hsla,
    InteractiveElement, IntoElement, ListSizingBehavior, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, RenderOnce, Role, ScrollDelta, ScrollEvent,
    ScrollSource, SharedString, Size, StatefulInteractiveElement, Styled, StyledText,
    TestSupportExt, TouchPhase, Window,
    assets::IconName,
    base::ElementExt,
    canvas,
    component::{
        Disableable, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        switch::Switch,
        v_virtual_list,
    },
    div, px, rgb, size,
};
use std::cell::RefCell;
use std::collections::HashMap;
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

/// The four inbox filters. The read returns every loaded row, so the app
/// narrows the loaded page exactly as the application narrows its loaded depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationFilter {
    All,
    Unread,
    Mentions,
    Assignments,
}

impl NotificationFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Unread, Self::Mentions, Self::Assignments];

    /// Chip label presented for this notification filter.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Unread => "Unread",
            Self::Mentions => "I was mentioned",
            Self::Assignments => "Assigned to me",
        }
    }

    /// Filter local notifications by their server-provided kind and read state.
    pub fn matches(self, row: &InboxNotification) -> bool {
        match self {
            Self::All => true,
            Self::Unread => row.read_at.is_none(),
            Self::Mentions => row.kind.eq_ignore_ascii_case("mention"),
            Self::Assignments => row.kind.eq_ignore_ascii_case("assignment"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DontMissAction {
    Open(Uuid),
    Select(Uuid),
    Read(Uuid),
    Undo,
    Refresh,
    Close,
}

#[derive(Default)]
struct DontMissPosition {
    drag: Option<(f32, f32)>,
    horizontal: bool,
}

impl DontMissPosition {
    fn start(&mut self) {
        self.horizontal = false;
        self.drag = Some((0., 0.));
    }

    fn advance(&mut self, x: f32, y: f32) {
        let Some((dx, dy)) = &mut self.drag else {
            return;
        };
        *dx += x;
        *dy += y;
        if !self.horizontal && dx.abs().max(dy.abs()) >= 12. {
            if dy.abs() >= dx.abs() {
                self.drag = None;
            } else if dx.abs() >= dy.abs() * 1.5 {
                self.horizontal = true;
            }
        }
    }

    fn finish(&mut self) -> isize {
        let horizontal = std::mem::take(&mut self.horizontal);
        match self.drag.take() {
            Some((dx, dy)) if horizontal && dx.abs() >= 48. && dx.abs() >= dy.abs() * 1.5 => {
                if dx < 0. { 1 } else { -1 }
            }
            _ => 0,
        }
    }
}

type DontMissHandler = Rc<dyn Fn(DontMissAction, &mut Window, &mut App)>;

#[derive(IntoElement)]
struct DontMissPager {
    roots: Vec<Uuid>,
    index: usize,
    card: AnyElement,
    read: Button,
    pending: bool,
    on_action: DontMissHandler,
}

impl RenderOnce for DontMissPager {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state =
            window.use_keyed_state("dont-miss-position", cx, |_, _| DontMissPosition::default());
        let Self {
            roots,
            index,
            card,
            read,
            pending,
            on_action,
        } = self;
        let mut footer = div().flex().items_center().justify_center().gap_2();
        for (key, label, direction) in [
            ("dont-miss-previous", "Previous conversation", -1isize),
            ("dont-miss-next", "Next conversation", 1isize),
        ] {
            if direction == 1 {
                footer = footer.child(format!("{} / {}", index + 1, roots.len()));
            }
            let target = index
                .checked_add_signed(direction)
                .and_then(|next| roots.get(next))
                .copied();
            let select = on_action.clone();
            footer = footer.child(
                Button::new(key)
                    .ghost()
                    .size(px(44.))
                    .label(if direction < 0 { "‹" } else { "›" })
                    .accessibility_label(label)
                    .disabled(pending || target.is_none())
                    .on_click(move |_, window, cx| {
                        if let Some(root) = target {
                            select(DontMissAction::Select(root), window, cx)
                        }
                    }),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px_4()
            .pb_3()
            .child(
                div()
                    .id("dont-miss-conversation")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .on_scroll(move |event, window, cx| {
                        if pending || event.source != ScrollSource::Touch {
                            return;
                        }
                        let change = state.update(cx, |pos, cx| {
                            match event.touch_phase {
                                TouchPhase::Started => pos.start(),
                                TouchPhase::Moved => {
                                    if let ScrollDelta::Pixels(delta) = event.delta {
                                        pos.advance(f32::from(delta.x), f32::from(delta.y));
                                        if pos.horizontal {
                                            cx.stop_propagation();
                                        }
                                    }
                                }
                                TouchPhase::Cancelled => {
                                    pos.drag = None;
                                    pos.horizontal = false;
                                }
                                TouchPhase::Ended => return pos.finish(),
                            }
                            0
                        });
                        if change != 0
                            && let Some(next) = index
                                .checked_add_signed(change)
                                .and_then(|next| roots.get(next))
                        {
                            on_action(DontMissAction::Select(*next), window, cx);
                        }
                    })
                    .child(card),
            )
            .child(footer)
            .child(read)
    }
}

#[derive(IntoElement)]
struct ConversationPages(Vec<AnyElement>);

impl RenderOnce for ConversationPages {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let depth = window.use_keyed_state("dont-miss-depth", cx, |_, _| 20usize);
        let limit = *depth.read(cx);
        let more = limit < self.0.len();
        let mut list = div().children(self.0.into_iter().take(limit));
        if more {
            list = list.child(
                Button::new("dont-miss-more-conversations")
                    .label("More conversations")
                    .on_click(move |_, _, cx| {
                        depth.update(cx, |limit, cx| {
                            *limit += 20;
                            cx.notify()
                        })
                    }),
            );
        }
        list
    }
}

// Boardcraft orders conversations by their oldest outstanding notice, so a fresh
// reply doesn't move an existing card while the recipient is reading it.
pub(crate) fn conversations(rows: &[InboxNotification]) -> Vec<(Uuid, Vec<&InboxNotification>)> {
    let mut threads = std::collections::BTreeMap::<Uuid, Vec<_>>::new();
    for row in rows {
        if let Some(root) = row.dont_miss_root
            && row.read_at.is_none()
        {
            threads.entry(root).or_default().push(row);
        }
    }
    let mut cards: Vec<_> = threads.into_iter().collect();
    for (_, thread) in &mut cards {
        thread.sort_by_cached_key(|row| instant_millis(&row.created_at_iso));
    }
    cards.sort_by_cached_key(|(_, thread)| {
        std::cmp::Reverse(instant_millis(&thread[0].created_at_iso))
    });
    cards
}

#[expect(
    clippy::too_many_arguments,
    reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
)]
pub(crate) fn dont_miss(
    rows: &[InboxNotification],
    touch: bool,
    pending: bool,
    message: String,
    can_undo: bool,
    thread: Option<gpui_kit::Entity<crate::item::ItemScreen>>,
    on_action: impl Fn(DontMissAction, &mut Window, &mut App) + 'static,
    cx: &mut App,
) -> AnyElement {
    let p = Palette::from_theme(cx);
    let cards = conversations(rows);
    let on_action = Rc::new(on_action);
    let button = |id: SharedString, label: &'static str, event: DontMissAction| {
        let run = on_action.clone();
        let button = Button::new(id)
            .label(label)
            .disabled(pending && event != DontMissAction::Close)
            .on_click(move |_, w, cx| run(event, w, cx));
        if touch { button.h(px(48.)) } else { button }
    };
    let mut header = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap_2()
        .px_4()
        .py_3();
    if touch {
        header = header.child(
            button("dont-miss-close".into(), "←", DontMissAction::Close)
                .ghost()
                .accessibility_label("Back from Don't Miss"),
        );
    }
    let title = if pending && cards.is_empty() {
        "Don't Miss".to_owned()
    } else {
        format!("Don't Miss · {} left", cards.len())
    };
    header = header.child(
        div()
            .flex_1()
            .min_w(px(110.))
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .child(title),
    );
    if can_undo {
        header = header.child(
            button(
                "dont-miss-undo".into(),
                if touch { "Undo" } else { "Undo mark as read" },
                DontMissAction::Undo,
            )
            .accessibility_label("Undo mark as read"),
        );
    }
    if touch {
        let refresh = on_action.clone();
        header = header.child(
            Button::new("dont-miss-more")
                .ghost()
                .icon(IconName::Ellipsis)
                .size(px(48.))
                .accessibility_label("Don't Miss actions")
                .dropdown_menu(move |menu, _, _| {
                    let run = refresh.clone();
                    menu.item(
                        PopupMenuItem::new("Refresh")
                            .disabled(pending)
                            .on_click(move |_, w, cx| run(DontMissAction::Refresh, w, cx)),
                    )
                }),
        );
    } else {
        header = header
            .child(button(
                "dont-miss-refresh".into(),
                "Refresh",
                DontMissAction::Refresh,
            ))
            .child(button("dont-miss-close".into(), "Close", DontMissAction::Close).ghost());
    }
    let mut list = div()
        .id("dont-miss-list")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px_4()
        .pb_4();
    if !touch {
        list =
            list.child(div().text_color(p.secondary).mb_3().child(
                "Recent unread mentions and replies to your updates, grouped by conversation.",
            ));
    }
    let has_message = !message.is_empty();
    if has_message {
        list = list.child(
            div()
                .flex()
                .gap_2()
                .items_center()
                .child(div().flex_1().child(message))
                .child(button(
                    "dont-miss-retry".into(),
                    "Retry",
                    DontMissAction::Refresh,
                )),
        );
    } else if cards.is_empty() {
        if pending {
            list = list.child("Loading Don't Miss…");
        } else {
            let mut empty = div()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .py_6()
                .child(IconName::Check)
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .child("All caught up!"),
                )
                .child(
                    div()
                        .text_center()
                        .child("You’ve read all your messages from the last 30 days."),
                );
            if touch {
                empty = empty.child(
                    button("dont-miss-back".into(), "Go back", DontMissAction::Close).primary(),
                );
            }
            list = list.child(empty);
        }
    }
    let mut pages = Vec::new();
    let mut pager = None;
    let roots = cards.iter().map(|(root, _)| *root).collect::<Vec<_>>();
    let selected = thread
        .as_ref()
        .and_then(|view| view.read(cx).dont_miss_root);
    let index = roots
        .iter()
        .position(|id| Some(*id) == selected)
        .unwrap_or(0);
    for (root, notices) in cards {
        if touch && root != roots[index] {
            continue;
        }
        let row = notices[0];
        let open = on_action.clone();
        let mut card = div()
            .id(SharedString::from(format!("dont-miss-{root}")))
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_lg()
            .bg(p.surface);
        let title = div()
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .child(row.item_name.clone());
        card = if touch {
            card.flex_1().min_h_0().child(
                Button::new(SharedString::from(format!("dont-miss-open-{root}")))
                    .ghost()
                    .accessibility_label(format!("Open {}", row.item_name))
                    .justify_start()
                    .h_auto()
                    .p_0()
                    .child(title)
                    .on_click(move |_, w, cx| open(DontMissAction::Open(root), w, cx)),
            )
        } else {
            card.mb_3().child(title)
        };
        card = card.child(
            div()
                .text_sm()
                .truncate()
                .text_color(p.secondary)
                .child(row.board_name.clone()),
        );
        let read = button(
            format!("dont-miss-read-{root}").into(),
            "Mark as read",
            DontMissAction::Read(root),
        );
        if touch {
            card = if let Some(screen) = thread.as_ref().filter(|_| selected == Some(root)) {
                card.child(screen.clone())
            } else {
                card.child("Loading conversation…")
            };
            pager = Some(DontMissPager {
                roots: roots.clone(),
                index,
                card: card.into_any_element(),
                read: read.primary().w_full().h(px(54.)),
                pending,
                on_action: on_action.clone(),
            });
        } else {
            let open = button(
                format!("dont-miss-open-{root}").into(),
                "Open conversation · React or reply",
                DontMissAction::Open(root),
            )
            .ghost();
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(open)
                    .child(read),
            );
            if notices.len() > 100 {
                card=card.child("This conversation has more than 100 unread notices. Further notices remain available after this batch.");
            }
            pages.push(card.into_any_element());
        }
    }
    let mut page = div()
        .id("dont-miss")
        .role(Role::Region)
        .aria_label("Don't Miss")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(p.background)
        .text_color(p.foreground)
        .child(header);
    if let Some(pager) = pager {
        if has_message {
            page = page.child(list.flex_none().max_h(px(100.)).pb_2());
        }
        page = page.child(pager);
    } else {
        page = page.child(list.child(ConversationPages(pages)));
    }
    page.into_any_element()
}

/// Presentation intents that do not touch the transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxEvent {
    Filter(NotificationFilter),
    StartSearch,
    CancelSearch,
    ClearSearch,
    Retry,
    Refresh,
    Settings,
    ToggleUnread,
    LoadMore,
    Close,
    /// The swipe owner changed; the workspace must repaint.
    SwipeChanged,
}

type InboxEventListener = Rc<dyn Fn(&InboxEvent, &mut Window, &mut App)>;

const SWIPE_REVEAL: f32 = 96.;
const SWIPE_THRESHOLD: f32 = 48.;

struct SwipeCandidate {
    id: Uuid,
    origin: Point<Pixels>,
    pointer: Point<Pixels>,
    active: bool,
    start_offset: f32,
}

/// Row geometry and the product's reveal tray. The workspace owns this so a
/// swipe survives a repaint and a stale row cannot keep another row open.
#[derive(Default)]
pub struct InboxSwipe {
    chips: gpui_kit::ScrollHandle,
    chip_drag: Option<(Point<Pixels>, Point<Pixels>, Pixels, bool)>,
    rows: Vec<(Uuid, Bounds<Pixels>)>,
    candidate: Option<SwipeCandidate>,
    revealed: Option<(Uuid, f32)>,
}

impl InboxSwipe {
    /// Rows re-register their prepared bounds on every frame.
    pub fn begin(&mut self) {
        self.rows.clear();
    }

    pub fn register(&mut self, id: Uuid, bounds: Bounds<Pixels>) {
        self.rows.push((id, bounds));
    }

    pub fn offset(&self, id: Uuid) -> f32 {
        self.revealed
            .filter(|(open, _)| *open == id)
            .map_or(0., |(_, offset)| offset)
    }

    pub fn is_revealed(&self, id: Uuid) -> bool {
        self.offset(id) != 0.
    }

    pub fn is_dragging(&self) -> bool {
        self.candidate
            .as_ref()
            .is_some_and(|candidate| candidate.active)
    }

    pub fn has_revealed(&self) -> bool {
        self.revealed.is_some()
    }

    /// Returns true when a different row's tray was closed.
    pub fn press(&mut self, pointer: Point<Pixels>) -> bool {
        self.chip_drag = None;
        if self.chips.bounds().contains(&pointer) && self.chips.max_offset().x > px(0.) {
            self.candidate = None;
            self.chip_drag = Some((pointer, pointer, self.chips.offset().x, false));
            return self.revealed.take().is_some();
        }
        let Some((id, _)) = self
            .rows
            .iter()
            .find(|(_, bounds)| bounds.contains(&pointer))
        else {
            return false;
        };
        let collapsed = self
            .revealed
            .is_some_and(|(open, _)| open != *id && self.revealed.take().is_some());
        let start_offset = self.offset(*id);
        self.candidate = Some(SwipeCandidate {
            id: *id,
            origin: pointer,
            pointer,
            active: false,
            start_offset,
        });
        collapsed
    }

    /// Returns true when the horizontal drag is owned by the tray.
    pub fn move_pointer(&mut self, pointer: Point<Pixels>) -> bool {
        if let Some((origin, last, start, active)) = &mut self.chip_drag {
            *last = pointer;
            let delta = pointer - *origin;
            if !*active && delta.y.abs() > delta.x.abs() && delta.y.abs() >= px(8.) {
                self.chip_drag = None;
                return false;
            }
            if !*active && delta.x.abs() < px(8.) {
                return false;
            }
            *active = true;
            let mut offset = self.chips.offset();
            offset.x = (*start + delta.x).clamp(-self.chips.max_offset().x, px(0.));
            self.chips.set_offset(offset);
            return true;
        }
        let Some(candidate) = &mut self.candidate else {
            return false;
        };
        candidate.pointer = pointer;
        let delta = pointer - candidate.origin;
        self.advance(delta)
    }

    /// Touch pans arrive as scroll deltas rather than mouse moves. The call
    /// returns true once the pan is horizontal and the tray owns it.
    pub fn scroll_by(&mut self, delta: Point<Pixels>) -> bool {
        if let Some((_, last, _, _)) = self.chip_drag {
            return self.move_pointer(last + delta);
        }
        let Some(candidate) = &mut self.candidate else {
            return false;
        };
        candidate.pointer += delta;
        let total = candidate.pointer - candidate.origin;
        self.advance(total)
    }

    fn advance(&mut self, delta: Point<Pixels>) -> bool {
        let Some(candidate) = &mut self.candidate else {
            return false;
        };
        if !candidate.active {
            // Vertical movement stays a scroll; only a horizontal drag opens
            // the tray. The application keeps the row button in place.
            if delta.x.abs() <= delta.y.abs() || delta.x.abs() < px(8.) {
                return false;
            }
            candidate.active = true;
        }
        let offset =
            (candidate.start_offset + f32::from(delta.x)).clamp(-SWIPE_REVEAL, SWIPE_REVEAL);
        let id = candidate.id;
        self.revealed = (offset != 0.).then_some((id, offset));
        true
    }

    /// Returns true when the release belongs to a swipe rather than a tap.
    pub fn release(&mut self) -> bool {
        if let Some((_, _, _, active)) = self.chip_drag.take() {
            return active;
        }
        let Some(candidate) = self.candidate.take() else {
            return false;
        };
        if !candidate.active {
            return false;
        }
        let current = self.offset(candidate.id);
        let offset = if current >= SWIPE_THRESHOLD {
            SWIPE_REVEAL
        } else if current <= -SWIPE_THRESHOLD {
            -SWIPE_REVEAL
        } else {
            0.
        };
        self.revealed = (offset != 0.).then_some((candidate.id, offset));
        true
    }

    pub fn collapse(&mut self) {
        self.chip_drag = None;
        self.candidate = None;
        self.revealed = None;
    }
}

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
    unread_only: bool,
    has_more: bool,
    filter: NotificationFilter,
    search: Option<gpui_kit::Entity<InputState>>,
    search_open: bool,
    swipe: Option<Rc<RefCell<InboxSwipe>>>,
    event: Option<InboxEventListener>,
    palette: Option<Palette>,
    top_inset: Pixels,
    date_format: UserDateFormat,
    time_format: UserTimeFormat,
    utc_offset_minutes: Option<i32>,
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
            unread_only: false,
            has_more: false,
            filter: NotificationFilter::All,
            search: None,
            search_open: false,
            swipe: None,
            event: None,
            palette: None,
            top_inset: px(0.),
            date_format: UserDateFormat::DayFirst,
            time_format: UserTimeFormat::TwentyFourHour,
            utc_offset_minutes: None,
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
    pub fn unread_only(mut self, value: bool) -> Self {
        self.unread_only = value;
        self
    }
    pub fn has_more(mut self, value: bool) -> Self {
        self.has_more = value;
        self
    }
    pub fn filter(mut self, filter: NotificationFilter) -> Self {
        self.filter = filter;
        self
    }
    pub fn search(mut self, search: gpui_kit::Entity<InputState>, open: bool) -> Self {
        self.search = Some(search);
        self.search_open = open;
        self
    }
    pub fn swipe(mut self, swipe: Rc<RefCell<InboxSwipe>>) -> Self {
        self.swipe = Some(swipe);
        self
    }
    /// The mobile page paints with the account's resolved app palette.
    pub(crate) fn palette(mut self, palette: Palette) -> Self {
        self.palette = Some(palette);
        self
    }
    pub fn presentation(mut self, presentation: UserPresentation) -> Self {
        self.date_format = presentation.date_format;
        self.time_format = presentation.time_format;
        self
    }
    pub fn utc_offset_minutes(mut self, minutes: Option<i32>) -> Self {
        self.utc_offset_minutes = minutes;
        self
    }
    pub(crate) fn top_inset(mut self, inset: Pixels) -> Self {
        self.top_inset = inset;
        self
    }
    pub fn on_action(
        mut self,
        listener: impl Fn(&NotificationAction, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(Rc::new(listener));
        self
    }
    pub fn on_event(
        mut self,
        listener: impl Fn(&InboxEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.event = Some(Rc::new(listener));
        self
    }
}

#[derive(Clone)]
struct InboxListProps {
    touch: bool,
    palette: Palette,
    now: i64,
    offset: i32,
    term: String,
    disabled: bool,
    loading: bool,
    loaded: bool,
    message: SharedString,
    has_more: bool,
    filter: NotificationFilter,
    unread_only: bool,
    action: Option<InboxAction>,
    event: Option<InboxEventListener>,
    swipe: Option<Rc<RefCell<InboxSwipe>>>,
    search: Option<Entity<InputState>>,
    search_open: bool,
    top_inset: Pixels,
    swipe_signature: (Option<(Uuid, u32)>, u32),
}

#[derive(Clone, Copy)]
enum InboxRow {
    DesktopMessage,
    DesktopLoading,
    DesktopSection(&'static str),
    DesktopNotification(usize),
    DesktopEmpty(&'static str),
    DesktopEmptyNote,
    DesktopLoadMore,
    DesktopBottom,
    MobileStatus,
    MobileChips,
    MobileSection(&'static str),
    MobileNotification(usize),
    MobileLoadMore,
    MobileEmpty(&'static str),
    MobileBottom,
}

struct InboxListView {
    touch: bool,
    palette: Palette,
    now: i64,
    offset: i32,
    term: String,
    disabled: bool,
    loading: bool,
    loaded: bool,
    message: SharedString,
    has_more: bool,
    filter: NotificationFilter,
    unread_only: bool,
    action: Option<InboxAction>,
    event: Option<InboxEventListener>,
    swipe: Option<Rc<RefCell<InboxSwipe>>>,
    search: Option<Entity<InputState>>,
    search_open: bool,
    top_inset: Pixels,
    swipe_signature: (Option<(Uuid, u32)>, u32),
    notifications: Vec<InboxNotification>,
    rows: Vec<InboxRow>,
    sizes: Rc<Vec<Size<Pixels>>>,
    scroll: VirtualListScrollHandle,
}

impl InboxListView {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            touch: false,
            palette: Palette::from_theme(cx),
            now: 0,
            offset: 0,
            term: String::new(),
            disabled: false,
            loading: false,
            loaded: true,
            message: SharedString::default(),
            has_more: false,
            filter: NotificationFilter::All,
            unread_only: false,
            action: None,
            event: None,
            swipe: None,
            search: None,
            search_open: false,
            top_inset: px(0.),
            swipe_signature: (None, 0),
            notifications: Vec::new(),
            rows: Vec::new(),
            sizes: Rc::new(Vec::new()),
            scroll: VirtualListScrollHandle::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        props: InboxListProps,
        notifications: &[InboxNotification],
        rows: Vec<InboxRow>,
        sizes: Rc<Vec<Size<Pixels>>>,
    ) -> bool {
        let dirty = self.touch != props.touch
            || !same_palette(self.palette, props.palette)
            || self.now != props.now
            || self.offset != props.offset
            || self.term != props.term
            || self.disabled != props.disabled
            || self.loading != props.loading
            || self.loaded != props.loaded
            || self.message != props.message
            || self.has_more != props.has_more
            || self.filter != props.filter
            || self.unread_only != props.unread_only
            || self.search != props.search
            || self.search_open != props.search_open
            || self.top_inset != props.top_inset
            || self.swipe_signature != props.swipe_signature
            || self.notifications.as_slice() != notifications;
        self.touch = props.touch;
        self.palette = props.palette;
        self.now = props.now;
        self.offset = props.offset;
        self.term = props.term;
        self.disabled = props.disabled;
        self.loading = props.loading;
        self.loaded = props.loaded;
        self.message = props.message;
        self.has_more = props.has_more;
        self.filter = props.filter;
        self.unread_only = props.unread_only;
        self.action = props.action;
        self.event = props.event;
        self.swipe = props.swipe;
        self.search = props.search;
        self.search_open = props.search_open;
        self.top_inset = props.top_inset;
        self.swipe_signature = props.swipe_signature;
        if dirty {
            self.notifications.clear();
            self.notifications.extend_from_slice(notifications);
        }
        self.rows = rows;
        self.sizes = sizes;
        dirty
    }

    fn render_row(&self, row: InboxRow, _cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        match row {
            InboxRow::DesktopMessage => {
                let retry = self.event.clone();
                div()
                    .flex()
                    .items_center()
                    .px_4()
                    .gap_2()
                    .child(div().flex_1().child(self.message.clone()))
                    .child(
                        Button::new("notifications-retry")
                            .label("Retry")
                            .disabled(self.disabled)
                            .on_click(move |_, window, cx| {
                                if let Some(listener) = &retry {
                                    listener(&InboxEvent::Retry, window, cx);
                                }
                            }),
                    )
                    .into_any_element()
            }
            InboxRow::DesktopLoading => div()
                .px_4()
                .child("Loading notifications…")
                .into_any_element(),
            InboxRow::DesktopSection(text) => div()
                .px_4()
                .py_2()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
                .into_any_element(),
            InboxRow::DesktopNotification(index) => {
                let Some(row) = self.notifications.get(index) else {
                    return div().into_any_element();
                };
                desktop_row(
                    p,
                    row,
                    self.now,
                    &self.term,
                    self.disabled,
                    self.action.as_ref(),
                    self.event.as_ref(),
                )
            }
            InboxRow::DesktopEmpty(text) => {
                div().text_center().py_4().child(text).into_any_element()
            }
            InboxRow::DesktopEmptyNote => div()
                .text_center()
                .text_color(p.secondary)
                .child("Load more to search older notifications.")
                .into_any_element(),
            InboxRow::DesktopLoadMore => {
                load_more_button(self.disabled, self.loading, self.event.as_ref())
            }
            InboxRow::DesktopBottom | InboxRow::MobileBottom => div().into_any_element(),
            InboxRow::MobileStatus => mobile_status(
                p,
                self.message.clone(),
                self.loading,
                self.loaded,
                self.event.as_ref(),
            )
            .unwrap_or_else(|| div().into_any_element()),
            InboxRow::MobileChips => mobile_chips(
                p,
                self.filter,
                self.event.as_ref(),
                self.swipe
                    .as_ref()
                    .map(|swipe| swipe.borrow().chips.clone())
                    .unwrap_or_default(),
            ),
            InboxRow::MobileSection(text) => section_heading(p, text),
            InboxRow::MobileNotification(index) => {
                let Some(row) = self.notifications.get(index) else {
                    return div().into_any_element();
                };
                let swipe_offset = self
                    .swipe
                    .as_ref()
                    .map_or(0., |swipe| swipe.borrow().offset(row.id));
                mobile_row(
                    p,
                    row,
                    swipe_offset,
                    &self.term,
                    self.now,
                    self.swipe.as_ref(),
                    self.action.as_ref(),
                    self.event.as_ref(),
                )
            }
            InboxRow::MobileLoadMore => {
                load_more_button(self.disabled, self.loading, self.event.as_ref())
            }
            InboxRow::MobileEmpty(text) => div()
                .id("mobile-notifications-empty")
                .test_support()
                .mx(px(24.))
                .text_center()
                .text_size(px(17.))
                .text_color(p.secondary)
                .child(text)
                .into_any_element(),
        }
    }
}

impl Render for InboxListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = if self.touch {
            "mobile-notifications-list"
        } else {
            "desktop-notifications-list"
        };
        let sizes = self.sizes.clone();
        let list = v_virtual_list(cx.entity(), id, sizes, |view, visible, _window, cx| {
            visible
                .filter_map(|index| {
                    let row = *view.rows.get(index)?;
                    let height = view.sizes.get(index)?.height;
                    Some(
                        div()
                            .w_full()
                            .h(height)
                            .child(view.render_row(row, cx))
                            .into_any_element(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .flex_1()
        .min_h_0();
        if let Some(swipe) = &self.swipe {
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(swipe_begin(swipe.clone()))
                .child(list)
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(list.size_full())
                .into_any_element()
        }
    }
}

fn inbox_swipe_signature(swipe: &Option<Rc<RefCell<InboxSwipe>>>) -> (Option<(Uuid, u32)>, u32) {
    match swipe {
        Some(swipe) => {
            let state = swipe.borrow();
            (
                state.revealed.map(|(id, offset)| (id, offset.to_bits())),
                f32::from(state.chips.offset().x).to_bits(),
            )
        }
        None => (None, 0),
    }
}

fn same_color(a: Hsla, b: Hsla) -> bool {
    a.h.to_bits() == b.h.to_bits()
        && a.s.to_bits() == b.s.to_bits()
        && a.l.to_bits() == b.l.to_bits()
        && a.a.to_bits() == b.a.to_bits()
}

fn same_palette(a: Palette, b: Palette) -> bool {
    same_color(a.background, b.background)
        && same_color(a.surface, b.surface)
        && same_color(a.raised, b.raised)
        && same_color(a.foreground, b.foreground)
        && same_color(a.secondary, b.secondary)
        && same_color(a.accent, b.accent)
        && same_color(a.selected, b.selected)
        && same_color(a.outline, b.outline)
        && same_color(a.link, b.link)
        && same_color(a.favorites, b.favorites)
        && same_color(a.favorite_star, b.favorite_star)
        && same_color(a.art, b.art)
        && same_color(a.art_panel, b.art_panel)
        && same_color(a.art_row, b.art_row)
        && same_color(a.art_green, b.art_green)
        && same_color(a.art_amber, b.art_amber)
        && same_color(a.art_red, b.art_red)
}

/// Relative time under a week, then whole weeks, months or years.
pub(crate) fn relative_time(created: Option<&str>, now: i64) -> String {
    let Some(created) = created.and_then(parse_instant) else {
        return String::new();
    };
    let days = now.saturating_sub(created).div_euclid(86_400);
    if days < 7 {
        let elapsed = now.saturating_sub(created);
        return if elapsed < 60 {
            "Right now".into()
        } else if elapsed < 3_600 {
            format!("{} min ago", elapsed / 60)
        } else if elapsed < 86_400 {
            format!("{} h ago", elapsed / 3_600)
        } else {
            let days = elapsed / 86_400;
            format!("{days} day{} ago", if days == 1 { "" } else { "s" })
        };
    }
    let (value, unit) = if days < 30 {
        (days / 7, "week")
    } else if days < 365 {
        (days / 30, "month")
    } else {
        (days / 365, "year")
    };
    format!("{value} {unit}{} ago", if value == 1 { "" } else { "s" })
}

/// Local calendar section label, based on date rather than elapsed hours.
pub(crate) fn date_section(created: Option<&str>, now: i64, offset_minutes: i32) -> &'static str {
    let Some(created) = created.and_then(parse_instant) else {
        return "Older";
    };
    let offset = i64::from(offset_minutes) * 60;
    let today = (now + offset).div_euclid(86_400);
    let date = (created + offset).div_euclid(86_400);
    if date == today {
        "Today"
    } else if date == today - 1 {
        "Yesterday"
    } else if date < today && date >= today - 7 {
        "Last 7 days"
    } else {
        "Older"
    }
}

/// Only an offset-bearing timestamp is an instant; the older zone-free display
/// value must never be silently reinterpreted as UTC.
fn parse_instant(value: &str) -> Option<i64> {
    instant_millis(value).map(|millis| millis.div_euclid(1_000))
}

pub(crate) fn instant_millis(value: &str) -> Option<i64> {
    let value = value.trim();
    let (date, rest) = value.split_once('T')?;
    let offset = if let Some(rest) = rest.strip_suffix('Z') {
        (rest, 0)
    } else {
        let split = rest
            .char_indices()
            .skip(1)
            .find(|(_, ch)| *ch == '+' || *ch == '-')
            .map(|(index, _)| index)?;
        let (clock, zone) = rest.split_at(split);
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        let (hours, minutes) = zone[1..].split_once(':')?;
        (
            clock,
            sign * (hours.parse::<i64>().ok()? * 60 + minutes.parse::<i64>().ok()?),
        )
    };
    let (clock, zone_minutes) = offset;
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<i64>().ok()?;
    let month = parts.next()?.parse::<u32>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut clock = clock.split(':');
    let hour = clock.next()?.parse::<i64>().ok()?;
    let minute = clock.next()?.parse::<i64>().ok()?;
    let (second, millis) = clock.next().map_or(Some((0, 0)), |value| {
        let (seconds, fraction) = value.split_once('.').unwrap_or((value, "0"));
        if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let digits = fraction.bytes().chain([b'0'; 3]).take(3);
        let millis = digits.fold(0, |value, digit| value * 10 + i64::from(digit - b'0'));
        Some((seconds.parse::<i64>().ok()?, millis))
    })?;
    if clock.next().is_some()
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..60).contains(&second)
    {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
        - zone_minutes * 60;
    Some(seconds * 1_000 + millis)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from(if month > 2 { month - 3 } else { month + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn now_epoch() -> i64 {
    now_millis().div_euclid(1_000)
}

pub(crate) fn now_millis() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

impl RenderOnce for InboxContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.touch {
            return self.render_mobile(window, cx).into_any_element();
        }
        let p = self.palette.unwrap_or_else(|| Palette::from_theme(cx));
        let now = now_epoch();
        let offset = self.utc_offset_minutes.unwrap_or(0);
        let term = self
            .search
            .as_ref()
            .map(|state| state.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let settings = self.event.clone();
        let close = self.event.clone();
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .px_4()
            .py_3()
            .child(
                div()
                    .flex_1()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Notifications"),
            )
            .child(
                Button::new("notification-settings")
                    .ghost()
                    .icon(IconName::Settings)
                    .accessibility_label("Change notification settings")
                    .tooltip("Change notification settings")
                    .on_click(move |_, w, cx| {
                        if let Some(listener) = &settings {
                            listener(&InboxEvent::Settings, w, cx);
                        }
                    }),
            )
            .child(notification_options(
                p,
                false,
                self.unread,
                self.disabled,
                self.action.as_ref(),
                self.event.as_ref(),
            ))
            .child(
                Button::new("notification-close")
                    .ghost()
                    .icon(IconName::Close)
                    .accessibility_label("Close notifications")
                    .tooltip("Close notifications")
                    .on_click(move |_, w, cx| {
                        if let Some(listener) = &close {
                            listener(&InboxEvent::Close, w, cx);
                        }
                    }),
            );
        let mut tabs = div()
            .flex()
            .flex_wrap()
            .items_center()
            .px_4()
            .gap_1()
            .border_b_1()
            .border_color(p.outline);
        for (id, label, filter) in [
            ("notification-all", "All", NotificationFilter::All),
            (
                "notification-mentions",
                "Mentioned",
                NotificationFilter::Mentions,
            ),
            (
                "notification-assignments",
                "Assigned to me",
                NotificationFilter::Assignments,
            ),
        ] {
            let event = self.event.clone();
            tabs = tabs.child(
                div()
                    .border_b_2()
                    .border_color(if self.filter == filter {
                        p.accent
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .child(
                        Button::new(id)
                            .ghost()
                            .label(label)
                            .disabled(self.disabled)
                            .on_click(move |_, w, cx| {
                                if let Some(listener) = &event {
                                    listener(&InboxEvent::Filter(filter), w, cx);
                                }
                            }),
                    ),
            );
        }
        let mut tools = div().flex().items_center().px_4().py_3().gap_3();
        if let Some(search) = &self.search {
            tools = tools.child(
                Input::new(search)
                    .id("notification-search")
                    .flex_1()
                    .min_w_0(),
            );
        }
        let toggle = self.event.clone();
        tools = tools.child(
            Switch::new("notification-unread-only")
                .small()
                .label("Unread only")
                .checked(self.unread_only)
                .disabled(self.disabled)
                .on_change(move |_, w, cx| {
                    if let Some(listener) = &toggle {
                        listener(&InboxEvent::ToggleUnread, w, cx);
                    }
                }),
        );
        let viewport = window.viewport_size();
        let list_width = viewport.width.min(px(600.));
        let width_bits = f32::from(list_width).to_bits();
        let cache = window.use_keyed_state("inbox-desktop-preview-lines", cx, |_, _| {
            HashMap::<(Uuid, u64, u32), usize>::new()
        });
        let mut rows: Vec<InboxRow> = Vec::new();
        let mut heights: Vec<f32> = Vec::new();
        let mut missing: Vec<((Uuid, u64, u32), usize)> = Vec::new();
        let mut section = None;
        if !self.message.is_empty() {
            let retry_width =
                20. + f32::from(shape_width(window, "Retry", 14., FontWeight::NORMAL));
            let width = (f32::from(list_width) - 32. - 8. - retry_width).max(40.);
            let lines = shaped_lines(window, &self.message, 16., FontWeight::NORMAL, width, None);
            rows.push(InboxRow::DesktopMessage);
            heights.push((lines as f32 * 26.).max(32.));
        } else if self.loading && !self.loaded {
            rows.push(InboxRow::DesktopLoading);
            heights.push(26.);
        }
        {
            let cached = cache.read(cx);
            for (index, row) in self.notifications.iter().enumerate() {
                if !self.matches(row, &term) {
                    continue;
                }
                let next = date_section(Some(&row.created_at_iso), now, offset);
                if section != Some(next) {
                    section = Some(next);
                    rows.push(InboxRow::DesktopSection(next));
                    heights.push(39.);
                }
                let text = preview(row);
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(&text, &mut hasher);
                let key = (row.id, std::hash::Hasher::finish(&hasher), width_bits);
                let lines = match cached.get(&key) {
                    Some(lines) => *lines,
                    None => {
                        let lines = shaped_lines(
                            window,
                            &text,
                            14.,
                            FontWeight::NORMAL,
                            (f32::from(list_width) - 176.).max(40.),
                            Some(3),
                        );
                        missing.push((key, lines));
                        lines
                    }
                };
                rows.push(InboxRow::DesktopNotification(index));
                heights.push(68. + 18. * lines as f32);
            }
        }
        if section.is_none() && self.loaded && !self.loading && self.message.is_empty() {
            let empty = if !term.is_empty() {
                "No matching loaded notifications"
            } else if self.unread_only {
                "You're all caught up"
            } else {
                "No notifications yet"
            };
            rows.push(InboxRow::DesktopEmpty(empty));
            heights.push(58.);
            if !term.is_empty() && self.has_more {
                rows.push(InboxRow::DesktopEmptyNote);
                heights.push(26.);
            }
        }
        if self.has_more {
            rows.push(InboxRow::DesktopLoadMore);
            heights.push(56.);
        }
        rows.push(InboxRow::DesktopBottom);
        heights.push(16.);
        cache.update(cx, |map, _| {
            map.retain(|key, _| key.2 == width_bits);
            for (key, lines) in missing {
                map.entry(key).or_insert(lines);
            }
        });
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let list_view = window.use_keyed_state("inbox-desktop-list-view", cx, |_, cx| {
            InboxListView::new(cx)
        });
        let props = InboxListProps {
            touch: false,
            palette: p,
            now,
            offset,
            term: term.clone(),
            disabled: self.disabled,
            loading: self.loading,
            loaded: self.loaded,
            message: self.message.clone(),
            has_more: self.has_more,
            filter: self.filter,
            unread_only: self.unread_only,
            action: self.action.clone(),
            event: self.event.clone(),
            swipe: self.swipe.clone(),
            search: self.search.clone(),
            search_open: self.search_open,
            top_inset: self.top_inset,
            swipe_signature: inbox_swipe_signature(&self.swipe),
        };
        list_view.update(cx, |view, cx| {
            if view.update(props, &self.notifications, rows, sizes) {
                cx.notify();
            }
        });
        let list = div()
            .id("notification-list")
            .flex_1()
            .min_h_0()
            .child(list_view);
        div()
            .id("notification-inbox")
            .role(Role::Region)
            .aria_label("Notifications")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .text_color(p.foreground)
            .bg(p.background)
            .child(header)
            .child(tabs)
            .child(tools)
            .child(list)
            .into_any_element()
    }
}

impl InboxContent {
    fn matches(&self, row: &InboxNotification, term: &str) -> bool {
        self.filter.matches(row)
            && (self.touch || !self.unread_only || row.read_at.is_none())
            && matches_search(row, term)
    }
}

fn load_more_button(
    disabled: bool,
    loading: bool,
    event: Option<&InboxEventListener>,
) -> AnyElement {
    let event = event.cloned();
    div()
        .flex()
        .justify_center()
        .py_3()
        .child(
            Button::new("notification-load-more")
                .label("Load more notifications")
                .disabled(disabled || loading)
                .on_click(move |_, w, cx| {
                    if let Some(listener) = &event {
                        listener(&InboxEvent::LoadMore, w, cx);
                    }
                }),
        )
        .into_any_element()
}

fn shaped_lines(
    window: &Window,
    text: &str,
    font_size: f32,
    weight: FontWeight,
    width: f32,
    clamp: Option<usize>,
) -> usize {
    if text.is_empty() {
        return 1;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            Some(px(width.max(1.))),
            clamp,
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

fn shape_width(window: &Window, text: &str, font_size: f32, weight: FontWeight) -> Pixels {
    if text.is_empty() {
        return px(0.);
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_line(
            SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            None,
        )
        .width
}

#[allow(clippy::too_many_arguments)]
fn desktop_row(
    p: Palette,
    row: &InboxNotification,
    now: i64,
    term: &str,
    disabled: bool,
    action: Option<&InboxAction>,
    event: Option<&InboxEventListener>,
) -> AnyElement {
    let id = row.id;
    let unread = row.read_at.is_none();
    let sender = sender_name(row);
    let context = [row.board_name.as_str(), row.item_name.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" › ");
    let avatar = div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(36.))
        .rounded_full()
        .bg(p.raised)
        .text_color(p.foreground);
    let avatar = if row.automation_id.is_some() {
        avatar.child(IconName::Bell)
    } else {
        avatar.child(crate::home::initials(sender))
    };
    let open = NotificationAction::Open {
        id,
        board: row.board_id,
        item: row.item_id,
    };
    let command = |key: &str, label: &'static str, operation: NotificationAction| {
        let listener = action.cloned();
        Button::new(SharedString::from(format!("notification-{key}-{id}")))
            .ghost()
            .accessibility_label(label)
            .tooltip(label)
            .disabled(disabled || listener.is_none())
            .on_click(move |_, w, cx| {
                if let Some(listener) = &listener {
                    listener(&operation, w, cx);
                }
            })
    };
    let details = div()
        .flex()
        .flex_col()
        .min_w_0()
        .flex_1()
        .gap_1()
        .text_sm()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(highlighted(sender.to_owned(), term, p)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.secondary)
                        .child(relative_time(Some(&row.created_at_iso), now)),
                ),
        )
        .child(
            div()
                .line_clamp(3)
                .child(highlighted(preview(row), term, p)),
        )
        .child(
            div()
                .truncate()
                .text_color(p.secondary)
                .child(highlighted(context, term, p)),
        );
    let mut status = div().w_2().flex_shrink_0();
    if unread {
        status = status.child(
            div()
                .id(SharedString::from(format!("notification-unread-{id}")))
                .aria_label("Unread")
                .rounded_full()
                .size_2()
                .bg(p.accent),
        );
    }
    let dropdown_event = event.cloned();
    div()
        .id(SharedString::from(format!("notification-{id}")))
        .flex()
        .items_center()
        .mx_2()
        .pr_2()
        .rounded_md()
        .bg(if unread { p.selected } else { p.background })
        .child(
            command("open", "Open item", open)
                .flex_1()
                .min_w_0()
                .h_auto()
                .py_3()
                .gap_2()
                .child(avatar)
                .child(details)
                .child(status),
        )
        .child(
            command(
                "read",
                if unread {
                    "Mark as read"
                } else {
                    "Mark as unread"
                },
                NotificationAction::Read { id, read: unread },
            )
            .small()
            .icon(if unread {
                IconName::Check
            } else {
                IconName::Mail
            }),
        )
        .child(
            command(
                "delete",
                "Delete notification",
                NotificationAction::Delete(id),
            )
            .small()
            .icon(IconName::Trash),
        )
        .child(
            Button::new(SharedString::from(format!("notification-options-{id}")))
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .accessibility_label("More notification options")
                .tooltip("More notification options")
                .dropdown_menu(move |menu, _, _| {
                    let event = dropdown_event.clone();
                    menu.item(PopupMenuItem::new("Change notification settings").on_click(
                        move |_, w, cx| {
                            if let Some(listener) = &event {
                                listener(&InboxEvent::Settings, w, cx);
                            }
                        },
                    ))
                }),
        )
        .into_any_element()
}

impl InboxContent {
    /// The mobile application's Notifications page. The header is fixed; the status,
    /// filters, rows and footer scroll behind the floating tab bar.
    fn render_mobile(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.palette.unwrap_or_else(|| Palette::from_theme(cx));
        let now = now_epoch();
        let offset = self.utc_offset_minutes.unwrap_or(0);
        let term = self
            .search
            .as_ref()
            .map(|state| state.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();

        let header = if self.search_open {
            mobile_search_header(p, self.top_inset, self.search.as_ref(), self.event.as_ref())
        } else {
            mobile_header(
                p,
                self.top_inset,
                self.unread,
                self.disabled,
                self.action.as_ref(),
                self.event.as_ref(),
            )
        };

        // The status line owns the first-load copy; the empty state does not
        // repeat it under the chips.
        let status_loading = self.message.is_empty() && self.loading && !self.loaded;
        let has_message = !self.message.is_empty();
        let viewport_width = window.viewport_size().width;
        let width_bits = f32::from(viewport_width).to_bits();
        let cache = window.use_keyed_state("inbox-mobile-preview-lines", cx, |_, _| {
            HashMap::<(Uuid, u64, u32), usize>::new()
        });
        let mut rows: Vec<InboxRow> = Vec::new();
        let mut heights: Vec<f32> = Vec::new();
        let mut missing: Vec<((Uuid, u64, u32), usize)> = Vec::new();
        let mut shown = 0usize;
        let mut section: Option<&'static str> = None;
        if !self.message.is_empty() {
            let lines = shaped_lines(
                window,
                &self.message,
                14.,
                FontWeight::NORMAL,
                (f32::from(viewport_width) - 32.).max(40.),
                None,
            );
            rows.push(InboxRow::MobileStatus);
            heights.push(lines as f32 * 23. + 52.);
        } else if self.loading && !self.loaded {
            rows.push(InboxRow::MobileStatus);
            heights.push(31.);
        }
        rows.push(InboxRow::MobileChips);
        heights.push(48.);
        {
            let cached = cache.read(cx);
            for (index, row) in self.notifications.iter().enumerate() {
                if !self.matches(row, &term) {
                    continue;
                }
                shown += 1;
                let next = date_section(Some(&row.created_at_iso), now, offset);
                if section != Some(next) {
                    section = Some(next);
                    rows.push(InboxRow::MobileSection(next));
                    heights.push(59.);
                }
                let text = preview(row);
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(&text, &mut hasher);
                let key = (row.id, std::hash::Hasher::finish(&hasher), width_bits);
                let lines = match cached.get(&key) {
                    Some(lines) => *lines,
                    None => {
                        let lines = shaped_lines(
                            window,
                            &text,
                            14.,
                            FontWeight::NORMAL,
                            (f32::from(viewport_width) - 136.).max(40.),
                            Some(3),
                        );
                        missing.push((key, lines));
                        lines
                    }
                };
                rows.push(InboxRow::MobileNotification(index));
                heights.push(83. + 28. * lines as f32);
            }
        }
        if self.has_more {
            rows.push(InboxRow::MobileLoadMore);
            heights.push(56.);
        }
        if shown == 0
            && let Some(text) = empty_text(self.loaded, self.loading, has_message, &term)
            && !(status_loading && text == "Loading notifications…")
        {
            let lines = shaped_lines(
                window,
                text,
                17.,
                FontWeight::NORMAL,
                (f32::from(viewport_width) - 48.).max(40.),
                None,
            );
            rows.push(InboxRow::MobileEmpty(text));
            heights.push(lines as f32 * 28.);
        }
        rows.push(InboxRow::MobileBottom);
        heights.push(96.);
        cache.update(cx, |map, _| {
            map.retain(|key, _| key.2 == width_bits);
            for (key, lines) in missing {
                map.entry(key).or_insert(lines);
            }
        });
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let list_view =
            window.use_keyed_state("inbox-mobile-list-view", cx, |_, cx| InboxListView::new(cx));
        let props = InboxListProps {
            touch: true,
            palette: p,
            now,
            offset,
            term: term.clone(),
            disabled: self.disabled,
            loading: self.loading,
            loaded: self.loaded,
            message: self.message.clone(),
            has_more: self.has_more,
            filter: self.filter,
            unread_only: self.unread_only,
            action: self.action.clone(),
            event: self.event.clone(),
            swipe: self.swipe.clone(),
            search: self.search.clone(),
            search_open: self.search_open,
            top_inset: self.top_inset,
            swipe_signature: inbox_swipe_signature(&self.swipe),
        };
        list_view.update(cx, |view, cx| {
            if view.update(props, &self.notifications, rows, sizes) {
                cx.notify();
            }
        });
        div()
            .id("mobile-notifications")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(p.background)
            .child(header)
            .child(
                div()
                    .id("mobile-notifications-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(list_view),
            )
            .children(
                self.swipe
                    .as_ref()
                    .map(|swipe| swipe_events(swipe.clone(), self.event.clone())),
            )
    }
}

fn notification_options(
    p: Palette,
    touch: bool,
    unread: i64,
    disabled: bool,
    action: Option<&InboxAction>,
    event: Option<&InboxEventListener>,
) -> impl IntoElement + use<> {
    let read_all = action.cloned();
    let refresh = event.cloned();
    let read_all_disabled = unread == 0 || disabled;
    Button::new(if touch {
        "mobile-notifications-more"
    } else {
        "notifications-more"
    })
    .ghost()
    .accessibility_label("Notification options")
    .size(px(if touch { 48. } else { 32. }))
    .flex_shrink_0()
    .rounded(px(12.))
    .bg(if touch { p.surface } else { p.background })
    .child(
        div()
            .text_color(p.foreground)
            .child(gpui_kit::component::Icon::new(
                gpui_kit::assets::IconName::Ellipsis,
            )),
    )
    .dropdown_menu(move |menu, _, _| {
        let read_all = read_all.clone();
        let refresh = refresh.clone();
        menu.item(
            PopupMenuItem::new("Mark all as read")
                .disabled(read_all_disabled)
                .on_click(move |_, window, cx| {
                    if let Some(listener) = &read_all {
                        listener(&NotificationAction::ReadAll, window, cx);
                    }
                }),
        )
        .item(
            PopupMenuItem::new("Refresh").on_click(move |_, window, cx| {
                if let Some(listener) = &refresh {
                    listener(&InboxEvent::Refresh, window, cx);
                }
            }),
        )
    })
}

/// Fixed normal header: title, search and the overflow menu.
fn mobile_header(
    p: Palette,
    top_inset: Pixels,
    unread: i64,
    disabled: bool,
    action: Option<&InboxAction>,
    event: Option<&InboxEventListener>,
) -> AnyElement {
    let start_search = event.cloned();
    let search = Button::new("mobile-notifications-start-search")
        .ghost()
        .accessibility_label("Search notifications")
        .size(px(48.))
        .flex_shrink_0()
        .rounded(px(12.))
        .bg(p.surface)
        .child(
            div()
                .text_size(px(21.))
                .text_color(p.foreground)
                .child(IconName::Search),
        )
        .on_click(move |_, window, cx| {
            if let Some(listener) = &start_search {
                listener(&InboxEvent::StartSearch, window, cx);
            }
        });

    let more = notification_options(p, true, unread, disabled, action, event);
    div()
        .id("mobile-notifications-header")
        .test_support()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(16.))
        .pr(px(16.))
        .pt(top_inset + px(8.))
        .pb(px(8.))
        .min_h(px(64.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(22.))
                .font_weight(FontWeight::BOLD)
                .text_color(p.foreground)
                .child("Notifications"),
        )
        .child(search)
        .child(more)
        .into_any_element()
}

/// Fixed search header: it replaces the title row exactly as the application does.
fn mobile_search_header(
    p: Palette,
    top_inset: Pixels,
    state: Option<&gpui_kit::Entity<InputState>>,
    event: Option<&InboxEventListener>,
) -> AnyElement {
    let mut field = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(40.))
        .pl(px(10.))
        .pr(px(4.))
        .flex_1()
        .min_w_0()
        .rounded(px(12.))
        .bg(p.surface)
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(18.))
                .text_color(p.secondary)
                .child(IconName::Search),
        );
    if let Some(state) = state {
        field = field.child(
            Input::new(state)
                .id("mobile-notifications-search")
                .appearance(false)
                .bordered(false)
                .flex_1()
                .min_w_0()
                .text_size(px(17.)),
        );
    }

    let clear = event.cloned();
    field = field.child(
        div()
            .id("mobile-notifications-clear-search")
            .test_support()
            .role(Role::Button)
            .aria_label("Clear search")
            .flex()
            .items_center()
            .justify_center()
            .size(px(32.))
            .flex_shrink_0()
            .rounded(px(8.))
            .text_size(px(22.))
            .text_color(p.foreground)
            .child("×")
            .on_click(move |_, window, cx| {
                if let Some(listener) = &clear {
                    listener(&InboxEvent::ClearSearch, window, cx);
                }
            }),
    );

    let cancel = event.cloned();
    div()
        .id("mobile-notifications-search-header")
        .test_support()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(16.))
        .pr(px(16.))
        .pt(top_inset + px(8.))
        .pb(px(8.))
        .min_h(px(64.))
        .child(field)
        .child(
            div()
                .id("mobile-notifications-cancel-search")
                .test_support()
                .role(Role::Button)
                .aria_label("Cancel search")
                .flex_shrink_0()
                .px(px(2.))
                .text_size(px(16.))
                .text_color(p.foreground)
                .child("Cancel")
                .on_click(move |_, window, cx| {
                    if let Some(listener) = &cancel {
                        listener(&InboxEvent::CancelSearch, window, cx);
                    }
                }),
        )
        .into_any_element()
}

fn mobile_status(
    p: Palette,
    message: SharedString,
    loading: bool,
    loaded: bool,
    event: Option<&InboxEventListener>,
) -> Option<AnyElement> {
    if !message.is_empty() {
        let retry = event.cloned();
        return Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("mobile-notifications-status")
                        .mx(px(16.))
                        .my(px(4.))
                        .text_size(px(14.))
                        .text_color(p.secondary)
                        .child(message),
                )
                .child(
                    div().mx(px(16.)).my(px(4.)).child(
                        div()
                            .id("mobile-notifications-retry")
                            .role(Role::Button)
                            .aria_label("Retry refresh")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(36.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .bg(p.selected)
                            .text_size(px(14.))
                            .text_color(p.accent)
                            .child("Retry refresh")
                            .on_click(move |_, window, cx| {
                                if let Some(listener) = &retry {
                                    listener(&InboxEvent::Retry, window, cx);
                                }
                            }),
                    ),
                )
                .into_any_element(),
        );
    }
    if loading && !loaded {
        return Some(
            div()
                .id("mobile-notifications-status")
                .mx(px(16.))
                .my(px(4.))
                .text_size(px(14.))
                .text_color(p.secondary)
                .child("Loading notifications…")
                .into_any_element(),
        );
    }
    None
}

fn mobile_chips(
    p: Palette,
    filter: NotificationFilter,
    event: Option<&InboxEventListener>,
    scroll: gpui_kit::ScrollHandle,
) -> AnyElement {
    // Direct children give GPUI the true content extent for horizontal pans.
    let mut row = div()
        .id("mobile-notifications-chips-scroll")
        .test_support()
        .flex()
        .gap(px(2.))
        .mx(px(16.))
        .mt(px(6.))
        .mb(px(4.))
        .rounded(px(12.))
        .bg(p.surface)
        .px(px(4.))
        .overflow_x_scroll()
        .track_scroll(&scroll);
    for option in NotificationFilter::ALL {
        let selected = option == filter;
        let id = match option {
            NotificationFilter::All => "mobile-notifications-chip-all",
            NotificationFilter::Unread => "mobile-notifications-chip-unread",
            NotificationFilter::Mentions => "mobile-notifications-chip-mentions",
            NotificationFilter::Assignments => "mobile-notifications-chip-assignments",
        };
        let listener = event.cloned();
        row = row.child(
            div()
                .id(id)
                .test_support()
                .role(Role::Button)
                .aria_label(option.label())
                .aria_selected(selected)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .h(px(38.))
                .px(px(16.))
                .rounded(px(12.))
                .border_1()
                .bg(if selected {
                    p.selected
                } else {
                    gpui_kit::transparent_black()
                })
                .border_color(if selected {
                    p.link
                } else {
                    gpui_kit::transparent_black()
                })
                .text_size(px(15.))
                .text_color(p.foreground)
                .child(option.label())
                .on_click(move |_, window, cx| {
                    if let Some(listener) = &listener {
                        listener(&InboxEvent::Filter(option), window, cx);
                    }
                }),
        );
    }
    row.into_any_element()
}

fn section_heading(p: Palette, text: &'static str) -> AnyElement {
    div()
        .mx(px(16.))
        .mt(px(16.))
        .mb(px(14.))
        .text_size(px(18.))
        .font_weight(FontWeight::BOLD)
        .text_color(p.foreground)
        .child(text)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn mobile_row(
    p: Palette,
    row: &InboxNotification,
    swipe_offset: f32,
    term: &str,
    now: i64,
    swipe: Option<&Rc<RefCell<InboxSwipe>>>,
    action: Option<&InboxAction>,
    event: Option<&InboxEventListener>,
) -> AnyElement {
    let id = row.id;
    let board = row.board_id;
    let item = row.item_id;
    let unread = row.read_at.is_none();
    let automated = row.automation_id.is_some() || row.kind.eq_ignore_ascii_case("automation");
    let sender = sender_name(row).to_owned();
    let metadata = metadata(row, now);
    let body = preview(row);
    let plate = if automated {
        div()
            .size(px(48.))
            .rounded(px(14.))
            .bg(rgb(0xFFFFFF))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0x323338))
                    .child("T"),
            )
    } else {
        div()
            .size(px(48.))
            .rounded(px(14.))
            .bg(sender_color(&sender))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xFFFFFF))
                    .child(crate::home::initials(&sender)),
            )
    };
    let avatar = div()
        .relative()
        .w(px(48.))
        .h(px(48.))
        .flex_shrink_0()
        .child(plate)
        .child(
            div()
                .absolute()
                .right(px(-5.))
                .bottom(px(-5.))
                .size(px(22.))
                .rounded(px(7.))
                .bg(rgb(0x415FFF))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(rgb(0xFFFFFF))
                        .child(badge_icon(&row.kind)),
                ),
        );

    let text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .min_h(px(24.))
                .text_size(px(17.))
                .font_weight(FontWeight::BOLD)
                .text_color(p.foreground)
                .child(highlighted(sender, term, p)),
        )
        .child(
            div()
                .truncate()
                .text_size(px(14.))
                .text_color(p.secondary)
                .child(highlighted(metadata, term, p)),
        )
        .child(
            div()
                .mt(px(8.))
                .line_clamp(3)
                .text_size(px(17.))
                .text_color(p.foreground)
                .child(highlighted(body, term, p)),
        );

    let open_swipe = swipe.cloned();
    let open_event = event.cloned();
    let open_action = action.cloned();
    let card = div()
        .id(SharedString::from(format!("mobile-notification-open-{id}")))
        .test_support()
        .role(Role::Button)
        .aria_label("Open item")
        .flex()
        .items_start()
        .gap(px(16.))
        .py(px(8.))
        .pl(px(8.))
        .pr(px(0.))
        .child(avatar)
        .child(text)
        .on_click(move |_, window, cx| {
            let revealed = open_swipe
                .as_ref()
                .is_some_and(|swipe| swipe.borrow().is_revealed(id));
            if revealed {
                if let Some(swipe) = &open_swipe {
                    swipe.borrow_mut().collapse();
                }
                if let Some(listener) = &open_event {
                    listener(&InboxEvent::SwipeChanged, window, cx);
                }
            } else if let Some(listener) = &open_action {
                listener(&NotificationAction::Open { id, board, item }, window, cx);
            }
        })
        .ml(px(swipe_offset));

    let mut swiped = div().relative().overflow_hidden().flex_1().min_w_0();
    if swipe_offset > 0. {
        let band_swipe = swipe.cloned();
        let band_event = event.cloned();
        let band_action = action.cloned();
        let read = unread;
        swiped = swiped.child(
            Button::new(SharedString::from(format!(
                "mobile-notification-swipe-read-{id}"
            )))
            .primary()
            .label(if unread {
                "Mark as read"
            } else {
                "Mark as unread"
            })
            .absolute()
            .left(px(0.))
            .top(px(0.))
            .w(px(96.))
            .h_full()
            .px(px(0.))
            .rounded(px(0.))
            .text_size(px(15.))
            .on_click(move |_, window, cx| {
                if let Some(swipe) = &band_swipe {
                    swipe.borrow_mut().collapse();
                }
                if let Some(listener) = &band_event {
                    listener(&InboxEvent::SwipeChanged, window, cx);
                }
                if let Some(listener) = &band_action {
                    listener(&NotificationAction::Read { id, read }, window, cx);
                }
            }),
        );
    } else if swipe_offset < 0. {
        let band_swipe = swipe.cloned();
        let band_event = event.cloned();
        let band_action = action.cloned();
        swiped = swiped.child(
            Button::new(SharedString::from(format!(
                "mobile-notification-swipe-delete-{id}"
            )))
            .ghost()
            .label("Delete")
            .absolute()
            .right(px(0.))
            .top(px(0.))
            .w(px(96.))
            .h_full()
            .px(px(0.))
            .rounded(px(0.))
            .bg(rgb(0xA62D44))
            .text_color(rgb(0xFFFFFF))
            .text_size(px(15.))
            .on_click(move |_, window, cx| {
                if let Some(swipe) = &band_swipe {
                    swipe.borrow_mut().collapse();
                }
                if let Some(listener) = &band_event {
                    listener(&InboxEvent::SwipeChanged, window, cx);
                }
                if let Some(listener) = &band_action {
                    listener(&NotificationAction::Delete(id), window, cx);
                }
            }),
        );
    }
    swiped = swiped.child(card);

    let more_swipe = swipe.cloned();
    let more_action = action.cloned();
    let more_event = event.cloned();
    let read_label = if unread {
        "Mark as read"
    } else {
        "Mark as unread"
    };
    let read = unread;
    let more = Button::new(SharedString::from(format!("mobile-notification-more-{id}")))
        .ghost()
        .accessibility_label("Notification actions")
        .size(px(48.))
        .flex_shrink_0()
        .rounded(px(0.))
        .bg(gpui_kit::transparent_black())
        .child(
            div()
                .text_color(p.foreground)
                .child(gpui_kit::component::Icon::new(
                    gpui_kit::assets::IconName::Ellipsis,
                )),
        )
        .dropdown_menu(move |menu, _, _| {
            let read_swipe = more_swipe.clone();
            let read_action = more_action.clone();
            let read_event = more_event.clone();
            let delete_swipe = more_swipe.clone();
            let delete_action = more_action.clone();
            let delete_event = more_event.clone();
            menu.item(
                PopupMenuItem::new(read_label)
                    .icon(IconName::Check)
                    .on_click(move |_, window, cx| {
                        if let Some(swipe) = &read_swipe {
                            swipe.borrow_mut().collapse();
                        }
                        if let Some(listener) = &read_event {
                            listener(&InboxEvent::SwipeChanged, window, cx);
                        }
                        if let Some(listener) = &read_action {
                            listener(&NotificationAction::Read { id, read }, window, cx);
                        }
                    }),
            )
            .separator()
            .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                if let Some(swipe) = &delete_swipe {
                    swipe.borrow_mut().collapse();
                }
                if let Some(listener) = &delete_event {
                    listener(&InboxEvent::SwipeChanged, window, cx);
                }
                if let Some(listener) = &delete_action {
                    listener(&NotificationAction::Delete(id), window, cx);
                }
            }))
        });

    let card = div()
        .flex()
        .rounded(px(16.))
        .overflow_hidden()
        .bg(if unread { p.selected } else { p.background })
        .child(swiped)
        .child(more);

    let mut outer = div()
        .id(SharedString::from(format!("mobile-notification-{id}")))
        .test_support()
        .mx(px(8.))
        .mb(px(8.))
        .child(card);
    if let Some(swipe) = swipe {
        let swipe = swipe.clone();
        outer = outer.on_prepaint(move |bounds, _, _| {
            swipe.borrow_mut().register(id, bounds);
        });
    }
    outer.into_any_element()
}

/// Clears the previous frame's row bounds before the list's rows register.
fn swipe_begin(swipe: Rc<RefCell<InboxSwipe>>) -> AnyElement {
    canvas(
        move |_, _, _| {
            swipe.borrow_mut().begin();
        },
        |_, _, _, _| (),
    )
    .w(px(0.))
    .h(px(0.))
    .into_any_element()
}

/// One global capture listener for the touch tray. It is zero-size inside the
/// scrolling list and only consumes horizontal drags.
fn swipe_events(swipe: Rc<RefCell<InboxSwipe>>, event: Option<InboxEventListener>) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let down_swipe = swipe.clone();
            let down_event = event.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let collapsed = down_swipe.borrow_mut().press(e.position);
                if collapsed && let Some(listener) = &down_event {
                    listener(&InboxEvent::SwipeChanged, window, cx);
                }
            });

            let move_swipe = swipe.clone();
            let move_event = event.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let dragged = move_swipe.borrow_mut().move_pointer(e.position);
                if dragged {
                    cx.stop_propagation();
                    if let Some(listener) = &move_event {
                        listener(&InboxEvent::SwipeChanged, window, cx);
                    }
                }
            });

            let up_swipe = swipe.clone();
            let up_event = event.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if up_swipe.borrow_mut().release() {
                    // The release belongs to the tray, so it is not also a tap
                    // on the card underneath.
                    cx.stop_propagation();
                    if let Some(listener) = &up_event {
                        listener(&InboxEvent::SwipeChanged, window, cx);
                    }
                }
            });

            // A finger pan is recognized as a scroll gesture by GPUI, not as
            // mouse moves. Read the touch-sourced pan so the tray works on the
            // phone; horizontal pans are consumed, vertical pans stay scrolls.
            let pan_swipe = swipe.clone();
            let pan_event = event.clone();
            window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || e.source != ScrollSource::Touch {
                    return;
                }
                let changed = match e.touch_phase {
                    TouchPhase::Started => pan_swipe.borrow_mut().press(e.position),
                    TouchPhase::Moved => match e.delta {
                        ScrollDelta::Pixels(delta) => {
                            let dragged = pan_swipe.borrow_mut().scroll_by(delta);
                            if dragged {
                                cx.stop_propagation();
                            }
                            dragged
                        }
                        ScrollDelta::Lines(_) => false,
                    },
                    TouchPhase::Ended => {
                        let released = pan_swipe.borrow_mut().release();
                        if released {
                            cx.stop_propagation();
                        }
                        released
                    }
                    TouchPhase::Cancelled => {
                        pan_swipe.borrow_mut().collapse();
                        true
                    }
                };
                if changed && let Some(listener) = &pan_event {
                    listener(&InboxEvent::SwipeChanged, window, cx);
                }
            });
        },
    )
    .w(px(0.))
    .h(px(0.))
    .into_any_element()
}

fn empty_text(loaded: bool, loading: bool, has_message: bool, term: &str) -> Option<&'static str> {
    if has_message {
        None
    } else if !loaded {
        loading.then_some("Loading notifications…")
    } else if !term.is_empty() {
        Some("No matches in loaded notifications.")
    } else {
        Some("You're all caught up")
    }
}

fn sender_name(row: &InboxNotification) -> &str {
    if !row.sender_name.trim().is_empty() {
        &row.sender_name
    } else if row.automation_id.is_some() || row.kind == "automation" {
        "Automations"
    } else {
        "Boardcraft"
    }
}

fn preview(row: &InboxNotification) -> String {
    if row.automation_id.is_none() {
        let lead = match (row.kind.as_str(), row.title.as_str()) {
            ("mention", "You were mentioned") => Some("Mentioned you in an update"),
            ("reply", "New reply") => Some("Replied to the conversation"),
            ("reaction", "New reaction") => return "Reacted to your update.".into(),
            ("assignment", _) if !row.item_name.is_empty() => {
                return format!("Assigned you to the item \"{}\"", row.item_name);
            }
            _ => None,
        };
        if let Some(lead) = lead {
            return match row.excerpt.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(text) => format!("{lead}: {text}"),
                None => format!("{lead}."),
            };
        }
    }
    if row.message.is_empty() || row.message == row.title {
        row.title.clone()
    } else if row.title.is_empty() {
        row.message.clone()
    } else {
        format!("{}: {}", row.title, row.message)
    }
}

// Lowercasing can change byte counts. StyledText ranges must refer to the original UTF-8.
fn search_ranges(value: &str, term: &str) -> Vec<std::ops::Range<usize>> {
    if term.is_empty() {
        return Vec::new();
    }
    let mut folded = String::new();
    let mut source = Vec::new();
    for (i, ch) in value.char_indices() {
        folded.extend(ch.to_lowercase());
        source.resize(folded.len(), i..i + ch.len_utf8());
    }
    folded
        .match_indices(term)
        .map(|(i, _)| source[i].start..source[i + term.len() - 1].end)
        .collect()
}

fn highlighted(value: String, term: &str, p: Palette) -> StyledText {
    let ranges = search_ranges(&value, term);
    StyledText::new(value).with_highlights(ranges.into_iter().map(|range| {
        (
            range,
            HighlightStyle {
                background_color: Some(p.accent.opacity(0.25)),
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
        )
    }))
}

fn matches_search(row: &InboxNotification, term: &str) -> bool {
    if term.is_empty() {
        return true;
    }
    [
        sender_name(row),
        preview(row).as_str(),
        row.title.as_str(),
        row.message.as_str(),
        row.board_name.as_str(),
        row.item_name.as_str(),
        row.automation_name.as_deref().unwrap_or(""),
    ]
    .iter()
    .any(|value| value.to_lowercase().contains(term))
}

fn metadata(row: &InboxNotification, now: i64) -> String {
    let time = relative_time(Some(&row.created_at_iso), now);
    let context = row_context(row);
    match (time.is_empty(), context.is_empty()) {
        (true, true) => String::new(),
        (true, false) => context.to_owned(),
        (false, true) => time,
        (false, false) => format!("{time} · {context}"),
    }
}

/// Assignments name the board; other kinds prefer the item and fall back to the board.
fn row_context(row: &InboxNotification) -> &str {
    if row.kind.eq_ignore_ascii_case("assignment") && !row.board_name.is_empty() {
        &row.board_name
    } else if !row.item_name.is_empty() {
        &row.item_name
    } else {
        &row.board_name
    }
}

/// Stable per-sender plate color, matching the product's sender palette.
fn sender_color(name: &str) -> Hsla {
    const COLORS: [u32; 4] = [0xBA4569, 0x7847A8, 0x485E9E, 0x247875];
    let mut index: u32 = 0;
    for character in name.chars() {
        index = index.wrapping_mul(31).wrapping_add(u32::from(character));
    }
    rgb(COLORS[index as usize % COLORS.len()]).into()
}

fn badge_icon(kind: &str) -> IconName {
    if kind.eq_ignore_ascii_case("assignment") {
        IconName::UserRound
    } else if kind.eq_ignore_ascii_case("mention") {
        IconName::AtSign
    } else if kind.eq_ignore_ascii_case("reply") {
        IconName::MessageSquareReply
    } else if kind.eq_ignore_ascii_case("reaction") {
        IconName::Heart
    } else {
        IconName::Bell
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, point, size};

    fn row(kind: &str, read: bool) -> InboxNotification {
        InboxNotification {
            id: Uuid::from_u128(900),
            board_id: Uuid::from_u128(1),
            item_id: Uuid::from_u128(2),
            automation_id: None,
            kind: kind.into(),
            sender_name: "Ada".into(),
            excerpt: None,
            push_eligible: false,
            dont_miss_root: None,
            title: "Automation ran".into(),
            message: "The Luna Button ran for this item.".into(),
            board_name: "Review".into(),
            item_name: "Review artwork".into(),
            automation_name: Some("New automation".into()),
            created_at: "2026-12-02 13:05".into(),
            created_at_iso: "2026-12-02T13:05:00Z".into(),
            read_at: read.then(|| "2026-12-02 13:06".into()),
            seen_at: None,
        }
    }

    #[test]
    fn dont_miss_swipe_locks_vertical_scroll_and_requires_a_full_horizontal_pan() {
        let mut position = DontMissPosition::default();
        position.start();
        position.advance(1., 18.);
        position.advance(-90., 0.);
        assert_eq!(position.finish(), 0);
        position.start();
        position.advance(-47., 1.);
        assert_eq!(position.finish(), 0);
        position.start();
        position.advance(-24., 2.);
        position.advance(-24., 1.);
        assert_eq!(position.finish(), 1);
        position.start();
        position.advance(52., 0.);
        assert_eq!(position.finish(), -1);
    }

    #[test]
    fn dont_miss_groups_only_unread_threads_by_first_pending_notice() {
        let mut first = row("mention", false);
        let mut second = row("reply", false);
        first.dont_miss_root = Some(Uuid::from_u128(1));
        second.dont_miss_root = Some(Uuid::from_u128(2));
        first.created_at_iso = "2026-12-01T13:00:00Z".into();
        let mut latest = first.clone();
        latest.created_at_iso = "2026-12-03T13:00:00Z".into();
        let mut read = second.clone();
        read.read_at = Some("2026-12-03".into());
        let rows = [latest, read, row("reaction", false), second, first];
        let cards = conversations(&rows);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].0, Uuid::from_u128(2));
        assert_eq!(cards[0].1.len(), 1);
        assert_eq!(cards[1].1, vec![&rows[4], &rows[0]]);
    }

    #[test]
    fn sender_and_preview_search_compose_with_unread_and_category() {
        let inbox = InboxContent::new(Vec::new(), 1)
            .filter(NotificationFilter::Mentions)
            .unread_only(true);
        let mut mention = row("mention", false);
        mention.title = "You were mentioned".into();
        mention.excerpt = Some("Review [A.B]".into());
        assert!(inbox.matches(&mention, "ada"));
        assert!(inbox.matches(&mention, "[a.b]"));
        assert!(!inbox.matches(&mention, "[axb]"));
        assert!(!inbox.matches(&row("assignment", false), "ada"));
        assert!(!inbox.matches(&row("mention", true), "ada"));
        assert_eq!(search_ranges("İÄÄ", "ä"), vec![2..4, 4..6]);
    }

    #[gpui_kit::test]
    fn phone_filters_pan_both_ways_without_tapping_a_chip(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{
            AppContext, Context, Render, WindowBounds, WindowOptions, test::TestWindowExt,
        };
        #[derive(Default)]
        struct View {
            swipe: Rc<RefCell<InboxSwipe>>,
        }
        impl Render for View {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().flex().flex_col().w(px(360.)).child(mobile_chips(
                    Palette::from_theme(cx),
                    NotificationFilter::All,
                    None,
                    self.swipe.borrow().chips.clone(),
                ))
            }
        }
        cx.update(gpui_kit::init);
        let (window, view) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(360.), px(720.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| View::default()),
            )
            .unwrap()
        });
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let mut state = view.read(cx).swipe.borrow_mut();
            let start = state.chips.bounds().center();
            let max = state.chips.max_offset().x;
            assert!(max > px(0.));
            state.press(start);
            assert!(state.scroll_by(point(px(-300.), px(4.))));
            assert!(state.release());
            assert_eq!(state.chips.offset().x, -max);
            state.press(start);
            assert!(state.scroll_by(point(px(300.), px(1.))));
            assert!(state.release());
            assert_eq!(state.chips.offset().x, px(0.));
            state.press(start);
            assert!(!state.scroll_by(point(px(1.), px(24.))));
            assert!(!state.release());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn desktop_inbox_message_retry_is_clickable(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{
            AppContext, Context, Render, WindowBounds, WindowOptions, test::TestWindowExt,
        };
        #[derive(Default)]
        struct View {
            events: Vec<InboxEvent>,
        }
        impl Render for View {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().flex().flex_col().size_full().child(
                    InboxContent::new(Vec::new(), 0)
                        .loading(false)
                        .message("Could not load notifications. Try again.")
                        .on_event(cx.listener(|view, event, _, _| view.events.push(*event))),
                )
            }
        }
        cx.update(gpui_kit::init);
        let (window, view) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(600.), px(760.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| View::default()),
            )
            .unwrap()
        });
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("notifications-retry").bounds().size.width > px(0.));
            w.click("notifications-retry", cx);
            assert_eq!(view.read(cx).events, vec![InboxEvent::Retry]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn desktop_inbox_keeps_card_and_toolbar_actions_separate(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{
            AppContext, Context, Render, WindowBounds, WindowOptions, test::TestWindowExt,
        };
        #[derive(Default)]
        struct View {
            events: Vec<InboxEvent>,
            actions: Vec<NotificationAction>,
        }
        impl Render for View {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().flex().flex_col().size_full().child(
                    InboxContent::new(vec![row("mention", false)], 1)
                        .has_more(true)
                        .on_event(cx.listener(|view, event, _, _| view.events.push(*event)))
                        .on_action(cx.listener(|view, action, _, _| view.actions.push(*action))),
                )
            }
        }
        cx.update(gpui_kit::init);
        let (window, view) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(600.), px(760.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| View::default()),
            )
            .unwrap()
        });
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("notification-mentions", cx);
            w.click("notification-settings", cx);
            w.click("notification-load-more", cx);
            let id = Uuid::from_u128(900);
            w.click(format!("notification-read-{id}"), cx);
            w.click(format!("notification-open-{id}"), cx);
            w.click(format!("notification-delete-{id}"), cx);
            w.click("notification-close", cx);
            assert_eq!(
                view.read(cx).events,
                vec![
                    InboxEvent::Filter(NotificationFilter::Mentions),
                    InboxEvent::Settings,
                    InboxEvent::LoadMore,
                    InboxEvent::Close
                ]
            );
            assert!(matches!(
                view.read(cx).actions.as_slice(),
                [
                    NotificationAction::Read { read: true, .. },
                    NotificationAction::Open { .. },
                    NotificationAction::Delete(_)
                ]
            ));
        })
        .unwrap();
    }

    #[test]
    fn inbox_shows_elapsed_time_and_groups_notifications_by_local_date() {
        // 2026-12-02 13:00 UTC.
        let now = 1_796_216_400;
        assert_eq!(
            relative_time(Some("2026-12-02T12:55:00Z"), now),
            "5 min ago"
        );
        assert_eq!(relative_time(Some("2026-12-02T09:00:00Z"), now), "4 h ago");
        assert_eq!(
            relative_time(Some("2026-12-01T13:00:00Z"), now),
            "1 day ago"
        );
        assert_eq!(
            relative_time(Some("2026-11-25T13:00:00Z"), now),
            "1 week ago"
        );
        assert_eq!(relative_time(Some("2026-12-02"), now), "");
        assert_eq!(
            date_section(Some("2026-12-02T12:55:00Z"), now, 600),
            "Today"
        );
        assert_eq!(
            date_section(Some("2026-12-01T23:30:00Z"), now, 600),
            "Today"
        );
        assert_eq!(
            date_section(Some("2026-12-01T12:55:00Z"), now, 600),
            "Yesterday"
        );
        assert_eq!(
            date_section(Some("2026-11-26T12:55:00Z"), now, 600),
            "Last 7 days"
        );
        assert_eq!(
            date_section(Some("2026-11-20T12:55:00Z"), now, 600),
            "Older"
        );
    }

    #[test]
    fn filters_use_the_real_kind_and_read_state() {
        assert!(NotificationFilter::All.matches(&row("automation", true)));
        assert!(NotificationFilter::Unread.matches(&row("automation", false)));
        assert!(!NotificationFilter::Unread.matches(&row("automation", true)));
        assert!(NotificationFilter::Mentions.matches(&row("mention", true)));
        assert!(!NotificationFilter::Mentions.matches(&row("automation", false)));
        assert!(NotificationFilter::Assignments.matches(&row("assignment", true)));
        assert!(!NotificationFilter::Assignments.matches(&row("automation", false)));
    }

    #[test]
    fn swipe_snaps_only_after_a_horizontal_drag() {
        let id = Uuid::from_u128(900);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(100.)));
        let mut swipe = InboxSwipe::default();
        swipe.begin();
        swipe.register(id, bounds);

        // A vertical press is a scroll, not a tray gesture.
        assert!(!swipe.press(point(px(10.), px(50.))));
        assert!(!swipe.move_pointer(point(px(12.), px(90.))));
        assert!(!swipe.release());
        assert!(!swipe.is_revealed(id));

        // A rightward drag opens Read and keeps it open at 96.
        swipe.press(point(px(10.), px(50.)));
        assert!(swipe.move_pointer(point(px(80.), px(52.))));
        assert!(swipe.release());
        assert_eq!(swipe.offset(id), 96.);
        assert!(swipe.is_revealed(id));

        swipe.collapse();
        assert_eq!(swipe.offset(id), 0.);

        // A leftward drag opens Delete.
        swipe.press(point(px(200.), px(50.)));
        assert!(swipe.move_pointer(point(px(120.), px(50.))));
        assert!(swipe.release());
        assert_eq!(swipe.offset(id), -96.);

        // Touch pans arrive as deltas; a rightward pan opens Read too.
        swipe.collapse();
        swipe.press(point(px(40.), px(50.)));
        assert!(swipe.scroll_by(point(px(80.), px(0.))));
        assert!(swipe.release());
        assert_eq!(swipe.offset(id), 96.);
    }
}
