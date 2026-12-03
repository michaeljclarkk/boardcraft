//! Notification inbox presentation shared by every shell.
//!
//! The desktop workspace inbox and the reference mobile app's Notifications page are one
//! screen: the same rows, actions and loaded state, laid out by presentation.
//! Mobile owns a filter, a loaded-row search and a swipe tray; the transport,
//! mark-seen and row data stay with the workspace.
use crate::home::Palette;
use boardcraft_mobile_edit_client::{
    InboxNotification, UserDateFormat, UserPresentation, UserTimeFormat,
};
use gpui_kit::{
    AnyElement, App, Bounds, DispatchPhase, FontWeight, Hsla, InteractiveElement, IntoElement,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, RenderOnce, Role,
    ScrollDelta, ScrollEvent, ScrollSource, SharedString, StatefulInteractiveElement, Styled,
    TestSupportExt, TouchPhase, Window,
    assets::IconName,
    base::ElementExt,
    canvas,
    component::{
        Disableable,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        label::Label,
        menu::{DropdownMenu, PopupMenuItem},
    },
    div, px, rgb,
};
use std::cell::RefCell;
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

/// The four reference filters. The read returns every loaded row, so the app
/// narrows the loaded page exactly as the reference narrows its loaded depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationFilter {
    All,
    Unread,
    Mentions,
    Assignments,
}

impl NotificationFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Unread, Self::Mentions, Self::Assignments];

    /// `NotificationsView`'s chip copy.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Unread => "Unread",
            Self::Mentions => "I was mentioned",
            Self::Assignments => "Assigned to me",
        }
    }

    /// `NotificationInbox.Matches`: server filters keep their own semantics.
    /// Boardcraft currently records automation notifications, so the mention
    /// and assignment filters correctly show the empty state.
    pub fn matches(self, row: &InboxNotification) -> bool {
        match self {
            Self::All => true,
            Self::Unread => row.read_at.is_none(),
            Self::Mentions => row.kind.eq_ignore_ascii_case("mention"),
            Self::Assignments => row.kind.eq_ignore_ascii_case("assignment"),
        }
    }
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

/// Row geometry and the reference's reveal tray. The workspace owns this so a
/// swipe survives a repaint and a stale row cannot keep another row open.
#[derive(Default)]
pub struct InboxSwipe {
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
        let Some(candidate) = &mut self.candidate else {
            return false;
        };
        candidate.pointer = candidate.pointer + delta;
        let total = candidate.pointer - candidate.origin;
        self.advance(total)
    }

    fn advance(&mut self, delta: Point<Pixels>) -> bool {
        let Some(candidate) = &mut self.candidate else {
            return false;
        };
        if !candidate.active {
            // Vertical movement stays a scroll; only a horizontal drag opens
            // the tray. The reference keeps the row button in place.
            if delta.x.abs() <= delta.y.abs() || delta.x.abs() < px(8.) {
                return false;
            }
            candidate.active = true;
        }
        let offset = (f32::from(candidate.start_offset) + f32::from(delta.x))
            .clamp(-SWIPE_REVEAL, SWIPE_REVEAL);
        let id = candidate.id;
        self.revealed = (offset != 0.).then_some((id, offset));
        true
    }

    /// Returns true when the release belongs to a swipe rather than a tap.
    pub fn release(&mut self) -> bool {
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

/// `MobileNotificationRow.TimeAt`: relative under a week, then whole units.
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

/// `UserPresentation.DateSection`: local calendar date, not elapsed hours.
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
            button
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
        inbox.into_any_element()
    }
}

impl InboxContent {
    /// The reference mobile app's Notifications page. The header is fixed; the status,
    /// filters, rows and footer scroll behind the floating tab bar.
    fn render_mobile(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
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
        let mut column = div().flex().flex_col().pb(px(96.));
        // Clear the previous frame's row bounds before this list's rows
        // register again. The canvas is the first child so it prepaints first.
        if let Some(swipe) = &self.swipe {
            column = column.child(swipe_begin(swipe.clone()));
        }
        if let Some(status) = mobile_status(
            p,
            self.message.clone(),
            self.loading,
            self.loaded,
            self.event.as_ref(),
        ) {
            column = column.child(status);
        }
        column = column.child(mobile_chips(p, self.filter, self.event.as_ref()));

        let mut shown = 0usize;
        let mut section: Option<&'static str> = None;
        for row in &self.notifications {
            if !self.filter.matches(row) || !matches_search(row, &term) {
                continue;
            }
            shown += 1;
            let next = date_section(Some(&row.created_at_iso), now, offset);
            if section != Some(next) {
                section = Some(next);
                column = column.child(section_heading(p, next));
            }
            let swipe_offset = self
                .swipe
                .as_ref()
                .map_or(0., |swipe| swipe.borrow().offset(row.id));
            column = column.child(mobile_row(
                p,
                row,
                swipe_offset,
                now,
                self.swipe.as_ref(),
                self.action.as_ref(),
                self.event.as_ref(),
            ));
        }

        if shown == 0
            && let Some(text) = empty_text(self.loaded, self.loading, has_message, &term)
            && !(status_loading && text == "Loading notifications…")
        {
            column = column.child(
                div()
                    .id("mobile-notifications-empty")
                    .test_support()
                    .mx(px(24.))
                    .text_center()
                    .text_size(px(17.))
                    .text_color(p.secondary)
                    .child(text),
            );
        }

        if let Some(swipe) = &self.swipe {
            column = column.child(swipe_events(swipe.clone(), self.event.clone()));
        }

        let scroll = div()
            .id("mobile-notifications-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(column);

        let root = div()
            .id("mobile-notifications")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(p.background)
            .child(header)
            .child(scroll);

        root
    }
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

    let read_all = action.cloned();
    let refresh = event.cloned();
    let read_all_disabled = unread == 0 || disabled;
    let more = Button::new("mobile-notifications-more")
        .ghost()
        .accessibility_label("Notification options")
        .size(px(48.))
        .flex_shrink_0()
        .rounded(px(12.))
        .bg(p.surface)
        .child(div().text_size(px(24.)).text_color(p.foreground).child("⋯"))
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
        });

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

/// Fixed search header: it replaces the title row exactly as the reference does.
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
) -> AnyElement {
    let mut row = div().flex().gap(px(2.));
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
    div()
        .id("mobile-notifications-chips-scroll")
        .mx(px(16.))
        .mt(px(6.))
        .mb(px(4.))
        .rounded(px(12.))
        .bg(p.surface)
        .px(px(4.))
        .overflow_x_scroll()
        .child(row)
        .into_any_element()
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
    now: i64,
    swipe: Option<&Rc<RefCell<InboxSwipe>>>,
    action: Option<&InboxAction>,
    event: Option<&InboxEventListener>,
) -> AnyElement {
    let id = row.id;
    let board = row.board_id;
    let item = row.item_id;
    let unread = row.read_at.is_none();
    let automated = row.kind.eq_ignore_ascii_case("automation");
    let sender = row
        .automation_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(row.title.as_str())
        .to_owned();
    let metadata = metadata(row, now);
    let body = row.message.clone();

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
                .child(sender),
        )
        .child(
            div()
                .truncate()
                .text_size(px(14.))
                .text_color(p.secondary)
                .child(metadata),
        )
        .child(
            div()
                .mt(px(8.))
                .line_clamp(3)
                .text_size(px(17.))
                .text_color(p.foreground)
                .child(body),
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
            .ghost()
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
            .bg(rgb(0x0073EA))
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
        .child(div().text_size(px(24.)).text_color(p.foreground).child("⋯"))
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

fn matches_search(row: &InboxNotification, term: &str) -> bool {
    if term.is_empty() {
        return true;
    }
    [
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

/// `MobileNotificationRow.Context`: an assignment names the board, every other
/// kind prefers the item and falls back to the board.
fn row_context(row: &InboxNotification) -> &str {
    if row.kind.eq_ignore_ascii_case("assignment") && !row.board_name.is_empty() {
        &row.board_name
    } else if !row.item_name.is_empty() {
        &row.item_name
    } else {
        &row.board_name
    }
}

/// Stable per-sender plate color, matching the reference's sender palette.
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
    fn relative_time_and_date_sections_follow_the_reference_clock() {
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
