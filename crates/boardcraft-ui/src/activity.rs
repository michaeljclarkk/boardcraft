//! Retained board log shared by the desktop panel and mobile sheet.
use boardcraft_client::{BoardLogEntry, BoardLogPage, BoardLogQuery};
use gpui_kit::{
    App, Entity, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Task, Window,
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        label::Label,
        menu::{DropdownMenu, PopupMenuItem},
    },
    div,
    prelude::FluentBuilder,
};
use gpui_kit::{ScrollDelta, ScrollHandle, ScrollSource, TouchPhase, px};
use std::{cell::Cell, collections::HashMap, rc::Rc};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Read {
    Reset,
    Refresh,
    More,
}

#[derive(Clone)]
pub(crate) enum Action {
    Read(Read),
    Filter(BoardLogQuery),
    Controls(&'static str),
    Search,
    Close,
    Export,
    Undo(Uuid),
    Item(Uuid, String),
}

type Listener = Rc<dyn Fn(Action, &mut Window, &mut App)>;

/// Use the server's UTC reading and only measure elapsed time on the device.
#[derive(Clone, Copy)]
pub(crate) struct ActivityClock {
    utc_ms: i64,
    received: web_time::Instant,
}

impl ActivityClock {
    pub(crate) fn from_page(page: &BoardLogPage) -> Option<Self> {
        Some(Self {
            utc_ms: page.server_time_ms?,
            received: web_time::Instant::now(),
        })
    }

    pub(crate) fn now(self) -> i64 {
        self.utc_ms
            .saturating_add(self.received.elapsed().as_millis() as i64)
    }
}

#[derive(Default)]
pub struct ActivityContent {
    clock: Option<ActivityClock>,
    pub(crate) page: BoardLogPage,
    pub(crate) updates: HashMap<
        Uuid,
        (
            Entity<crate::item::updates::Updates>,
            gpui_kit::Subscription,
        ),
    >,
    pub(crate) preview: Option<Entity<crate::groups::files::FilesCell>>,
    pub(crate) query: BoardLogQuery,
    pub(crate) controls: &'static str,
    pub(crate) search_open: bool,
    pub(crate) error: Option<Read>,
    pub(crate) request: Option<Task<()>>,
    pub(crate) debounce: Option<Task<()>>,
    pub(crate) exporting: bool,
    pub(crate) undoing: Option<Uuid>,
    pub(crate) notice: String,
    pull: Rc<Cell<Option<f32>>>,
}

impl ActivityContent {
    pub(crate) fn accept(&mut self, mut page: BoardLogPage, read: Read) {
        if read == Read::More {
            let mut entries = std::mem::take(&mut self.page.entries);
            let mut positions: HashMap<_, _> = entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.id.clone(), i))
                .collect();
            for entry in page.entries {
                let slot = *positions.entry(entry.id.clone()).or_insert(entries.len());
                if slot == entries.len() {
                    entries.push(entry);
                } else {
                    entries[slot] = entry;
                }
            }
            page.entries = entries;
        }
        self.clock = ActivityClock::from_page(&page);
        self.page = page;
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    pub(crate) fn panel<A: IntoElement, F: Fn(Action, &mut Window, &mut App) + 'static>(
        &self,
        title: &str,
        touch: bool,
        search: &Entity<InputState>,
        scroll: &ScrollHandle,
        automation: Option<A>,
        on_action: F,
        cx: &App,
    ) -> impl IntoElement + use<A, F> {
        let send: Listener = Rc::new(on_action);
        let button = |id: &'static str, label: &'static str, action: Action| {
            let send = send.clone();
            let button = Button::new(id)
                .accessibility_label(label)
                .ghost()
                .on_click(move |_, w, cx| send(action.clone(), w, cx));
            if touch {
                button.label(label).large()
            } else {
                let button = button.small().min_h(px(32.));
                match id {
                    "activity-export" => button.icon(IconName::Download).tooltip(label),
                    "activity-search-toggle" => button
                        .icon(IconName::Search)
                        .tooltip("Search / Filter Board"),
                    "activity-refresh" => button.icon(IconName::RefreshCw).tooltip(label),
                    "activity-close" => button.icon(IconName::X).tooltip("Close activity log"),
                    "activity-filter" => button.icon(IconName::Funnel).label(label),
                    "activity-person" => button.icon(IconName::UserRound).label(label),
                    "activity-ai" => button.label(label),
                    "activity-tab" | "activity-viewers" | "activity-updates" => {
                        button.label(label).h(px(40.)).px_4().text_base()
                    }
                    _ => button.label(label),
                }
            }
        };
        let q = &self.query;
        let heading = match q.tab.as_str() {
            _ if touch => "Activity Log".to_string(),
            "viewers" => title.into(),
            "updates" => format!("{title} Updates"),
            _ => format!("{title} Log"),
        };
        let close =
            button("activity-close", "×", Action::Close).accessibility_label("Close activity log");
        let refresh = button("activity-refresh", "Refresh", Action::Read(Read::Refresh))
            .accessibility_label("Refresh activity log");
        let mut body = div()
            .id("activity-log")
            .h_full()
            .role(Role::Region)
            .aria_label("Activity Log")
            .flex()
            .flex_col()
            .when(touch, |d| d.gap_3())
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .when(!touch, |d| {
                        d.min_h(px(58.)).pt(px(16.)).pl(px(8.)).pb(px(4.))
                    })
                    .child(Label::new(heading).text_lg().when(!touch, |d| {
                        d.text_size(px(20.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    }))
                    .child(close),
            );
        if touch {
            if !self.notice.is_empty() {
                body = body.child(Label::new(self.notice.clone()));
            }
        } else {
            let mut tabs = div()
                .flex()
                .items_center()
                .mx_1()
                .h(px(40.))
                .flex_none()
                .border_b_1()
                .border_color(cx.theme().border);
            for (id, tab, label) in [
                ("activity-tab", "", "Activity"),
                ("activity-viewers", "viewers", "Last viewed"),
                ("activity-updates", "updates", "Updates"),
            ] {
                let active = q.tab == tab;
                tabs = tabs.child(
                    button(
                        id,
                        label,
                        Action::Filter(BoardLogQuery {
                            tab: tab.into(),
                            ..Default::default()
                        }),
                    )
                    .when(active, |b| b.border_b_2().border_color(cx.theme().primary)),
                );
            }
            body = body.child(tabs);
            if q.tab.is_empty() {
                let mut ai = q.clone();
                ai.ai_only = !ai.ai_only;
                body = body.children(automation).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .py(px(14.))
                        .pl(px(2.))
                        .pr(px(6.))
                        .child(
                            button("activity-filter", "Filter log", Action::Controls("log")).when(
                                !q.group.is_empty() || !q.column.is_empty() || !q.since.is_empty(),
                                |b| b.bg(cx.theme().accent),
                            ),
                        )
                        .child(
                            button("activity-search-toggle", "Search", Action::Search)
                                .accessibility_label("Search / Filter Board")
                                .when(!q.search.is_empty(), |b| b.bg(cx.theme().accent)),
                        )
                        .child(
                            button("activity-person", "Person", Action::Controls("person"))
                                .when(!q.actor.is_empty(), |b| b.bg(cx.theme().accent)),
                        )
                        .child(
                            button("activity-ai", "AI Powered", Action::Filter(ai))
                                .when(q.ai_only, |b| b.bg(cx.theme().accent)),
                        )
                        .child(div().flex_1())
                        .child(refresh)
                        .child(
                            button(
                                "activity-export",
                                if self.exporting {
                                    "Exporting…"
                                } else {
                                    "Export to Excel"
                                },
                                Action::Export,
                            )
                            .disabled(self.exporting),
                        ),
                );
                if self.search_open {
                    body = body.child(
                        Input::new(search)
                            .id("activity-search")
                            .aria_label("Search activity"),
                    );
                }
                if !self.notice.is_empty() {
                    body = body.child(
                        div()
                            .id("activity-notice")
                            .role(Role::Status)
                            .child(Label::new(self.notice.clone())),
                    );
                }
                if !self.controls.is_empty() {
                    let mut filters = div().flex().flex_wrap().items_center().gap_2();
                    if self.controls == "person" {
                        filters = filters.child(self.choices(
                            "Person",
                            "All people",
                            &q.actor,
                            &self.page.actors,
                            &send,
                        ));
                    } else {
                        filters = filters
                            .child(self.choices("Time", "All time", &q.since, &[], &send))
                            .child(self.choices(
                                "Group",
                                "All groups",
                                &q.group,
                                &self.page.groups,
                                &send,
                            ))
                            .child(self.choices(
                                "Column",
                                "All columns",
                                &q.column,
                                &self.page.columns,
                                &send,
                            ));
                    }
                    body = body.child(
                        filters
                            .child(button(
                                "activity-clear",
                                "Clear",
                                Action::Filter(Default::default()),
                            ))
                            .child(button("activity-done", "Done", Action::Controls(""))),
                    );
                }
            } else if q.tab == "viewers" {
                body = body.child(
                    div()
                        .flex()
                        .justify_between()
                        .child("Name")
                        .child("Last viewed"),
                );
            }
        }
        let pull = self.pull.clone();
        let allow_more = self.page.has_more && self.error.is_none() && self.request.is_none();
        let handle = scroll.clone();
        let listen = send.clone();
        let mut feed = div()
            .id("workspace-scroll")
            .flex_1()
            .min_h_0()
            .track_scroll(scroll)
            .overflow_y_scroll()
            .on_scroll(move |event, window, cx| {
                let offset = handle.offset().y;
                if allow_more && offset < px(0.) && handle.max_offset().y + offset < px(225.) {
                    listen(Action::Read(Read::More), window, cx);
                }
                if touch && event.source == ScrollSource::Touch {
                    match event.touch_phase {
                        TouchPhase::Started => pull.set((offset >= px(0.)).then_some(0.)),
                        TouchPhase::Moved => {
                            if let Some(distance) = pull.get()
                                && let ScrollDelta::Pixels(delta) = event.delta
                            {
                                let d = distance + f32::from(delta.y);
                                pull.set((d >= -10.).then_some(d));
                            }
                        }
                        TouchPhase::Cancelled => pull.set(None),
                        TouchPhase::Ended => {
                            if pull.take().is_some_and(|d| d >= 64.) {
                                listen(Action::Read(Read::Refresh), window, cx);
                            }
                        }
                    }
                }
            });
        let mut section = "";
        let now = self
            .clock
            .map_or_else(crate::inbox::now_millis, ActivityClock::now);
        for entry in &self.page.entries {
            if let Some(post) = &entry.post
                && let Some((updates, _)) = self.updates.get(&post.id)
            {
                feed = feed.child(updates.clone());
                continue;
            }
            if touch && section != entry.local_date {
                section = &entry.local_date;
                feed = feed.child(
                    Label::new(if section == self.page.today {
                        "Today".to_string()
                    } else {
                        section.to_string()
                    })
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
                );
            }
            feed = feed.child(row(entry, &q.tab, touch, now, self.undoing, &send, cx));
        }
        if let Some(read) = self.error {
            feed = feed.child(
                div()
                    .id("activity-error")
                    .role(Role::Alert)
                    .child("Could not load activity. ")
                    .child(button("activity-retry", "Retry", Action::Read(read))),
            );
        } else if self.request.is_some() {
            feed = feed.child(
                div()
                    .id("activity-loading")
                    .role(Role::Status)
                    .child("Loading…"),
            );
        } else if self.page.entries.is_empty() {
            feed = feed.child(Label::new(match q.tab.as_str() {
                "viewers" => "No board visits recorded yet",
                "updates" => "No updates yet",
                _ if q != &BoardLogQuery::default() => "No matching activity",
                _ => "No activity recorded yet",
            }));
        } else if self.page.has_more {
            feed = feed.child(button(
                "activity-older",
                "Load more",
                Action::Read(Read::More),
            ));
        }
        body.child(feed)
    }

    fn choices(
        &self,
        key: &'static str,
        all: &'static str,
        current: &str,
        values: &[String],
        send: &Listener,
    ) -> impl IntoElement + use<> {
        let mut options = vec![(all.to_string(), String::new())];
        let today = &self.page.today;
        if key == "Time" && today.len() == 10 && today.is_ascii() {
            options.extend([
                ("Today".into(), today.clone()),
                ("This month".into(), format!("{}-01", &today[..7])),
                ("This year".into(), format!("{}-01-01", &today[..4])),
            ]);
        } else {
            options.extend(values.iter().map(|v| (v.clone(), v.clone())));
        }
        let label = options
            .iter()
            .find(|(_, v)| v == current)
            .map(|(l, _)| l.as_str())
            .unwrap_or(current);
        let query = self.query.clone();
        let send = send.clone();
        Button::new(key)
            .small()
            .label(format!("{key} · {label}"))
            .child(Icon::new(IconName::ChevronDown).small())
            .dropdown_menu(move |mut menu, _, _| {
                for (label, value) in &options {
                    let mut next = query.clone();
                    match key {
                        "Time" => next.since = value.clone(),
                        "Person" => next.actor = value.clone(),
                        "Group" => next.group = value.clone(),
                        _ => next.column = value.clone(),
                    }
                    let send = send.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .on_click(move |_, w, cx| send(Action::Filter(next.clone()), w, cx)),
                    );
                }
                menu
            })
    }
}

fn age(stamp: &str, now: i64) -> String {
    let Some(at) = crate::inbox::instant_millis(stamp) else {
        return "—".into();
    };
    match now.saturating_sub(at).max(0) / 60_000 {
        0 => "now".into(),
        m @ 1..60 => format!("{m}m"),
        m @ 60..1440 => format!("{}h", m / 60),
        m @ 1440..43200 => format!("{}d", m / 1440),
        m @ 43200..525600 => format!("{}M", m / 43200),
        m => format!("{}y", m / 525600),
    }
}

fn field_icon(kind: &str) -> IconName {
    match kind {
        "status" | "dropdown" => IconName::Rows3,
        "people" => IconName::UserRound,
        "date" | "timeline" | "week" => IconName::Calendar,
        "checkbox" => IconName::SquareCheck,
        "number" | "formula" | "auto_number" | "item_id" => IconName::Hash,
        "connect_boards" | "mirror" => IconName::SquareKanban,
        "files" | "doc" => IconName::File,
        "button" | "extract_info" => IconName::Zap,
        "email" => IconName::Mail,
        "rating" | "vote" => IconName::Heart,
        "text" | "long_text" => IconName::FileText,
        "tags" => IconName::Tag,
        "time_tracking" | "hour" => IconName::Clock,
        "link" => IconName::ExternalLink,
        "location" => IconName::Map,
        "country" | "world_clock" => IconName::Globe,
        _ => IconName::Activity,
    }
}

fn row(
    e: &BoardLogEntry,
    tab: &str,
    touch: bool,
    now: i64,
    undoing: Option<Uuid>,
    send: &Listener,
    cx: &App,
) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let stamp = format!("{} {}", e.local_date, e.local_time);
    let actor = e.actor_name.clone();
    let avatar = div()
        .id("log-actor")
        .tooltip(move |w, cx| {
            gpui_kit::component::tooltip::Tooltip::new(actor.clone()).build(w, cx)
        })
        .size(px(30.))
        .aria_label(e.actor_name.clone())
        .flex_none()
        .rounded_full()
        .bg(gpui_kit::rgb(0x6655a5))
        .text_color(gpui_kit::white())
        .text_xs()
        .flex()
        .items_center()
        .justify_center()
        .child(
            e.actor_name
                .split_whitespace()
                .filter_map(|s| s.chars().next())
                .take(2)
                .collect::<String>()
                .to_uppercase(),
        );
    let time = Label::new(age(&e.occurred_at, now))
        .text_sm()
        .text_color(muted);
    let mut row = div()
        .id(SharedString::from(format!("activity-{}", e.id)))
        .role(Role::ListItem)
        .flex()
        .items_center()
        .gap_2()
        .when(touch, |d| d.py_3())
        .when(!touch, |d| {
            d.py_2()
                .min_h(px(if tab == "viewers" { 41. } else { 56. }))
                .gap(px(6.))
        })
        .border_b_1()
        .border_color(cx.theme().border);
    if tab == "viewers" {
        return row
            .child(avatar)
            .child(Label::new(e.actor_name.clone()))
            .child(div().flex_1())
            .child(time)
            .child(Label::new(stamp).text_sm().text_color(muted));
    }
    let mut target = div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap_1()
        .when(touch, |d| d.flex_1())
        .when(!touch, |d| d.w(gpui_kit::relative(0.28)).overflow_hidden());
    if let Some(item) = e.item_id {
        let send = send.clone();
        let title = e.item_name.clone();
        target = target.child(
            Button::new(SharedString::from(format!("activity-open-{}", e.id)))
                .label(title.clone())
                .tooltip(title.clone())
                .justify_start()
                .w_full()
                .overflow_hidden()
                .small()
                .ghost()
                .on_click(move |_, w, cx| send(Action::Item(item, title.clone()), w, cx)),
        );
    } else if !e.item_name.is_empty() {
        target = target.child(Label::new(e.item_name.clone()));
    }
    if touch {
        target = target.child(Label::new(e.actor_name.clone()).text_sm());
        row = row
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(avatar)
                    .child(time),
            )
            .child(target);
    } else {
        row = row
            .child(
                div()
                    .flex()
                    .items_center()
                    .w(px(52.))
                    .gap(px(2.))
                    .flex_none()
                    .id("log-instant")
                    .aria_label(stamp.clone())
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(stamp.clone()).build(w, cx)
                    })
                    .child(Icon::new(IconName::Clock).small().text_color(muted))
                    .child(time),
            )
            .child(avatar)
            .child(target);
    }
    let label = if !touch && !e.field.is_empty() {
        &e.field
    } else {
        &e.description
    };
    let mut detail = div()
        .flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .when(touch, |d| d.flex_col())
        .when(!touch, |d| d.items_center())
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .overflow_hidden()
                .when(!touch, |d| {
                    d.w(gpui_kit::relative(0.38)).child(
                        Icon::new(field_icon(&e.field_kind))
                            .small()
                            .text_color(muted),
                    )
                })
                .child(
                    Label::new(label.clone())
                        .id("activity-change")
                        .text_sm()
                        .truncate(),
                ),
        );
    if !e.before.is_empty() || !e.after.is_empty() {
        let value = |id: &'static str, v: &str, color: &str| {
            let full = if v.is_empty() { "Empty" } else { v }.to_owned();
            let label = Label::new(if v.is_empty() { "–" } else { v }.to_owned())
                .when(touch || e.field_kind == "status", |d| {
                    d.bg(cx.theme().muted).rounded(px(2.))
                })
                .px(px(3.))
                .py_1()
                .min_w_0()
                .when(!touch, |d| d.w_full().truncate().text_center())
                .text_sm();
            let label = match color.trim_start_matches('#') {
                code if code.len() == 6
                    && let Ok(rgb) = u32::from_str_radix(code, 16) =>
                {
                    label.bg(gpui_kit::rgb(rgb)).text_color(gpui_kit::white())
                }
                _ => label,
            };
            div()
                .id(id)
                .min_w_0()
                .when(!touch, |d| d.flex_1())
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                })
                .child(label)
        };
        detail = detail.child(
            div()
                .flex()
                .when(touch, |d| d.flex_wrap())
                .when(!touch, |d| d.flex_1().min_w_0().overflow_hidden())
                .items_center()
                .gap_1()
                .child(value("previous-value", &e.before, &e.before_color))
                .child(Icon::new(IconName::ChevronRight).small().text_color(muted))
                .child(value("new-value", &e.after, &e.after_color)),
        );
    }
    if let Some(id) = e.undo_id {
        let send = send.clone();
        let caption = if undoing == Some(id) {
            "Undoing…"
        } else if e.undo_status == "undone" {
            "Undone"
        } else {
            "Undo"
        };
        detail = detail.child(
            Button::new(SharedString::from(format!("activity-undo-{id}")))
                .label(caption)
                .small()
                .disabled(undoing.is_some() || e.undo_status != "ready")
                .on_click(move |_, w, cx| send(Action::Undo(id), w, cx)),
        );
        if e.undo_status == "conflict" {
            detail = detail.child(
                Label::new("Changed since this edit")
                    .text_sm()
                    .text_color(muted),
            );
        }
    }
    row.child(detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activity_time_follows_the_database_even_when_the_device_clock_is_wrong() {
        let stamp = "2026-12-17T05:48:00Z";
        let start = crate::inbox::instant_millis(stamp).unwrap();
        let mut log = ActivityContent::default();
        for (read, minutes, expected) in [(Read::Reset, 0, "now"), (Read::Refresh, 7, "7m")] {
            log.accept(
                BoardLogPage {
                    server_time_ms: Some(start + minutes * 60_000),
                    ..Default::default()
                },
                read,
            );
            assert_eq!(age(stamp, log.clock.unwrap().now()), expected);
        }
    }
    #[test]
    fn compact_log_time_uses_the_recorded_instant() {
        let stamp = "2026-12-17T00:00:00Z";
        let start = crate::inbox::instant_millis(stamp).unwrap();
        for (minutes, expected) in [
            (0, "now"),
            (59, "59m"),
            (60, "1h"),
            (1440, "1d"),
            (43200, "1M"),
            (525600, "1y"),
        ] {
            assert_eq!(age(stamp, start + minutes * 60_000), expected);
        }
        assert_eq!(age("", start), "—");
    }
}
