//! One retained civil-calendar presentation, including the phone's horizontal grid.
use super::super::text_cell::{civil_date, civil_days, civil_key, week_parts};
use super::*;
use boardcraft_mobile_edit_client::{UserWeekStart, VisualItem, VisualQuery, VisualReport};
use gpui_kit::base::{CalendarState as MonthPickerState, CalendarView, Date};
use gpui_kit::component::calendar::Calendar as MonthPicker;
use gpui_kit::component::input::InputEditsEvent;
use gpui_kit::{ScrollStrategy, UniformListScrollHandle, uniform_list};

const NATIVE_LAST_YEAR: i64 = 275760;
const NATIVE_MONTH_COUNT: usize = 3_309_117;
const NATIVE_MONTH_WINDOW: usize = 4096;
const NATIVE_ROW_REMS: f32 = 3.75;
const NATIVE_MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DESKTOP_MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

struct NativeMonthState {
    year: i64,
    month: i64,
    month_input: Entity<InputState>,
    year_input: Entity<InputState>,
    _events: Vec<Subscription>,
    month_scroll: UniformListScrollHandle,
    year_scroll: UniformListScrollHandle,
    // A local origin keeps 60px rows precise near the native picker's maximum year.
    month_origin: usize,
    first_pointer_center: Option<MonthWheel>,
}

#[derive(Clone, Copy, PartialEq)]
enum MonthWheel {
    Month,
    Year,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum DesktopMonthPart {
    #[default]
    Month,
    Year,
}

#[derive(Default)]
pub(super) struct CalendarState {
    pub(super) report: Option<VisualReport>,
    scope: Option<ViewSettings>,
    month: Option<(i64, i64)>,
    initial_today: Option<i64>,
    week_start: Option<UserWeekStart>,
    loading_total: Option<usize>,
    selected: Option<i64>,
    date_page: usize,
    interval_page: usize,
    unscheduled_page: usize,
    unscheduled_open: bool,
    jump_today: bool,
    month_input: Option<Entity<InputState>>,
    _month_events: Vec<Subscription>,
    month_part: DesktopMonthPart,
    month_typeahead_part: DesktopMonthPart,
    month_typeahead: String,
    month_typed_at: Option<web_time::Instant>,
    month_control_focus: Option<FocusHandle>,
    _month_control_events: Vec<Subscription>,
    month_picker: Option<Entity<MonthPickerState>>,
    _picker_events: Option<Subscription>,
    pub(super) month_popup: bool,
    native_month: Option<NativeMonthState>,
    scroll: gpui_kit::ScrollHandle,
}

#[derive(Clone, Copy)]
enum ListPage {
    Selected,
    Unscheduled,
    Interval,
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{
        TestAppContext,
        test::{TestEventExt, TestWindowExt},
    };
    use serde_json::json;

    fn item(id: u128, start: Option<&str>, end: Option<&str>) -> VisualItem {
        serde_json::from_value(json!({"id":Uuid::from_u128(id),"name":format!("Event {id}"),"revision":1,"group_id":"g-a","status_label_id":null,"people":[],"start_date":start,"end_date":end,"color":"#1565c0"})).unwrap()
    }
    fn mount(
        table: &Entity<Table>,
        cards: Vec<VisualItem>,
        week: UserWeekStart,
        w: &mut Window,
        cx: &mut App,
    ) -> Entity<ViewScreen> {
        mount_kind(table, cards, week, ViewKind::Calendar, w, cx)
    }
    fn mount_kind(
        table: &Entity<Table>,
        cards: Vec<VisualItem>,
        week: UserWeekStart,
        kind: ViewKind,
        w: &mut Window,
        cx: &mut App,
    ) -> Entity<ViewScreen> {
        let saved:SavedView=serde_json::from_value(json!({"id":Uuid::from_u128(905),"name":format!("{kind:?}"),"filter":"","shared":false,"owner":Uuid::from_u128(1),"filters":{},"kind":kind,"settings":{"date_column_id":Uuid::from_u128(502)},"revision":1})).unwrap();
        table.update(cx, |table, cx| {
            table.mount_saved_view(&saved, None, None, w, cx)
        });
        let screen = table.read(cx).map_view.clone().unwrap();
        screen.update(cx,|screen,cx|{
            screen.request=None;screen.draft_request=None;screen.draft_loading=false;screen.loading=false;
            let report:VisualReport=serde_json::from_value(json!({"board_id":screen.board,"view_id":screen.view.id,"view_revision":1,"saved_view":screen.view.clone(),"board_revision":1,"matched_items":cards.len(),"cards":cards,"lanes":[],"issues":[],"people_column_id":null,"people_column_name":null,"today":"2024-02-15","time_zone":"Australia/Brisbane","week_start":week})).unwrap();
            screen.accept_calendar_report(screen.generation,Ok(report),w,cx);
        });
        screen
    }
    #[test]
    fn calendar_civil_grid_keeps_42_days_leap_day_and_accepted_week_start() {
        let monday = month_days((2024, 2), UserWeekStart::Monday);
        let sunday = month_days((2024, 2), UserWeekStart::Sunday);
        assert_eq!(civil_key(monday[0]).as_deref(), Some("2024-01-29"));
        assert_eq!(civil_key(sunday[0]).as_deref(), Some("2024-01-28"));
        assert_eq!(monday.len(), 42);
        assert!(monday.contains(&day_key("2024-02-29").unwrap()));
        let low_year = month_days((2, 11), UserWeekStart::Monday);
        assert_eq!(civil_key(low_year[0]).as_deref(), Some("1902-10-27"));
        assert_eq!(civil_key(low_year[41]).as_deref(), Some("1902-12-07"));
        assert_eq!(civil_date(calendar_utc_day(99, 12, 1)), (2000, 1, 1));
        assert_eq!(civil_date(calendar_utc_day(100, -1, 1)), (99, 12, 1));
        assert!(day_key("2023-02-29").is_none());
        assert_eq!(
            item_range(&item(1, Some("2024-03-02"), Some("2024-03-01"))),
            Some((
                day_key("2024-03-02").unwrap(),
                day_key("2024-03-02").unwrap(),
                true
            ))
        );
        assert_eq!(
            item_range(&item(2, Some("2024-02-29"), None)),
            Some((
                day_key("2024-02-29").unwrap(),
                day_key("2024-02-29").unwrap(),
                false
            ))
        );
    }
    #[gpui_kit::test]
    fn calendar_month_controls_and_selected_day_are_shared_and_retained(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(window, gpui_kit::size(px(1100.), px(1500.)));
        cx.update_window(window, |_, w, cx| {
            let screen = mount(
                &table,
                vec![item(1, Some("2024-02-15"), Some("2024-02-17"))],
                UserWeekStart::Monday,
                w,
                cx,
            );
            w.render_frame(cx);
            let today_text = w.find("calendar-today-text").bounds();
            let today_control = w.find("calendar-today").bounds();
            assert!((today_text.size.height - px(16.8)).abs() < px(1.));
            assert!(today_control.size.width >= today_text.size.width + px(12.));
            let today_cell = w.find("calendar-day-2024-02-15").bounds();
            let today_button = w.find("calendar-select-2024-02-15").bounds();
            assert!(
                today_button.size.width < px(40.),
                "Today stays a compact day-number circle"
            );
            assert!(
                today_button.left() >= today_cell.left()
                    && today_button.left() <= today_cell.left() + px(8.),
                "day numbers start at the cell's left padding"
            );
            for day in month_days((2024, 2), UserWeekStart::Monday) {
                assert!(
                    w.find(format!("calendar-day-{}", civil_key(day).unwrap()))
                        .visible()
                );
            }
            w.click("calendar-select-2024-02-15", cx);
            assert_eq!(screen.read(cx).calendar.selected, day_key("2024-02-15"));
            w.click("calendar-select-2024-02-15", cx);
            assert!(screen.read(cx).calendar.selected.is_none());
            w.click("calendar-next-month", cx);
            assert_eq!(screen.read(cx).calendar.month, Some((2024, 3)));
            w.click("calendar-previous-month", cx);
            assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
            w.click("calendar-go-month", cx);
            w.press("left", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.input("7", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.press("right", cx);
        })
        .unwrap();
        cx.run_until_parked();
        for (digit, year) in [("2", 2), ("0", 20), ("2", 202), ("5", 2025)] {
            cx.update_window(window, |_, w, cx| w.input(digit, cx))
                .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, _, cx| {
                let screen = table.read(cx).map_view.clone().unwrap();
                assert_eq!(screen.read(cx).calendar.month, Some((year, 7)));
            })
            .unwrap();
        }
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            assert_eq!(screen.read(cx).calendar.month, Some((2025, 7)));
            w.render_frame(cx);
            w.click("calendar-select-2025-07-10", cx);
            assert_eq!(screen.read(cx).calendar.selected, day_key("2025-07-10"));
            w.render_frame(cx);
            assert_eq!(
                screen.read(cx).calendar.month,
                Some((2025, 7)),
                "rendering and item-return retain the chosen month"
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn calendar_more_opens_complete_100_item_pages_and_warns_about_reversed_ranges(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(window, gpui_kit::size(px(1100.), px(1600.)));
        cx.update_window(window, |_, w, cx| {
            let mut cards: Vec<_> = (1..=105)
                .map(|id| item(id, Some("2024-02-15"), None))
                .collect();
            cards.push(item(106, Some("2024-02-18"), Some("2024-02-17")));
            let screen = mount(&table, cards, UserWeekStart::Sunday, w, cx);
            w.render_frame(cx);
            assert!(w.find("calendar-reversed-ranges").visible());
            assert!(
                w.try_find(format!("calendar-event-2024-02-15-{}", Uuid::from_u128(5)))
                    .is_none()
            );
            let more = w.find("calendar-more-2024-02-15").bounds();
            let cell = w.find("calendar-day-2024-02-15").bounds();
            assert!(more.size.width < px(100.), "+N more remains compact");
            assert!(
                more.left() >= cell.left() && more.left() <= cell.left() + px(8.),
                "+N more starts at the day cell's left padding"
            );
            w.click("calendar-more-2024-02-15", cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-1000.))),
                cx,
            );
            w.click("calendar-selected-next", cx);
            assert_eq!(screen.read(cx).calendar.date_page, 1);
            assert!(
                w.try_find(format!("calendar-selected-row-{}", Uuid::from_u128(1)))
                    .is_none()
            );
            assert!(
                w.find(format!("calendar-selected-row-{}", Uuid::from_u128(105)))
                    .visible()
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn calendar_retains_unscheduled_page_and_clamps_after_a_smaller_report(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(window, gpui_kit::size(px(1100.), px(1500.)));
        cx.update_window(window, |_, w, cx| {
            let screen = mount(
                &table,
                (1..=205).map(|id| item(id, None, None)).collect(),
                UserWeekStart::Monday,
                w,
                cx,
            );
            w.render_frame(cx);
            let disclosure = w.find("calendar-unscheduled-toggle").bounds();
            let section = w.find("calendar-unscheduled").bounds();
            assert!(
                disclosure.size.width < px(300.),
                "the unscheduled disclosure remains compact"
            );
            assert!(
                disclosure.left() >= section.left() && disclosure.left() <= section.left() + px(8.),
                "the disclosure starts at the section's left edge"
            );
            w.click("calendar-unscheduled-toggle", cx);
            w.click("calendar-unscheduled-next", cx);
            assert_eq!(screen.read(cx).calendar.unscheduled_page, 1);
            w.click("calendar-unscheduled-toggle", cx);
            w.click("calendar-unscheduled-toggle", cx);
            assert_eq!(screen.read(cx).calendar.unscheduled_page, 1);
            screen.update(cx, |screen, cx| {
                let mut report = screen.calendar.report.clone().unwrap();
                report.cards.truncate(1);
                report.matched_items = 1;
                screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
            });
            w.render_frame(cx);
            assert_eq!(
                screen.read(cx).calendar.unscheduled_page,
                1,
                "retain the requested page while presentation clamps it"
            );
            assert!(w.try_find("calendar-unscheduled-next").is_none());
            assert!(
                w.find(format!("calendar-unscheduled-row-{}", Uuid::from_u128(1)))
                    .visible()
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn calendar_first_loading_retry_and_old_reports_keep_the_right_census(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(window, |_, w, cx| {
            let screen = mount(
                &table,
                vec![item(1, Some("2024-02-15"), None)],
                UserWeekStart::Monday,
                w,
                cx,
            );
            screen.update(cx, |screen, cx| {
                let saved = screen.calendar.report.take().unwrap();
                screen.loading = true;
                cx.notify();
                screen.calendar.report = Some(saved);
            });
            w.render_frame(cx);
            assert!(w.try_find("calendar-grid").is_none());
            screen.update(cx, |screen, cx| {
                screen.accept_calendar_report(screen.generation, Err(EditError::Conflict), w, cx);
            });
            w.render_frame(cx);
            assert!(w.find("calendar-retry").visible());
            assert!(w.find("calendar-grid").visible());
            screen.update(cx, |screen, cx| {
                let mut stale = screen.calendar.report.clone().unwrap();
                stale.cards.clear();
                screen.accept_calendar_report(screen.generation.wrapping_sub(1), Ok(stale), w, cx);
            });
            assert_eq!(
                screen
                    .read(cx)
                    .calendar
                    .report
                    .as_ref()
                    .unwrap()
                    .cards
                    .len(),
                1
            );
            assert!(screen.read(cx).error.is_some());
            screen.update(cx,|screen,cx|{let mut capped=screen.calendar.report.clone().unwrap();capped.cards.clear();capped.matched_items=50_001;capped.issues=vec!["This view has 50,001 matching items. Apply filters to show at most 50,000 items.".into()];screen.accept_calendar_report(screen.generation,Ok(capped),w,cx);});
            w.render_frame(cx);assert!(w.find("calendar-retry").visible());assert!(w.find("calendar-grid").visible());assert!(w.try_find("calendar-setup").is_none());assert_eq!(screen.read(cx).calendar.report.as_ref().unwrap().cards.len(),1,"a same-scope cap failure never replaces the accepted full census");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn calendar_month_year_popup_selects_all_months_and_preserves_editable_navigation(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        for kind in [ViewKind::Calendar, ViewKind::Timeline, ViewKind::Gantt] {
            for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
                let (window, table) =
                    crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
                let width = if presentation.is_touch() { 360. } else { 1100. };
                cx.simulate_window_resize(window, gpui_kit::size(px(width), px(1000.)));
                if presentation.is_touch() {
                    let screen = cx
                        .update_window(window, |_, w, cx| {
                            table.update(cx, |table, cx| table.set_presentation(presentation, cx));
                            let screen = mount_kind(
                                &table,
                                vec![item(1, Some("2024-02-15"), None)],
                                UserWeekStart::Monday,
                                kind,
                                w,
                                cx,
                            );
                            w.render_frame(cx);
                            assert!(w.find("map-find-dock-overlay").visible());
                            let trigger = w.find("calendar-open-month-picker").bounds();
                            let pan =
                                (trigger.right() - w.viewport_size().width + px(16.)).max(px(0.));
                            screen
                                .read(cx)
                                .calendar
                                .scroll
                                .set_offset(gpui_kit::point(-pan, px(0.)));
                            w.render_frame(cx);
                            let input = w.find("calendar-go-month").bounds();
                            let trigger = w.find("calendar-open-month-picker").bounds();
                            assert!(
                                trigger.left() >= input.left()
                                    && trigger.right() <= input.right()
                                    && trigger.top() >= input.top()
                                    && trigger.bottom() <= input.bottom()
                            );
                            assert!(
                                input.left() >= px(0.) && input.right() <= w.viewport_size().width
                            );
                            w.click_at("calendar-go-month", gpui_kit::point(px(12.), px(14.)), cx);
                            screen
                        })
                        .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        let dialog = w.find("calendar-native-month-dialog").bounds();
                        let viewport = w.viewport_size();
                        let paddings = gpui_kit::component::window_paddings(w);
                        assert!(
                            (dialog.size.width - px(312.)).abs() < px(1.),
                            "{kind:?}: native month dialog width: bounds={dialog:?}, centre={:?}, viewport={viewport:?}, paddings={paddings:?}",
                            dialog.center()
                        );
                        assert!(
                            (dialog.size.height - px(282.)).abs() < px(1.),
                            "{kind:?}: native month dialog height: bounds={dialog:?}, centre={:?}, viewport={viewport:?}, paddings={paddings:?}",
                            dialog.center()
                        );
                        assert!(
                            dialog.left() >= px(0.)
                                && dialog.right() <= w.viewport_size().width
                                && dialog.top() >= px(0.)
                                && dialog.bottom() <= w.viewport_size().height
                        );
                        assert!(
                            (dialog.center().x - viewport.width / 2.).abs() < px(1.),
                            "{kind:?}: native month dialog horizontal centre: bounds={dialog:?}, centre={:?}, viewport={viewport:?}, paddings={paddings:?}",
                            dialog.center()
                        );
                        assert!(
                            (dialog.center().y - viewport.height / 2.).abs() < px(1.),
                            "{kind:?}: native month dialog vertical centre: bounds={dialog:?}, centre={:?}, viewport={viewport:?}, paddings={paddings:?}",
                            dialog.center()
                        );
                        assert!(screen.read(cx).calendar.month_popup);
                        assert!(w.try_find("map-find-dock-overlay").is_none());
                        assert_eq!(w.find("calendar-month-input").value(), Some("Feb"));
                        assert_eq!(w.find("calendar-year-input").value(), Some("2024"));
                        assert!(
                            (w.find("calendar-month-wheel").bounds().size.height - px(180.)).abs()
                                < px(1.)
                        );
                        assert!(
                            (w.find("calendar-year-wheel").bounds().size.height - px(180.)).abs()
                                < px(1.)
                        );
                        let wheel = w.find("calendar-month-wheel").bounds();
                        for (phase, delta, time) in [
                            (TouchPhase::Started, 0., 0),
                            (TouchPhase::Moved, -30., 250),
                            (TouchPhase::Moved, -60., 500),
                            (TouchPhase::Ended, -60., 750),
                        ] {
                            w.dispatch_event(
                                gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                                    id: gpui_kit::TouchId(700),
                                    phase,
                                    position: gpui_kit::point(
                                        wheel.center().x,
                                        wheel.bottom() - px(15.) + px(delta),
                                    ),
                                    predicted_position: None,
                                    force: None,
                                    timestamp: Some(Duration::from_millis(time)),
                                }),
                                cx,
                            );
                            w.render_frame(cx);
                        }
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert_ne!(
                            w.find("calendar-month-input").value(),
                            Some("Feb"),
                            "real wheel drag stages another month"
                        );
                        assert_eq!(
                            screen.read(cx).calendar.month,
                            Some((2024, 2)),
                            "wheel movement is not committed"
                        );
                        w.click("calendar-month-cancel", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(!screen.read(cx).calendar.month_popup);
                        assert!(w.try_find("calendar-native-month-dialog").is_none());
                        assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                        assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                        assert!(w.try_find("map-find-dock-overlay").is_none());
                        w.click("calendar-go-month", cx);
                        w.render_frame(cx);
                        let dialog = w.find("calendar-native-month-dialog").bounds();
                        let outside = gpui_kit::point(dialog.center().x, dialog.bottom() + px(24.));
                        assert!(outside.y < w.viewport_size().height && !dialog.contains(&outside));
                        w.pointer_down(outside, MouseButton::Left, cx);
                        w.pointer_up(outside, MouseButton::Left, cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(w.try_find("calendar-native-month-dialog").is_none());
                        assert!(!screen.read(cx).calendar.month_popup);
                        assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                        assert!(
                            screen.read(cx).calendar.selected.is_none(),
                            "outside dismissal does not click through to the grid"
                        );
                        assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                        assert!(w.try_find("map-find-dock-overlay").is_none());
                        if kind == ViewKind::Calendar {
                            let target = month_days((2024, 2), UserWeekStart::Monday)
                                .into_iter()
                                .find_map(|day| {
                                    let id = format!("calendar-day-{}", civil_key(day).unwrap());
                                    let point = w.find(id.clone()).bounds().origin
                                        + gpui_kit::point(px(20.), px(60.));
                                    (point.x >= px(8.)
                                        && point.x <= w.viewport_size().width - px(8.)
                                        && point.y >= px(0.)
                                        && point.y < w.viewport_size().height - px(80.))
                                    .then_some(id)
                                })
                                .unwrap();
                            w.click_at(target, gpui_kit::point(px(20.), px(60.)), cx);
                        } else {
                            let target = format!("interval-track-{}", Uuid::from_u128(1));
                            let track = w.find(target.clone()).bounds();
                            let x = w.find("interval-pinned-header").bounds().right() + px(8.);
                            assert!(x < w.viewport_size().width - px(8.));
                            w.click_at(
                                target,
                                gpui_kit::point(x - track.left(), track.size.height - px(2.)),
                                cx,
                            );
                        }
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(!screen.read(cx).calendar_month_control_focused(w, cx));
                        assert!(w.find("map-find-dock-overlay").visible());
                        w.click("calendar-go-month", cx);
                        w.render_frame(cx);
                        w.click("calendar-year-input", cx);
                        w.input("2026", cx);
                        w.click("calendar-month-clear", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                        assert!(w.try_find("calendar-native-month-dialog").is_none());
                        assert!(!screen.read(cx).calendar.month_popup);
                        assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                        assert!(w.try_find("map-find-dock-overlay").is_none());
                        w.click("calendar-go-month", cx);
                        w.render_frame(cx);
                        assert_eq!(w.find("calendar-year-input").value(), Some("2024"));
                        w.click("calendar-month-input", cx);
                        w.input("n", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert_eq!(w.find("calendar-month-input").value(), Some("Nov"));
                        assert!(
                            w.find("calendar-month-row-24277").visible(),
                            "typing waits for blur before moving the wheel"
                        );
                        w.input("o", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert_eq!(
                            w.find("calendar-month-input").value(),
                            Some("Nov"),
                            "typing replaces the selected completion suffix"
                        );
                        assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                        w.press("escape", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(w.try_find("calendar-native-month-dialog").is_none());
                        assert!(!screen.read(cx).calendar.month_popup);
                        assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                        assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                        w.click("calendar-go-month", cx);
                        w.render_frame(cx);
                        assert_eq!(w.find("calendar-month-input").value(), Some("Feb"));
                        w.click("calendar-month-row-24278", cx);
                        assert!(table.update(cx, |table, cx| table.dismiss_top(w, cx)));
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(w.try_find("calendar-native-month-dialog").is_none());
                        assert!(!screen.read(cx).calendar.month_popup);
                        assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                        assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                        w.click("calendar-go-month", cx);
                        w.render_frame(cx);
                        w.click("calendar-month-input", cx);
                        w.input("Dec", cx);
                        w.click("calendar-year-input", cx);
                        w.press("enter", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(
                            w.find("calendar-native-month-dialog").visible(),
                            "Enter does not confirm Set"
                        );
                        assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                        assert_eq!(w.find("calendar-month-input").value(), Some("Dec"));
                        w.press("up", cx);
                        w.render_frame(cx);
                        assert_eq!(w.find("calendar-year-input").value(), Some("2023"));
                        w.press("down", cx);
                        w.render_frame(cx);
                        assert_eq!(w.find("calendar-year-input").value(), Some("2024"));
                        w.click("calendar-month-row-24288", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert_eq!(w.find("calendar-month-input").value(), Some("Jan"));
                        assert_eq!(w.find("calendar-year-input").value(), Some("2025"));
                        assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                        w.click("calendar-month-input", cx);
                        w.press("up", cx);
                        w.render_frame(cx);
                        assert_eq!(w.find("calendar-month-input").value(), Some("Dec"));
                        assert_eq!(w.find("calendar-year-input").value(), Some("2024"));
                        w.press("down", cx);
                        w.render_frame(cx);
                        assert_eq!(w.find("calendar-month-input").value(), Some("Jan"));
                        assert_eq!(w.find("calendar-year-input").value(), Some("2025"));
                        w.click("calendar-month-set", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert_eq!(screen.read(cx).calendar.month, Some((2025, 1)));
                        assert!(w.try_find("calendar-native-month-dialog").is_none());
                        assert!(!screen.read(cx).calendar.month_popup);
                        assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                        assert!(w.try_find("map-find-dock-overlay").is_none());
                    })
                    .unwrap();
                    for year in [10000_u128, 275760] {
                        cx.update_window(window, |_, w, cx| {
                            w.click("calendar-go-month", cx);
                        })
                        .unwrap();
                        cx.run_until_parked();
                        cx.update_window(window, |_, w, cx| {
                            w.render_frame(cx);
                            w.click("calendar-year-input", cx);
                            w.input(&year.to_string(), cx);
                            assert_eq!(
                                w.find("calendar-year-input").value(),
                                Some(year.to_string().as_str()),
                                "{kind:?}: requested native year is present before blur"
                            );
                        })
                        .unwrap();
                        cx.run_until_parked();
                        cx.update_window(window, |_, w, cx| {
                            w.click("calendar-month-input", cx);
                        })
                        .unwrap();
                        // Finish the year blur before typing into the other centre.
                        cx.run_until_parked();
                        cx.update_window(window, |_, w, cx| {
                            w.input("Sep", cx);
                            assert_eq!(
                                w.find("calendar-month-input").value(),
                                Some("Sep"),
                                "{kind:?}: requested native month is present before blur"
                            );
                        })
                        .unwrap();
                        cx.run_until_parked();
                        cx.update_window(window, |_, w, cx| {
                            w.click("calendar-year-input", cx);
                        })
                        .unwrap();
                        cx.run_until_parked();
                        cx.update_window(window, |_, w, cx| {
                            w.render_frame(cx);
                            let native = screen.read(cx).calendar.native_month.as_ref().unwrap();
                            assert_eq!(
                                (native.year, native.month),
                                (year as i64, 9),
                                "{kind:?}: native choice after completed field blur: year_input={:?}, month_input={:?}, canonical={:?}, year_focused={}, month_focused={}",
                                native.year_input.read(cx).value(),
                                native.month_input.read(cx).value(),
                                screen.read(cx).calendar.month,
                                native.year_input.read(cx).focus_handle(cx).is_focused(w),
                                native.month_input.read(cx).focus_handle(cx).is_focused(w)
                            );
                            let month = w
                                .find(format!("calendar-month-row-{}", (year - 1) * 12 + 8))
                                .bounds();
                            let year_row =
                                w.find(format!("calendar-year-row-{}", year - 1)).bounds();
                            assert!((month.size.height - px(60.)).abs() < px(1.));
                            assert!(
                                (month.center().y
                                    - w.find("calendar-month-wheel").bounds().center().y)
                                    .abs()
                                    < px(1.)
                            );
                            assert!(
                                (year_row.center().y
                                    - w.find("calendar-year-wheel").bounds().center().y)
                                    .abs()
                                    < px(1.)
                            );
                            if year == 275760 {
                                assert!(w.try_find("calendar-month-row-3309117").is_none());
                                assert!(w.try_find("calendar-year-row-275760").is_none());
                            }
                            assert_eq!(screen.read(cx).calendar.month, Some((2025, 1)));
                            w.click("calendar-month-set", cx);
                        })
                        .unwrap();
                        cx.run_until_parked();
                        cx.update_window(window, |_, w, cx| {
                            w.render_frame(cx);
                            assert!(w.try_find("calendar-native-month-dialog").is_none());
                            assert!(!screen.read(cx).calendar.month_popup);
                            assert_eq!(
                                screen.read(cx).calendar.month,
                                Some((2025, 1)),
                                "native years above9999 never widen the board's date domain"
                            );
                            assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                        })
                        .unwrap();
                    }
                    continue;
                }
                let retained = cx.update_window(window, |_, w, cx| {
                    table.update(cx, |table, cx| table.set_presentation(presentation, cx));
                    let screen = mount_kind(
                        &table,
                        vec![item(1, Some("2024-02-15"), None)],
                        UserWeekStart::Monday,
                        kind,
                        w,
                        cx,
                    );
                    w.render_frame(cx);
                    if presentation.is_touch() {
                        assert!(w.find("map-find-dock-overlay").visible());
                    } else {
                        assert!(w.try_find("map-find-dock-overlay").is_none());
                    }
                    if presentation.is_touch() {
                        let trigger = w.find("calendar-open-month-picker").bounds();
                        let pan = (trigger.right() - w.viewport_size().width + px(16.)).max(px(0.));
                        let offset = screen.read(cx).calendar.scroll.offset();
                        screen.read(cx).calendar.scroll.set_offset(gpui_kit::point(-pan, offset.y));
                        w.render_frame(cx);
                    }
                    let input = w.find("calendar-go-month").bounds();
                    let trigger = w.find("calendar-open-month-picker").bounds();
                    assert!((input.size.width - px(136.)).abs() < px(1.));
                    assert!((input.size.height - px(28.)).abs() < px(1.));
                    assert!(w.find("calendar-open-month-picker").visible());
                    assert!(trigger.left() >= px(0.) && trigger.right() <= w.viewport_size().width
                        && trigger.top() >= px(0.) && trigger.bottom() <= w.viewport_size().height,
                        "{kind:?}/{presentation:?}: month trigger is reachable inside the viewport: {trigger:?}");
                    assert!(trigger.left() >= input.left() && trigger.right() <= input.right()
                        && trigger.top() >= input.top() && trigger.bottom() <= input.bottom(),
                        "{kind:?}/{presentation:?}: trigger {trigger:?} must be inside month input {input:?}");
                    let retained = (
                        screen.read(cx).calendar.month_input.as_ref().unwrap().entity_id(),
                        screen.read(cx).calendar.month_picker.as_ref().unwrap().entity_id(),
                    );
                    w.click("calendar-open-month-picker", cx);
                    retained
                }).unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    let screen = table.read(cx).map_view.clone().unwrap();
                    assert!(w.find("calendar-month-picker").visible());
                    assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                    assert!(w.try_find("map-find-dock-overlay").is_none());
                    w.press("escape", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    let screen = table.read(cx).map_view.clone().unwrap();
                    assert!(!screen.read(cx).calendar.month_popup);
                    assert!(w.try_find("calendar-month-picker").is_none());
                    assert!(
                        screen.read(cx).calendar_month_control_focused(w, cx),
                        "{kind:?}/{presentation:?}: Escape retains focus in the month control"
                    );
                    assert!(w.try_find("map-find-dock-overlay").is_none());
                    if kind == ViewKind::Calendar {
                        let target = month_days((2024, 2), UserWeekStart::Monday)
                            .into_iter()
                            .find_map(|day| {
                                let id = format!("calendar-day-{}", civil_key(day).unwrap());
                                let bounds = w.find(id.clone()).bounds();
                                let point = bounds.origin + gpui_kit::point(px(20.), px(60.));
                                (point.x >= px(8.)
                                    && point.x <= w.viewport_size().width - px(8.)
                                    && point.y >= px(0.)
                                    && point.y < w.viewport_size().height - px(80.))
                                .then_some(id)
                            })
                            .expect("a blank date cell remains reachable after the horizontal pan");
                        w.click_at(target, gpui_kit::point(px(20.), px(60.)), cx);
                    } else {
                        let target = format!("interval-track-{}", Uuid::from_u128(1));
                        let track = w.find(target.clone()).bounds();
                        let x = w.find("interval-pinned-header").bounds().right() + px(8.);
                        assert!(x < w.viewport_size().width - px(8.));
                        let offset = gpui_kit::point(x - track.left(), track.size.height - px(2.));
                        assert!(offset.x >= px(0.) && offset.x < track.size.width);
                        w.click_at(target, offset, cx);
                    }
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    let screen = table.read(cx).map_view.clone().unwrap();
                    assert!(screen.read(cx).calendar.selected.is_none());
                    assert!(
                        !screen.read(cx).calendar_month_control_focused(w, cx),
                        "{kind:?}/{presentation:?}: a blank grid click blurs the month control"
                    );
                    if presentation.is_touch() {
                        assert!(w.find("map-find-dock-overlay").visible());
                    } else {
                        assert!(w.try_find("map-find-dock-overlay").is_none());
                    }
                    w.click("calendar-open-month-picker", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    for month in 1..=12 {
                        assert!(w.find(format!("calendar-month-{month}")).visible());
                    }
                    w.click("calendar-month-7", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    let screen = table.read(cx).map_view.clone().unwrap();
                    assert_eq!(screen.read(cx).calendar.month, Some((2024, 7)));
                    assert!(!screen.read(cx).calendar.month_popup);
                    w.click("calendar-open-month-picker", cx);
                    w.click("calendar-YearToggle", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    w.click("calendar-year-2025", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    let screen = table.read(cx).map_view.clone().unwrap();
                    assert_eq!(screen.read(cx).calendar.month, Some((2025, 7)));
                    w.render_frame(cx);
                    assert_eq!(w.find("calendar-go-month").value(), Some("July 2025"));
                    if screen.read(cx).calendar.month_popup {
                        w.press("escape", cx);
                        w.render_frame(cx);
                    }
                    w.click("calendar-open-month-picker", cx);
                    w.render_frame(cx);
                    assert!(w.find("calendar-month-picker").visible());
                    w.press("escape", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    let screen = table.read(cx).map_view.clone().unwrap();
                    w.render_frame(cx);
                    assert!(!screen.read(cx).calendar.month_popup);
                    assert!(w.try_find("calendar-month-picker").is_none());
                    assert_eq!(screen.read(cx).calendar.month, Some((2025, 7)));
                    let input = screen.read(cx).calendar.month_input.clone().unwrap();
                    let year = input.read(cx).range_to_bounds(&(5..9)).unwrap();
                    w.pointer_down(year.center(), MouseButton::Left, cx);
                    w.pointer_up(year.center(), MouseButton::Left, cx);
                })
                .unwrap();
                cx.run_until_parked();
                for (key, text, year) in [
                    (None, Some("2"), 2),
                    (Some("home"), None, 2),
                    (None, Some("0"), 20),
                    (None, Some("2"), 202),
                    (None, Some("6"), 2026),
                ] {
                    cx.update_window(window, |_, w, cx| {
                        if let Some(key) = key {
                            w.press(key, cx);
                        }
                        if let Some(text) = text {
                            w.input(text, cx);
                        }
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        let screen = table.read(cx).map_view.clone().unwrap();
                        let input = screen.read(cx).calendar.month_input.clone().unwrap();
                        w.render_frame(cx);
                        assert_eq!(screen.read(cx).calendar.month, Some((year, 7)));
                        assert_eq!(input.read(cx).value().as_str(), format!("July {year:04}"));
                        assert_eq!(input.read(cx).selected_range(), 5..9);
                    })
                    .unwrap();
                }
                cx.update_window(window, |_, w, cx| {
                    let screen = table.read(cx).map_view.clone().unwrap();
                    let input = screen.read(cx).calendar.month_input.clone().unwrap();
                    let month = input.read(cx).range_to_bounds(&(0..4)).unwrap();
                    w.pointer_down(month.center(), MouseButton::Left, cx);
                    w.pointer_up(month.center(), MouseButton::Left, cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, _, cx| {
                    let screen = table.read(cx).map_view.clone().unwrap();
                    let input = screen.read(cx).calendar.month_input.clone().unwrap();
                    assert_eq!(input.read(cx).selected_range(), 0..4);
                })
                .unwrap();
                for (key, text, month, range) in [
                    (None, Some("n"), (2026, 11), 0..8),
                    (Some("home"), None, (2026, 11), 0..8),
                    (Some("end"), None, (2026, 11), 0..8),
                    (Some("right"), None, (2026, 11), 9..13),
                    (Some("home"), None, (2026, 11), 9..13),
                    (Some("end"), None, (2026, 11), 9..13),
                    (Some("up"), None, (2027, 11), 9..13),
                    (Some("down"), None, (2026, 11), 9..13),
                    (Some("left"), None, (2026, 11), 0..8),
                    (None, Some("1"), (2026, 1), 0..7),
                    (None, Some("2"), (2026, 12), 0..8),
                    (Some("up"), None, (2026, 1), 0..7),
                    (Some("down"), None, (2026, 12), 0..8),
                    (Some("right"), None, (2026, 12), 9..13),
                    (Some("left"), None, (2026, 12), 0..8),
                    (None, Some("j"), (2026, 1), 0..7),
                    (None, Some("j"), (2026, 6), 0..4),
                    (None, Some("j"), (2026, 7), 0..4),
                    (Some("right"), None, (2026, 7), 5..9),
                    (Some("left"), None, (2026, 7), 0..4),
                    (None, Some("2"), (2026, 2), 0..8),
                    (Some("right"), None, (2026, 2), 9..13),
                    (Some("left"), None, (2026, 2), 0..8),
                    (None, Some("1"), (2026, 1), 0..7),
                    (None, Some("2"), (2026, 12), 0..8),
                    (Some("right"), None, (2026, 12), 9..13),
                    (Some("left"), None, (2026, 12), 0..8),
                    (None, Some("n"), (2026, 11), 0..8),
                ] {
                    cx.update_window(window, |_, w, cx| {
                        if let Some(key) = key {
                            w.press(key, cx);
                        }
                        if let Some(text) = text {
                            w.input(text, cx);
                        }
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        let screen = table.read(cx).map_view.clone().unwrap();
                        let input = screen.read(cx).calendar.month_input.clone().unwrap();
                        w.render_frame(cx);
                        assert_eq!(
                            screen.read(cx).calendar.month,
                            Some(month),
                            "{kind:?}: key={key:?}, text={text:?}"
                        );
                        assert_eq!(
                            input.read(cx).selected_range(),
                            range,
                            "{kind:?}: key={key:?}, text={text:?}"
                        );
                    })
                    .unwrap();
                }
                for (delay, month) in [(999, 11), (1001, 10)] {
                    cx.executor().advance_clock(Duration::from_millis(delay));
                    cx.update_window(window, |_, w, cx| w.input("o", cx))
                        .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, _, cx| {
                        let screen = table.read(cx).map_view.clone().unwrap();
                        assert_eq!(screen.read(cx).calendar.month, Some((2026, month)));
                    })
                    .unwrap();
                }
                for (key, focus, range) in [
                    ("tab", "calendar-go-month", Some(8..12)),
                    ("tab", "calendar-open-month-picker", None),
                    ("tab", "calendar-view-settings", None),
                    ("shift-tab", "calendar-open-month-picker", None),
                    ("shift-tab", "calendar-go-month", Some(8..12)),
                    ("shift-tab", "calendar-go-month", Some(0..7)),
                    ("shift-tab", "calendar-next-month", None),
                    ("tab", "calendar-go-month", Some(0..7)),
                    ("right", "calendar-go-month", Some(8..12)),
                ] {
                    cx.update_window(window, |_, w, cx| w.press(key, cx))
                        .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        let screen = table.read(cx).map_view.clone().unwrap();
                        let input = screen.read(cx).calendar.month_input.clone().unwrap();
                        w.render_frame(cx);
                        if let Some(range) = range {
                            assert!(input.read(cx).focus_handle(cx).is_focused(w));
                            assert_eq!(input.read(cx).selected_range(), range);
                        } else {
                            assert_eq!(w.find(focus).focused(), Some(true));
                            assert!(!input.read(cx).focus_handle(cx).is_focused(w));
                        }
                    })
                    .unwrap();
                }
                for (key, text, month) in [
                    (Some("backspace"), None, (2026, 10)),
                    (None, Some("1"), (1, 10)),
                    (None, Some("0"), (10, 10)),
                    (None, Some("0"), (100, 10)),
                    (None, Some("0"), (1000, 10)),
                    (None, Some("0"), (1000, 10)),
                    (None, Some("x"), (1000, 10)),
                    (Some("left"), None, (1000, 10)),
                    (None, Some("n"), (1000, 11)),
                    (Some("right"), None, (1000, 11)),
                    (None, Some("2"), (2, 11)),
                    (None, Some("0"), (20, 11)),
                    (None, Some("2"), (202, 11)),
                    (None, Some("6"), (2026, 11)),
                ] {
                    cx.update_window(window, |_, w, cx| {
                        if let Some(key) = key {
                            w.press(key, cx);
                        }
                        if let Some(text) = text {
                            w.input(text, cx);
                        }
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, _, cx| {
                        let screen = table.read(cx).map_view.clone().unwrap();
                        let input = screen.read(cx).calendar.month_input.clone().unwrap();
                        assert_eq!(
                            screen.read(cx).calendar.month,
                            Some(month),
                            "{kind:?}: key={key:?}, text={text:?}"
                        );
                        assert_eq!(
                            input.read(cx).value().as_str(),
                            desktop_month_caption(month)
                        );
                    })
                    .unwrap();
                }
                cx.update_window(window, |_, w, cx| {
                    let screen = table.read(cx).map_view.clone().unwrap();
                    w.render_frame(cx);
                    assert_eq!(w.find("calendar-go-month").value(), Some("November 2026"));
                    assert!(screen.read(cx).calendar_month_control_focused(w, cx));
                    assert!(w.try_find("map-find-dock-overlay").is_none());
                    assert_eq!(
                        screen
                            .read(cx)
                            .calendar
                            .month_input
                            .as_ref()
                            .unwrap()
                            .entity_id(),
                        retained.0
                    );
                    assert_eq!(
                        screen
                            .read(cx)
                            .calendar
                            .month_picker
                            .as_ref()
                            .unwrap()
                            .entity_id(),
                        retained.1
                    );
                    w.press("left", cx);
                    w.press("right", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| w.input("2", cx))
                    .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    let screen = table.read(cx).map_view.clone().unwrap();
                    w.render_frame(cx);
                    assert_eq!(screen.read(cx).calendar.month, Some((2, 11)));
                    assert_eq!(w.find("calendar-go-month").value(), Some("November 0002"));
                    if kind == ViewKind::Calendar {
                        assert!(w.find("calendar-day-1902-10-27").visible());
                        let last_day = w.find("calendar-day-1902-12-07");
                        let reveal = (last_day.bounds().bottom() - w.viewport_size().height
                            + px(24.))
                        .max(px(0.));
                        w.scroll(
                            "content-scroll",
                            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), -reveal)),
                            cx,
                        );
                        w.render_frame(cx);
                        let last_day = w.find("calendar-day-1902-12-07");
                        assert!(
                            last_day.visible(),
                            "last day {:?}, viewport {:?}",
                            last_day.bounds(),
                            w.viewport_size()
                        );
                        w.scroll(
                            "content-scroll",
                            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), reveal)),
                            cx,
                        );
                        w.render_frame(cx);
                    }
                    w.click("calendar-next-month", cx);
                    assert_eq!(screen.read(cx).calendar.month, Some((1902, 12)));
                    w.click("calendar-previous-month", cx);
                    assert_eq!(screen.read(cx).calendar.month, Some((1902, 11)));
                })
                .unwrap();
            }
        }
    }

    #[gpui_kit::test]
    fn calendar_mobile_touch_scrolls_the_shared_grid_and_modal_blocks_it(cx: &mut TestAppContext) {
        fn pan(w: &mut Window, start: Point<Pixels>, cx: &mut App) {
            for (phase, dx, time) in [
                (TouchPhase::Started, 0., 0),
                (TouchPhase::Moved, -80., 25),
                (TouchPhase::Moved, -180., 50),
                (TouchPhase::Ended, -180., 75),
            ] {
                w.dispatch_event(
                    gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                        id: gpui_kit::TouchId(94),
                        phase,
                        position: start + gpui_kit::point(px(dx), px(0.)),
                        predicted_position: None,
                        force: None,
                        timestamp: Some(Duration::from_millis(time)),
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
        }
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(window, gpui_kit::size(px(420.), px(900.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            let screen = mount(
                &table,
                vec![item(1, Some("2024-02-15"), None)],
                UserWeekStart::Monday,
                w,
                cx,
            );
            w.render_frame(cx);
            let bounds = w.find("calendar-body-scroll").bounds();
            let parent_y = table.read(cx).scroll.offset().y;
            let toolbar_x = w.find("calendar-today").bounds().left();
            let unscheduled_x = w.find("calendar-unscheduled").bounds().left();
            let grid_x = w.find("calendar-grid").bounds().left();
            assert!(screen.read(cx).calendar.scroll.max_offset().x > px(0.));
            pan(w, bounds.origin + gpui_kit::point(px(300.), px(100.)), cx);
            assert!(screen.read(cx).calendar.scroll.offset().x < px(0.));
            assert!(w.find("calendar-today").bounds().left() < toolbar_x);
            assert!(w.find("calendar-unscheduled").bounds().left() < unscheduled_x);
            assert!(w.find("calendar-grid").bounds().left() < grid_x);
            assert_eq!(table.read(cx).scroll.offset().y, parent_y);
            assert!(screen.read(cx).calendar.selected.is_none());
            screen.update(cx, |screen, cx| {
                screen.open_section(Section::Filters, w, cx)
            });
            w.render_frame(cx);
            let before = screen.read(cx).calendar.scroll.offset();
            let modal = w.find("map-native-settings-sheet").bounds();
            pan(w, modal.origin + gpui_kit::point(px(230.), px(200.)), cx);
            assert_eq!(screen.read(cx).calendar.scroll.offset(), before);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn calendar_layout_switches_date_to_timeline_and_clears_the_optional_end(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut setup_report = None;
        cx.update_window(window, |_, w, cx| {
            let mut columns = crate::groups::columns::tests::snapshot(160);
            columns.columns[0].id = Uuid::from_u128(502);
            columns.columns[0].kind = ColumnKind::Date;
            columns.columns[0].title = "Start".into();
            columns.columns[1].id = Uuid::from_u128(503);
            columns.columns[1].kind = ColumnKind::Timeline;
            columns.columns[1].title = "Schedule".into();
            table.update(cx, |table, _| table.columns.accepted = Some(columns));
            let screen = mount(
                &table,
                vec![item(1, Some("2024-02-15"), None)],
                UserWeekStart::Monday,
                w,
                cx,
            );
            setup_report = screen.read(cx).calendar.report.clone();
            w.render_frame(cx);
            w.click("map-toolbar-settings", cx);
            w.click("view-end-date-column", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                screen.read(cx).settings_snapshot().end_date_column_id,
                Some(Uuid::from_u128(502))
            );
            w.click("view-date-column", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let screen = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                screen.read(cx).settings_snapshot().date_column_id,
                Some(Uuid::from_u128(503))
            );
            assert!(
                screen
                    .read(cx)
                    .settings_snapshot()
                    .end_date_column_id
                    .is_none()
            );
            w.render_frame(cx);
            assert!(w.try_find("view-end-date-column").is_none());
            assert!(w.find("view-color-status-column").visible());
            w.click("map-settings-discard", cx);
            assert_eq!(
                screen.read(cx).settings_snapshot().date_column_id,
                Some(Uuid::from_u128(502))
            );
            assert!(screen.read(cx).draft.is_none());
            screen.update(cx, |screen, cx| {
                screen.request = None;
                screen.loading = false;
                let mut report = setup_report.clone().unwrap();
                report.issues = vec![
                    "The selected Date column is unavailable. Restore it or update the view."
                        .into(),
                ];
                screen.calendar.report = Some(report);
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.find("calendar-setup").visible());
            assert!(w.try_find("calendar-previous-month").is_none());
            assert!(w.try_find("calendar-go-month").is_none());
            assert!(w.try_find("calendar-grid").is_none());
            w.click("calendar-setup", cx);
            assert!(w.find("view-date-column").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn calendar_today_refresh_uses_the_new_accepted_zone_date(cx: &mut TestAppContext) {
        for kind in [ViewKind::Calendar, ViewKind::Timeline, ViewKind::Gantt] {
            for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
                let week_start = if presentation.is_touch() {
                    UserWeekStart::Monday
                } else {
                    UserWeekStart::Sunday
                };
                let (window, table) =
                    crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
                cx.simulate_window_resize(
                    window,
                    gpui_kit::size(
                        px(if presentation.is_touch() { 360. } else { 1100. }),
                        px(900.),
                    ),
                );
                let (screen, saved) = cx.update_window(window, |_, w, cx| {
                    let saved: SavedView = serde_json::from_value(json!({"id":Uuid::from_u128(905),"name":format!("{kind:?}"),"filter":"","shared":false,"owner":Uuid::from_u128(1),"filters":{},"kind":kind,"settings":{"date_column_id":Uuid::from_u128(502)},"revision":1})).unwrap();
                    let columns = serde_json::from_value::<boardcraft_mobile_edit_client::ColumnTable>(json!({
                        "actor_id":Uuid::from_u128(1),"user_presentation":boardcraft_mobile_edit_client::UserPresentation::default().with_calendar_today("2024-02-15".into()).with_calendar_week_start(week_start),
                        "board_revision":1,"can_manage":true,"columns":[{"id":Uuid::from_u128(502),"title":"Date","kind":"date","position":0,"width":150,"revision":1}],"hidden_columns":[],"cells":[]
                    })).unwrap().checked_structure().unwrap();
                    table.update(cx, |table, cx| {
                        table.set_presentation(presentation, cx);
                        table.mount_saved_view(&saved, Some(columns), None, w, cx);
                    });
                    let screen = table.read(cx).map_view.clone().unwrap();
                    screen.update(cx, |screen, _| {
                        screen.request=None; screen.draft_request=None; screen.draft_loading=false; screen.loading=true;
                    });
                    (screen, saved)
                }).unwrap();
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    assert_eq!(
                        screen.read(cx).calendar.month,
                        Some((2024, 2)),
                        "{kind:?}/{presentation:?}: accepted board presentation seeds first paint"
                    );
                    let heading = w.find("calendar-month-heading");
                    assert_eq!(heading.role(), Some(Role::Heading));
                    assert_eq!(heading.label(), Some("February 2024"));
                    assert!(heading.visible());
                    if !presentation.is_touch() {
                        assert_eq!(w.find("calendar-go-month").value(), Some("February 2024"));
                        assert!(w.find("calendar-go-month").visible());
                    }
                    assert!(screen.read(cx).calendar.report.is_none());
                    assert!(w.try_find("calendar-grid").is_none());
                    assert!(w.try_find("interval-grid").is_none());
                    assert_eq!(w.find("calendar-match-count").role(), Some(Role::Status));
                    assert_eq!(
                        w.find("calendar-match-count").label(),
                        Some("Loading all matching items… 0 / 2")
                    );
                    w.click("calendar-previous-month", cx);
                    assert_eq!(screen.read(cx).calendar.month, Some((2024, 1)));
                    w.click("calendar-next-month", cx);
                    w.click("calendar-next-month", cx);
                    assert_eq!(screen.read(cx).calendar.month, Some((2024, 3)));
                    w.click("calendar-today", cx);
                    assert_eq!(
                        screen.read(cx).calendar.month,
                        Some((2024, 2)),
                        "Today is immediate before the first report"
                    );
                    assert!(screen.read(cx).calendar.jump_today);
                    w.click("calendar-next-month", cx);
                    assert!(!screen.read(cx).calendar.jump_today);
                    screen.update(cx, |screen, _| screen.request = None);
                    assert!(screen.read(cx).loading);
                    assert!(screen.read(cx).error.is_none());
                    w.render_frame(cx);
                    if presentation.is_touch() {
                        let field = w.find("calendar-go-month").bounds();
                        let pan = (field.right() - w.viewport_size().width + px(16.)).max(px(0.));
                        screen
                            .read(cx)
                            .calendar
                            .scroll
                            .set_offset(gpui_kit::point(-pan, px(0.)));
                        w.render_frame(cx);
                        w.click("calendar-go-month", cx);
                    } else {
                        let input = screen.read(cx).calendar.month_input.clone().unwrap();
                        let month = input.read(cx).range_to_bounds(&(0..5)).unwrap();
                        w.pointer_down(month.center(), MouseButton::Left, cx);
                        w.pointer_up(month.center(), MouseButton::Left, cx);
                        w.press("up", cx);
                    }
                })
                .unwrap();
                cx.run_until_parked();
                if presentation.is_touch() {
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(w.find("calendar-native-month-dialog").visible());
                        w.click("calendar-month-row-24279", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert!(screen.read(cx).loading);
                        assert!(screen.read(cx).error.is_none());
                        assert!(screen.read(cx).calendar.report.is_none());
                        w.click("calendar-month-set", cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                }
                cx.update_window(window, |_, w, cx| {
                    assert_eq!(screen.read(cx).calendar.month,Some((2024,4)),"manual month control works while loading");
                    assert!(screen.read(cx).loading);
                    assert!(screen.read(cx).error.is_none());
                    assert!(screen.read(cx).calendar.report.is_none());
                    screen.update(cx,|screen,cx| {
                        screen.request=None;
                        screen.accept_calendar_report(screen.generation,Err(EditError::Network),w,cx);
                        screen.calendar.scroll.set_offset(gpui_kit::point(px(0.),px(0.)));
                    });
                    w.render_frame(cx);
                    assert!(screen.read(cx).calendar.report.is_none());
                    assert_eq!(screen.read(cx).calendar.month,Some((2024,4)));
                    assert!(w.find("calendar-error").visible());
                    assert_eq!(w.find("calendar-error").role(),Some(Role::Alert));
                    assert_eq!(w.find("calendar-error").label(),Some("The server could not be reached. Retry when the connection is restored."));
                    assert_eq!(w.find("calendar-month-heading").label(),Some("April 2024"));
                    assert!(w.find("calendar-month-heading").visible());
                    assert!(w.try_find("calendar-unscheduled").is_none());
                    assert!(w.try_find("calendar-no-matching").is_none());
                    assert!(w.try_find("interval-grid").is_none());
                    if kind == ViewKind::Calendar {
                        let grid=w.find("calendar-grid");
                        assert!(grid.visible());
                        assert!((grid.bounds().top()-w.find("calendar-error").bounds().bottom()-rems(0.75).to_pixels(w.rem_size())).abs()<px(1.));
                        let first=if week_start==UserWeekStart::Sunday {"Sun"}else{"Mon"};
                        assert!(w.find(format!("calendar-weekday-{first}")).visible());
                        for day in month_days((2024,4),week_start) {
                            assert_eq!(w.find(format!("calendar-day-{}",civil_key(day).unwrap())).role(),Some(Role::GridCell));
                        }
                    } else { assert!(w.try_find("calendar-grid").is_none()); }
                    w.click("calendar-previous-month",cx);
                    assert_eq!(screen.read(cx).calendar.month,Some((2024,3)));
                    assert!(screen.read(cx).error.is_some());
                    w.click("calendar-next-month",cx);
                    if kind==ViewKind::Calendar {
                        w.click("calendar-select-2024-04-01",cx);
                        w.render_frame(cx);
                        assert_eq!(screen.read(cx).calendar.selected,day_key("2024-04-01"));
                        assert_eq!(w.find("calendar-selected-heading").label(),Some(format!("{} · 0 items",screen.read(cx).calendar_day_caption(day_key("2024-04-01").unwrap())).as_str()));
                    }
                    let retry=w.find("calendar-retry").bounds();
                    let reveal=if retry.right()>w.viewport_size().width-px(16.) {w.viewport_size().width-px(16.)-retry.right()} else if retry.left()<px(16.) {px(16.)-retry.left()} else {px(0.)};
                    if reveal!=px(0.) { w.scroll("calendar-body-scroll",gpui_kit::ScrollDelta::Pixels(gpui_kit::point(reveal,px(0.))),cx); }
                    assert!(w.find("calendar-retry").visible(),"{kind:?}/{presentation:?}: retry={:?}, error={:?}, viewport={:?}, scroll={:?}",w.find("calendar-retry").bounds(),w.find("calendar-error").bounds(),w.viewport_size(),screen.read(cx).calendar.scroll.offset());
                    w.click("calendar-retry",cx);
                    screen.update(cx,|screen,_|screen.request=None);
                    let restore=-screen.read(cx).calendar.scroll.offset().x;
                    if restore!=px(0.) {w.scroll("calendar-body-scroll",gpui_kit::ScrollDelta::Pixels(gpui_kit::point(restore,px(0.))),cx);}
                    assert_eq!(screen.read(cx).calendar.month,Some((2024,4)),"initial failure and Retry retain the chosen month");
                    w.render_frame(cx);
                    assert!(screen.read(cx).loading);
                    assert!(w.try_find("calendar-grid").is_none());
                    screen.update(cx,|screen,cx|screen.accept_calendar_report(screen.generation,Err(EditError::Transport),w,cx));
                    w.render_frame(cx);
                    assert_eq!(w.find("calendar-error").label(),Some("The server returned an incomplete response. Reload accepted data before retrying."));
                    assert!(w.find("calendar-error").visible());
                    assert!(screen.read(cx).calendar.report.is_none());
                    if kind==ViewKind::Calendar { assert!(w.find("calendar-grid").visible()); }
                    let retry=w.find("calendar-retry").bounds();
                    let reveal=if retry.right()>w.viewport_size().width-px(16.) {w.viewport_size().width-px(16.)-retry.right()} else if retry.left()<px(16.) {px(16.)-retry.left()} else {px(0.)};
                    if reveal!=px(0.) {w.scroll("calendar-body-scroll",gpui_kit::ScrollDelta::Pixels(gpui_kit::point(reveal,px(0.))),cx);}
                    assert!(w.find("calendar-retry").visible(),"{kind:?}/{presentation:?}: incomplete retry={:?}, viewport={:?}, scroll={:?}",w.find("calendar-retry").bounds(),w.viewport_size(),screen.read(cx).calendar.scroll.offset());
                    w.click("calendar-retry",cx);
                    screen.update(cx,|screen,_|screen.request=None);
                    let restore=-screen.read(cx).calendar.scroll.offset().x;
                    if restore!=px(0.) {w.scroll("calendar-body-scroll",gpui_kit::ScrollDelta::Pixels(gpui_kit::point(restore,px(0.))),cx);}
                    screen.update(cx,|screen,cx| {
                        screen.request=None;
                        let report:VisualReport=serde_json::from_value(json!({"board_id":screen.board,"view_id":screen.view.id,"view_revision":1,"saved_view":screen.view.clone(),"board_revision":1,"matched_items":1,"cards":[item(1,Some("2024-02-15"),None)],"lanes":[],"issues":[],"people_column_id":null,"people_column_name":null,"today":"2024-02-15","time_zone":"Australia/Brisbane","week_start":if week_start==UserWeekStart::Sunday {UserWeekStart::Monday}else{UserWeekStart::Sunday}})).unwrap();
                        screen.accept_calendar_report(screen.generation,Ok(report),w,cx);
                    });
                    assert_eq!(screen.read(cx).calendar.month,Some((2024,4)),"ordinary first acceptance preserves the user's choice");
                    screen.update(cx,|screen,cx| {
                        screen.accept_calendar_report(screen.generation,Err(EditError::Transport),w,cx);
                        let mut stale=screen.calendar.report.clone().unwrap();stale.today="2024-08-01".into();
                        screen.accept_calendar_report(screen.generation.wrapping_sub(1),Ok(stale),w,cx);
                    });
                    assert_eq!(screen.read(cx).calendar.month,Some((2024,4)),"failure and stale replies preserve the visit month");
                    screen.update(cx,|screen,cx| {
                        screen.calendar_today(w,cx);
                        assert_eq!(screen.calendar.month,Some((2024,2)));
                        screen.request=None;
                        let mut fresh=screen.calendar.report.clone().unwrap();fresh.today="2024-06-12".into();
                        screen.accept_calendar_report(screen.generation,Ok(fresh),w,cx);
                    });
                    assert_eq!(screen.read(cx).calendar.month,Some((2024,6)),"explicit Today follows the fresh accepted date");
                    if kind==ViewKind::Calendar {
                        w.render_frame(cx);
                        w.click("calendar-select-2024-06-12",cx);
                        let selected=screen.read(cx).calendar.selected;
                        let latest_week=screen.read(cx).calendar.report.as_ref().unwrap().week_start;
                        screen.update(cx,|screen,cx| {
                            let mut settings=screen.settings_snapshot();settings.search="brisbane".into();
                            screen.preview_settings(settings,w,cx);screen.request=None;
                            assert!(screen.calendar.report.is_none());
                            screen.accept_calendar_report(screen.generation,Err(EditError::Network),w,cx);
                        });
                        w.render_frame(cx);
                        assert_eq!(screen.read(cx).calendar.month,Some((2024,6)));
                        assert_eq!(screen.read(cx).calendar.initial_today,day_key("2024-06-12"));
                        assert_eq!(screen.read(cx).calendar.week_start,Some(latest_week));
                        assert_eq!(screen.read(cx).calendar.selected,selected);
                        assert!(w.find("calendar-grid").visible());
                        assert!(w.try_find("calendar-unscheduled").is_none());
                        assert!(w.try_find("calendar-no-matching").is_none());
                        assert_eq!(w.find("calendar-selected-heading").label(),Some(format!("{} · 0 items",screen.read(cx).calendar_day_caption(selected.unwrap())).as_str()));
                        let retry=w.find("calendar-retry").bounds();
                        let reveal=if retry.right()>w.viewport_size().width-px(16.) {w.viewport_size().width-px(16.)-retry.right()} else if retry.left()<px(16.) {px(16.)-retry.left()} else {px(0.)};
                        if reveal!=px(0.) {w.scroll("calendar-body-scroll",gpui_kit::ScrollDelta::Pixels(gpui_kit::point(reveal,px(0.))),cx);}
                        assert!(w.find("calendar-retry").visible(),"{kind:?}/{presentation:?}: scope retry={:?}, viewport={:?}, scroll={:?}",w.find("calendar-retry").bounds(),w.viewport_size(),screen.read(cx).calendar.scroll.offset());
                        w.click("calendar-retry",cx);
                        let restore=-screen.read(cx).calendar.scroll.offset().x;
                        if restore!=px(0.) {w.scroll("calendar-body-scroll",gpui_kit::ScrollDelta::Pixels(gpui_kit::point(restore,px(0.))),cx);}
                        screen.update(cx,|screen,cx| {
                            screen.request=None;
                            let report:VisualReport=serde_json::from_value(json!({"board_id":screen.board,"view_id":screen.view.id,"view_revision":1,"saved_view":screen.view.clone(),"board_revision":1,"matched_items":0,"cards":[],"lanes":[],"issues":[],"people_column_id":null,"people_column_name":null,"today":"2024-06-12","time_zone":"Australia/Brisbane","week_start":latest_week})).unwrap();
                            screen.accept_calendar_report(screen.generation,Ok(report),w,cx);
                        });
                        w.render_frame(cx);
                        assert!(w.find("calendar-no-matching").visible());
                        assert!(w.try_find("calendar-grid").is_none());
                    }
                    if kind==ViewKind::Calendar && !presentation.is_touch() {
                        let legacy=serde_json::from_value::<boardcraft_mobile_edit_client::ColumnTable>(json!({"actor_id":Uuid::from_u128(1),"user_presentation":boardcraft_mobile_edit_client::UserPresentation::default().with_calendar_today("2024-02-15".into()),"board_revision":1,"can_manage":true,"columns":[{"id":Uuid::from_u128(502),"title":"Date","kind":"date","position":0,"width":150,"revision":1}],"cells":[]})).unwrap().checked_structure().unwrap();
                        table.update(cx,|table,cx|table.mount_saved_view(&saved,Some(legacy.clone()),None,w,cx));
                        let screen=table.read(cx).map_view.clone().unwrap();
                        screen.update(cx,|screen,cx| {
                            screen.request=None;screen.draft_request=None;screen.draft_loading=false;
                            screen.accept_calendar_report(screen.generation,Err(EditError::Network),w,cx);
                        });
                        w.render_frame(cx);
                        assert_eq!(screen.read(cx).calendar.month,Some((2024,2)));
                        assert!(screen.read(cx).calendar.week_start.is_none());
                        assert!(screen.read(cx).calendar.report.is_none());
                        assert!(w.try_find("calendar-grid").is_none(),"legacy context without week start cannot invent Monday");
                        let mut no_context=legacy;no_context.user_presentation=boardcraft_mobile_edit_client::UserPresentation::default();
                        table.update(cx,|table,cx|table.mount_saved_view(&saved,Some(no_context),None,w,cx));
                        let screen=table.read(cx).map_view.clone().unwrap();
                        screen.update(cx,|screen,_|screen.initialize_date_month(Some("not-a-date"),None,Some(2)));
                        assert!(screen.read(cx).calendar.month.is_none(),"missing/invalid legacy context never invents a device date");
                    }
                }).unwrap();
            }
        }
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(window, |_, w, cx| {
            let screen = mount(
                &table,
                vec![item(1, Some("2024-02-15"), None)],
                UserWeekStart::Monday,
                w,
                cx,
            );
            w.render_frame(cx);
            w.click("calendar-next-month", cx);
            w.click("calendar-today", cx);
            assert!(screen.read(cx).calendar.jump_today);
            screen.update(cx, |screen, cx| {
                let mut report = screen.calendar.report.clone().unwrap();
                report.today = "2024-03-01".into();
                report.time_zone = "Pacific/Kiritimati".into();
                screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
            });
            assert_eq!(screen.read(cx).calendar.month, Some((2024, 3)));
            assert!(!screen.read(cx).calendar.jump_today);
            assert_eq!(
                screen.read(cx).calendar.report.as_ref().unwrap().time_zone,
                "Pacific/Kiritimati"
            );
            w.click("calendar-today", cx);
            assert!(screen.read(cx).calendar.jump_today);
            w.click("calendar-next-month", cx);
            w.click("calendar-select-2024-04-10", cx);
            assert!(!screen.read(cx).calendar.jump_today);
            screen.update(cx, |screen, cx| {
                let mut report = screen.calendar.report.clone().unwrap();
                report.today = "2024-05-01".into();
                screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
            });
            assert_eq!(
                screen.read(cx).calendar.month,
                Some((2024, 4)),
                "a manual choice after Today wins over its delayed refresh"
            );
            assert_eq!(screen.read(cx).calendar.selected, day_key("2024-04-10"));
            assert_eq!(
                screen.read(cx).calendar.report.as_ref().unwrap().today,
                "2024-05-01",
                "the accepted Today highlight still refreshes"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn calendar_peer_definition_refreshes_pristine_controls_and_rejects_stale_or_incoherent_reports(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(window, |_, w, cx| {
            let screen = mount(
                &table,
                vec![item(1, Some("2024-02-15"), None)],
                UserWeekStart::Monday,
                w,
                cx,
            );
            let older = screen.read(cx).calendar.report.clone().unwrap();
            w.render_frame(cx);
            w.click("calendar-select-2024-02-15", cx);
            w.click("map-toolbar-settings", cx);
            screen.update(cx, |screen, cx| {
                let mut peer = screen.calendar.report.clone().unwrap();
                peer.view_revision = 2;
                peer.saved_view.revision = 2;
                let saved = peer.saved_view.settings.as_mut().unwrap();
                saved.date_column_id = Some(Uuid::from_u128(503));
                saved.end_date_column_id = Some(Uuid::from_u128(504));
                saved.status_column_id = Some(Uuid::from_u128(505));
                peer.cards[0].start_date = Some("2024-02-16".into());
                screen.accept_calendar_report(screen.generation, Ok(peer), w, cx);
            });
            assert_eq!(screen.read(cx).view.revision, 2);
            assert_eq!(
                screen.read(cx).settings_snapshot().date_column_id,
                Some(Uuid::from_u128(503))
            );
            assert!(screen.read(cx).draft.is_none());
            assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
            assert_eq!(screen.read(cx).calendar.selected, day_key("2024-02-15"));
            let panel = screen.read(cx).settings.clone().unwrap();
            assert_eq!(panel.read(cx).accepted.revision, 2);
            assert_eq!(panel.read(cx).expected_revision, 2);
            assert_eq!(
                panel
                    .read(cx)
                    .location
                    .read(cx)
                    .selected_value()
                    .copied()
                    .flatten(),
                Some(Uuid::from_u128(503))
            );
            assert_eq!(
                panel
                    .read(cx)
                    .date_end
                    .read(cx)
                    .selected_value()
                    .copied()
                    .flatten(),
                Some(Uuid::from_u128(504))
            );
            screen.update(cx, |screen, cx| {
                assert_eq!(
                    screen.calendar.scope.as_ref(),
                    Some(&screen.settings_snapshot())
                );
                screen.reload(w, cx);
                assert!(screen.calendar.report.is_some());
                assert!(!screen.loading);
                screen.request = None;
                screen.accept_calendar_report(screen.generation, Ok(older), w, cx);
                assert_eq!(screen.view.revision, 2);
                assert_eq!(screen.calendar.report.as_ref().unwrap().view_revision, 2);
                let mut invalid = screen.calendar.report.clone().unwrap();
                invalid.view_revision = 3;
                invalid.saved_view.revision = 3;
                invalid.today = "not a date".into();
                screen.accept_calendar_report(screen.generation, Ok(invalid), w, cx);
                assert_eq!(screen.view.revision, 2);
                let mut invalid = screen.calendar.report.clone().unwrap();
                invalid.saved_view.kind = ViewKind::Kanban;
                screen.accept_calendar_report(screen.generation, Ok(invalid), w, cx);
                assert_eq!(screen.view.revision, 2);
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn calendar_peer_definition_preserves_a_dirty_personal_draft_and_its_review_baseline(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(window, gpui_kit::size(px(1100.), px(1500.)));
        cx.update_window(window, |_, w, cx| {
            let screen = mount(
                &table,
                vec![item(1, Some("2024-02-15"), None)],
                UserWeekStart::Monday,
                w,
                cx,
            );
            screen.update(cx, |screen, cx| {
                let report = screen.calendar.report.clone().unwrap();
                let mut draft = screen.settings_snapshot();
                draft.search = "My retained search".into();
                screen.preview_settings(draft, w, cx);
                screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
            });
            w.render_frame(cx);
            w.click("calendar-select-2024-02-15", cx);
            w.click("map-toolbar-settings", cx);
            let retained = screen.read(cx).draft.clone().unwrap();
            screen.update(cx, |screen, cx| {
                screen.calendar.date_page = 2;
                let mut peer = screen.calendar.report.clone().unwrap();
                peer.view_revision = 2;
                peer.saved_view.revision = 2;
                peer.saved_view.settings.as_mut().unwrap().date_column_id =
                    Some(Uuid::from_u128(503));
                screen.accept_calendar_report(screen.generation, Ok(peer), w, cx);
            });
            assert_eq!(screen.read(cx).view.revision, 2);
            let draft = screen.read(cx).draft.as_ref().unwrap();
            assert_eq!(draft.revision, retained.revision);
            assert_eq!(draft.settings, retained.settings);
            assert_eq!(screen.read(cx).calendar.date_page, 2);
            assert_eq!(screen.read(cx).calendar.selected, day_key("2024-02-15"));
            assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
            let panel = screen.read(cx).settings.clone().unwrap();
            assert_eq!(panel.read(cx).accepted.revision, 2);
            assert_eq!(panel.read(cx).expected_revision, 1);
            assert_eq!(
                panel
                    .read(cx)
                    .location
                    .read(cx)
                    .selected_value()
                    .copied()
                    .flatten(),
                Some(Uuid::from_u128(502))
            );
            w.render_frame(cx);
            assert_eq!(w.find("map-settings-save").disabled(), Some(true));
            w.click("map-settings-review", cx);
            assert!(panel.read(cx).review);
            assert_eq!(
                panel
                    .read(cx)
                    .accepted
                    .settings
                    .as_ref()
                    .unwrap()
                    .date_column_id,
                Some(Uuid::from_u128(503))
            );
            assert_eq!(
                screen.read(cx).settings_snapshot().date_column_id,
                Some(Uuid::from_u128(502))
            );
        })
        .unwrap();
    }

    #[test]
    fn interval_clipping_is_inclusive_for_leap_days_one_day_and_reversed_ranges() {
        let feb = (2024, 2);
        assert_eq!(
            clipped_interval(
                day_key("2024-01-01").unwrap(),
                day_key("2024-03-31").unwrap(),
                feb
            ),
            Some((0, 29, 29))
        );
        assert_eq!(
            clipped_interval(
                day_key("2024-02-29").unwrap(),
                day_key("2024-02-29").unwrap(),
                feb
            ),
            Some((28, 1, 29))
        );
        assert_eq!(
            clipped_interval(
                day_key("2024-01-31").unwrap(),
                day_key("2024-02-02").unwrap(),
                feb
            ),
            Some((0, 2, 29))
        );
        assert_eq!(
            clipped_interval(
                day_key("2024-02-27").unwrap(),
                day_key("2024-03-02").unwrap(),
                feb
            ),
            Some((26, 3, 29))
        );
        assert!(
            clipped_interval(
                day_key("2024-03-01").unwrap(),
                day_key("2024-03-03").unwrap(),
                feb
            )
            .is_none()
        );
        let (start, end, reversed) =
            item_range(&item(1, Some("2024-03-02"), Some("2024-03-01"))).unwrap();
        assert!(reversed);
        assert_eq!(clipped_interval(start, end, (2024, 3)), Some((1, 1, 31)));
    }

    #[gpui_kit::test]
    fn intervals_page_complete_ordered_results_and_keep_axis_for_zero_scheduled(
        cx: &mut TestAppContext,
    ) {
        for kind in [ViewKind::Timeline, ViewKind::Gantt] {
            let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
            cx.update_window(window, |_, w, cx| {
                let screen = mount_kind(
                    &table,
                    (1..=101)
                        .map(|id| item(id, Some("2024-02-15"), None))
                        .collect(),
                    UserWeekStart::Monday,
                    kind,
                    w,
                    cx,
                );
                w.render_frame(cx);
                assert!(w.find("interval-grid").visible());
                assert!(w.try_find("calendar-grid").is_none());
                w.click("calendar-interval-next", cx);
                assert_eq!(screen.read(cx).calendar.interval_page, 1);
                assert!(
                    w.try_find(format!("interval-row-{}", Uuid::from_u128(1)))
                        .is_none()
                );
                assert!(
                    w.find(format!("interval-row-{}", Uuid::from_u128(101)))
                        .visible()
                );
                let bar = w
                    .find(format!("interval-bar-{}", Uuid::from_u128(101)))
                    .bounds();
                let row = w
                    .find(format!("interval-row-{}", Uuid::from_u128(101)))
                    .bounds();
                assert!((w.find("interval-axis").bounds().size.height - px(37.)).abs() < px(1.));
                assert!((row.size.height - px(40.)).abs() < px(1.));
                assert!((bar.size.height - px(25.)).abs() < px(1.));
                assert!((bar.top() - row.top() - px(7.)).abs() < px(1.));
                screen.update(cx, |screen, cx| {
                    let mut report = screen.calendar.report.clone().unwrap();
                    report.cards = vec![item(1, None, None)];
                    report.matched_items = 1;
                    screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
                });
                w.render_frame(cx);
                assert!(w.find("interval-axis").visible());
                assert!(w.try_find("calendar-interval-next").is_none());
                assert_eq!(
                    screen.read(cx).calendar.interval_page,
                    1,
                    "smaller reports clamp presentation without overwriting the requested page"
                );
                screen.update(cx, |screen, cx| {
                    let mut report = screen.calendar.report.clone().unwrap();
                    report.cards = vec![item(1, Some("2024-02-15"), Some("2024-02-14"))];
                    screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
                });
                w.render_frame(cx);
                let count = w.find("interval-scheduled-count").bounds();
                let warning = w.find("calendar-reversed-ranges").bounds();
                let grid = w.find("interval-grid").bounds();
                assert!((count.size.height - px(16.8)).abs() < px(1.));
                assert!((grid.top() - warning.bottom() - px(44.8)).abs() < px(1.));
                w.click("calendar-next-month", cx);
                assert_eq!(screen.read(cx).calendar.interval_page, 0);
            })
            .unwrap();
        }
    }

    #[test]
    fn historical_intervals_keep_the_chosen_start_and_date_utc_next_month() {
        for (month, next, days) in [
            ((1, 1), (1901, 2, 1), 693991),
            ((2, 11), (1902, 12, 1), 693990),
            ((99, 12), (2000, 1, 1), 693991),
            ((100, 1), (100, 2, 1), 31),
        ] {
            let (first, end) = interval_bounds(month);
            assert_eq!(civil_date(first), (month.0, month.1, 1));
            assert_eq!(civil_date(end), next);
            assert_eq!(end - first, days);
            assert_eq!(
                clipped_interval(first - 1, end, month),
                Some((0, days as usize, days as usize))
            );
            assert_eq!(
                clipped_interval(end - 1, end, month),
                Some((days as usize - 1, 1, days as usize))
            );
            assert!(clipped_interval(end, end, month).is_none());
            assert!(clipped_interval(first - 1, first - 1, month).is_none());
        }
    }

    #[gpui_kit::test]
    fn historical_intervals_keep_full_axis_extent_and_render_visible_days_after_panning(
        cx: &mut TestAppContext,
    ) {
        for kind in [ViewKind::Timeline, ViewKind::Gantt] {
            for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
                let (window, table) =
                    crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
                cx.simulate_window_resize(
                    window,
                    gpui_kit::size(
                        px(if presentation.is_touch() { 420. } else { 1100. }),
                        px(1200.),
                    ),
                );
                let screen = cx
                    .update_window(window, |_, w, cx| {
                        table.update(cx, |table, cx| table.set_presentation(presentation, cx));
                        let screen = mount_kind(
                            &table,
                            vec![
                                item(1, Some("0099-12-01"), None),
                                item(2, Some("1999-12-31"), Some("2000-01-01")),
                                item(3, Some("2000-01-01"), None),
                                item(4, Some("0099-11-30"), None),
                                item(5, Some("0099-11-30"), Some("2000-01-01")),
                            ],
                            UserWeekStart::Monday,
                            kind,
                            w,
                            cx,
                        );
                        screen.update(cx, |screen, cx| {
                            screen.commit_desktop_month((99, 12), w, cx)
                        });
                        w.render_frame(cx);
                        let axis = w.find("interval-axis-day-1").bounds();
                        assert!((axis.size.width - px(23.)).abs() < px(1.));
                        assert!(w.try_find("interval-axis-day-100001").is_none());
                        assert!(w.try_find("interval-axis-day-693991").is_none());
                        for id in [1, 2, 5] {
                            assert!(
                                w.try_find(format!("interval-row-{}", Uuid::from_u128(id)))
                                    .is_some()
                            );
                        }
                        for id in [3, 4] {
                            assert!(
                                w.try_find(format!("interval-row-{}", Uuid::from_u128(id)))
                                    .is_none()
                            );
                        }
                        let track = w
                            .find(format!("interval-track-{}", Uuid::from_u128(1)))
                            .bounds();
                        assert!(
                            (track.size.width - px(693991. * 23.)).abs() < px(3.),
                            "{track:?}"
                        );
                        let bar = w
                            .find(format!("interval-bar-{}", Uuid::from_u128(1)))
                            .bounds();
                        assert!((bar.size.width - px(23.)).abs() < px(1.));
                        assert!(screen.read(cx).calendar.scroll.max_offset().x > px(15_000_000.));
                        screen
                    })
                    .unwrap();
                for offset in [
                    px(2_300_000.),
                    screen.read_with(cx, |screen, _| screen.calendar.scroll.max_offset().x),
                ] {
                    cx.update_window(window, |_, w, cx| {
                        let pinned = w.find("interval-pinned-header").bounds();
                        screen.update(cx, |screen, cx| {
                            screen
                                .calendar
                                .scroll
                                .set_offset(gpui_kit::point(-offset, px(0.)));
                            cx.notify();
                        });
                        w.render_frame(cx);
                        let day = if offset == px(2_300_000.) {
                            100001
                        } else {
                            693991
                        };
                        assert!(
                            w.find(format!("interval-axis-day-{day}")).visible(),
                            "{kind:?}/{presentation:?}/{day}"
                        );
                        assert!(w.try_find("interval-axis-day-1").is_none());
                        let after = w.find("interval-pinned-header").bounds();
                        assert!((after.left() - pinned.left()).abs() < px(2.));
                    })
                    .unwrap();
                }
            }
        }
    }

    #[gpui_kit::test]
    fn intervals_native_pan_pins_item_hit_targets_and_retains_month_and_scroll_on_item_open(
        cx: &mut TestAppContext,
    ) {
        for kind in [ViewKind::Timeline, ViewKind::Gantt] {
            let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
            let opened = Rc::new(RefCell::new(Vec::new()));
            let events = opened.clone();
            let _subscription = cx.update(|cx| {
                cx.subscribe(&table, move |_, event: &OpenItem, _| {
                    events.borrow_mut().push(event.item)
                })
            });
            cx.simulate_window_resize(window, gpui_kit::size(px(420.), px(900.)));
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(UiPresentation::Mobile, cx)
                });
                let screen = mount_kind(
                    &table,
                    vec![
                        item(1, Some("2024-01-01"), Some("2024-03-31")),
                        item(2, Some("2024-01-01"), Some("2024-03-31")),
                        item(3, Some("2024-02-20"), Some("2024-02-19")),
                        item(4, None, None),
                    ],
                    UserWeekStart::Monday,
                    kind,
                    w,
                    cx,
                );
                w.render_frame(cx);
                let title = w
                    .find(format!("interval-title-{}", Uuid::from_u128(2)))
                    .bounds();
                let header = w.find("interval-pinned-header").bounds();
                let toolbar = w.find("calendar-today").bounds().left();
                let body_width = w.find("board-calendar-view").bounds().size.width;
                assert!((body_width - px(740.)).abs() < px(1.));
                assert!(screen.read(cx).calendar.scroll.max_offset().x > px(600.));
                let row = w
                    .find(format!("interval-row-{}", Uuid::from_u128(1)))
                    .bounds();
                let parent_y = table.read(cx).scroll.offset().y;
                for gesture in 0..3 {
                    for (phase, dx, time) in [
                        (TouchPhase::Started, 0., 0),
                        (TouchPhase::Moved, -100., 25),
                        (TouchPhase::Moved, -250., 50),
                        (TouchPhase::Ended, -250., 75),
                    ] {
                        w.dispatch_event(
                            gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                                id: gpui_kit::TouchId(95 + gesture),
                                phase,
                                position: gpui_kit::point(px(330. + dx), row.top() + px(18.)),
                                predicted_position: None,
                                force: None,
                                timestamp: Some(Duration::from_millis(100 * gesture + time)),
                            }),
                            cx,
                        );
                        w.render_frame(cx);
                    }
                }
                assert!(screen.read(cx).calendar.scroll.offset().x < px(-600.));
                let pinned = w
                    .find(format!("interval-title-{}", Uuid::from_u128(2)))
                    .bounds();
                assert!((pinned.left() - title.left()).abs() < px(1.));
                assert!((pinned.size.width - px(260.)).abs() < px(1.));
                assert!(
                    (w.find("interval-pinned-header").bounds().left() - header.left()).abs()
                        < px(1.)
                );
                assert!(w.find("calendar-today").bounds().left() < toolbar);
                assert_eq!(table.read(cx).scroll.offset().y, parent_y);
                let far_axis = w.find("interval-axis-day-29").bounds();
                assert!(far_axis.left() < w.viewport_size().width && far_axis.right() > px(260.));
                let bar = w
                    .find(format!("interval-bar-{}", Uuid::from_u128(1)))
                    .bounds();
                w.click_at(
                    format!("interval-bar-{}", Uuid::from_u128(1)),
                    gpui_kit::point(px(350.) - bar.left(), px(12.)),
                    cx,
                );
                w.click_at(
                    format!("interval-title-{}", Uuid::from_u128(2)),
                    gpui_kit::point(px(16.), pinned.size.height / 2.),
                    cx,
                );
                w.render_frame(cx);
                assert!(screen.read(cx).calendar.scroll.offset().x < px(-600.));
                assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                assert!(
                    w.find(format!("interval-reversed-{}", Uuid::from_u128(3)))
                        .visible()
                );
                let warning = w
                    .find(format!("interval-reversed-{}", Uuid::from_u128(3)))
                    .bounds();
                let warning_column = w
                    .find(format!("interval-title-{}", Uuid::from_u128(3)))
                    .bounds();
                assert!(warning.left() > warning_column.left() + px(12.));
                assert!(warning.right() < warning_column.left() + warning_column.size.width / 2.);
                assert!((warning.size.width - px(13.)).abs() < px(1.));
                assert_eq!(
                    w.find(format!("interval-reversed-{}", Uuid::from_u128(3)))
                        .label(),
                    Some("End date precedes start date")
                );
            })
            .unwrap();
            cx.run_until_parked();
            assert_eq!(
                opened.borrow().as_slice(),
                &[Uuid::from_u128(1), Uuid::from_u128(2)],
                "bar and pinned title activate only their own semantic item links"
            );
        }
    }

    #[gpui_kit::test]
    fn intervals_reuse_draft_peer_review_and_retry_without_losing_the_requested_page(
        cx: &mut TestAppContext,
    ) {
        for kind in [ViewKind::Timeline, ViewKind::Gantt] {
            let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
            cx.update_window(window, |_, w, cx| {
                let screen = mount_kind(
                    &table,
                    vec![item(1, Some("2024-02-15"), None), item(2, None, None)],
                    UserWeekStart::Monday,
                    kind,
                    w,
                    cx,
                );
                screen.update(cx, |screen, cx| {
                    let report = screen.calendar.report.clone().unwrap();
                    let mut draft = screen.settings_snapshot();
                    draft.search = "My interval draft".into();
                    screen.preview_settings(draft, w, cx);
                    screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
                    screen.calendar.interval_page = 1;
                });
                w.render_frame(cx);
                w.click("calendar-view-settings", cx);
                screen.update(cx, |screen, cx| {
                    let mut report = screen.calendar.report.clone().unwrap();
                    report.view_revision = 2;
                    report.saved_view.revision = 2;
                    report.saved_view.settings.as_mut().unwrap().date_column_id =
                        Some(Uuid::from_u128(503));
                    screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
                });
                let panel = screen.read(cx).settings.clone().unwrap();
                assert_eq!(panel.read(cx).accepted.revision, 2);
                assert_eq!(panel.read(cx).expected_revision, 1);
                assert_eq!(
                    screen.read(cx).settings_snapshot().date_column_id,
                    Some(Uuid::from_u128(502))
                );
                assert_eq!(screen.read(cx).draft.as_ref().unwrap().revision, 1);
                assert_eq!(screen.read(cx).calendar.interval_page, 1);
                w.render_frame(cx);
                w.click("map-settings-review", cx);
                assert!(panel.read(cx).review);
                w.press("escape", cx);
                // Close the existing panel without rebasing its personal preview.
                screen.update(cx, |screen, cx| {
                    screen.finish_settings(w, cx);
                    screen.accept_calendar_report(
                        screen.generation,
                        Err(EditError::Transport),
                        w,
                        cx,
                    );
                });
                w.render_frame(cx);
                assert!(w.find("calendar-retry").visible());
                assert!(w.find("interval-grid").visible());
                assert_eq!(screen.read(cx).calendar.interval_page, 1);
                w.click("calendar-retry", cx);
                screen.update(cx, |screen, cx| {
                    let report = screen.calendar.report.clone().unwrap();
                    screen.accept_calendar_report(screen.generation, Ok(report), w, cx);
                });
                assert!(screen.read(cx).error.is_none());
                assert_eq!(screen.read(cx).calendar.month, Some((2024, 2)));
                assert_eq!(screen.read(cx).calendar.interval_page, 1);
                w.click("calendar-next-month", cx);
                assert_eq!(screen.read(cx).calendar.interval_page, 0);
            })
            .unwrap();
        }
    }
}

fn day_key(value: &str) -> Option<i64> {
    let (year, month, day) = week_parts(value)?;
    Some(civil_days(year, month, day))
}
fn month_name((year, month): (i64, i64)) -> String {
    let name = DESKTOP_MONTH_NAMES[(month - 1) as usize];
    format!("{name} {year}")
}
fn desktop_month_caption((year, month): (i64, i64)) -> String {
    format!("{} {year:04}", DESKTOP_MONTH_NAMES[month as usize - 1])
}
fn calendar_utc_day(year: i64, zero_based_month: i64, day: i64) -> i64 {
    let year = if (0..=99).contains(&year) {
        year + 1900
    } else {
        year
    };
    civil_days(
        year + zero_based_month.div_euclid(12),
        zero_based_month.rem_euclid(12) + 1,
        1,
    ) + day
        - 1
}
fn month_days((year, month): (i64, i64), week: UserWeekStart) -> [i64; 42] {
    let first = calendar_utc_day(year, month - 1, 1);
    let offset = match week {
        UserWeekStart::Monday => (first + 3).rem_euclid(7),
        UserWeekStart::Sunday => (first + 4).rem_euclid(7),
    };
    std::array::from_fn(|index| first - offset + index as i64)
}
fn item_range(item: &VisualItem) -> Option<(i64, i64, bool)> {
    let start = day_key(item.start_date.as_deref()?)?;
    let end = item.end_date.as_deref().and_then(day_key).unwrap_or(start);
    Some((start, end.max(start), end < start))
}
fn clipped_interval(start: i64, end: i64, month: (i64, i64)) -> Option<(usize, usize, usize)> {
    let (first, next) = interval_bounds(month);
    if start >= next || end < first {
        return None;
    }
    Some((
        (start - first).max(0) as usize,
        (end.min(next - 1) - start.max(first) + 1) as usize,
        (next - first) as usize,
    ))
}
fn interval_bounds((year, month): (i64, i64)) -> (i64, i64) {
    // An input's selected month keeps its civil year. Source shiftMonth uses
    // Date.UTC, which remaps years 0..99 before normalizing the next month.
    (civil_days(year, month, 1), calendar_utc_day(year, month, 1))
}
fn interval_radius(gantt: bool) -> gpui_kit::Rems {
    rems(if gantt { 0.1875 } else { 0.75 })
}
pub(super) fn grouped_number(value: usize) -> String {
    let digits = value.to_string();
    let mut formatted = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}

impl ViewScreen {
    pub(in crate::groups) fn initialize_date_month(
        &mut self,
        today: Option<&str>,
        week_start: Option<UserWeekStart>,
        loading_total: Option<usize>,
    ) {
        if !self.is_date_view() {
            return;
        }
        let today = today.and_then(day_key);
        if self.calendar.initial_today.is_none() {
            self.calendar.initial_today = today;
        }
        if self.calendar.week_start.is_none() {
            self.calendar.week_start = week_start;
        }
        if self.calendar.month.is_none()
            && let Some(today) = today
        {
            let (year, month, _) = civil_date(today);
            self.calendar.month = Some((year, month));
        }
        if self.calendar.loading_total.is_none() {
            self.calendar.loading_total = loading_total;
        }
    }
    pub(super) fn read_calendar(
        &mut self,
        delay: Duration,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = self.settings_snapshot();
        if self
            .calendar
            .scope
            .as_ref()
            .is_some_and(|previous| previous != &scope)
        {
            self.calendar.report = None;
            self.calendar.date_page = 0;
            self.calendar.interval_page = 0;
        }
        self.calendar.scope = Some(scope);
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.loading = self.calendar.report.is_none();
        self.error = None;
        self.request = None;
        let (binding, board, view) = (self.binding.clone(), self.board, self.view.id);
        let query = self
            .draft
            .as_ref()
            .map_or_else(VisualQuery::saved, |draft| {
                VisualQuery::preview(draft.settings.clone())
            });
        self.request = Some(cx.spawn_in(w, async move |screen, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let report = session::read_visual_report(
                &binding,
                board,
                view,
                &query,
                cx.background_executor(),
            )
            .await;
            let _ = screen.update_in(cx, |screen, w, cx| {
                screen.accept_calendar_report(generation, report, w, cx)
            });
        }));
        cx.notify();
    }
    fn accept_calendar_report(
        &mut self,
        generation: u64,
        report: Result<VisualReport, EditError>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.generation != generation {
            return;
        }
        self.request = None;
        self.loading = false;
        if let Ok(report) = &report
            && day_key(&report.today).is_none()
        {
            self.error =
                Some("The calendar date is unavailable. Retry view to load it again.".into());
            cx.notify();
            return;
        }
        let previous = self.settings_snapshot();
        if let Ok(report) = &report {
            if !self.accept_visual_definition(report, w, cx) {
                cx.notify();
                return;
            }
        }
        if previous != self.settings_snapshot() {
            self.calendar.date_page = 0;
            self.calendar.interval_page = 0;
        }
        match report {
            Ok(report)
                if report.board_id == self.board
                    && report.view_id == self.view.id
                    && report.matched_items > 50_000 =>
            {
                self.error = Some(if report.issues.is_empty() {
                    "This view exceeds 50,000 matching items. Apply filters before displaying it."
                        .into()
                } else {
                    report.issues.join(" ")
                });
            }
            Ok(report) if report.board_id == self.board && report.view_id == self.view.id => {
                self.error = None;
                let Some(today) = day_key(&report.today) else {
                    self.error = Some(
                        "The calendar date is unavailable. Retry view to load it again.".into(),
                    );
                    cx.notify();
                    return;
                };
                self.calendar.initial_today = Some(today);
                self.calendar.week_start = Some(report.week_start);
                if self.calendar.month.is_none() || self.calendar.jump_today {
                    let (year, month, _) = civil_date(today);
                    self.calendar.month = Some((year, month));
                    self.calendar.selected = None;
                    self.calendar.date_page = 0;
                    self.calendar.interval_page = 0;
                    self.calendar.jump_today = false;
                }
                self.calendar.report = Some(report);
                self.calendar.scope = Some(self.settings_snapshot());
                self.sync_calendar_month(w, cx);
            }
            Ok(_) => {
                self.error =
                    Some("Calendar data is unavailable. Retry view to load it again.".into())
            }
            Err(error) => {
                self.error=Some(match &error {
                    EditError::Network => "The server could not be reached. Retry when the connection is restored.".into(),
                    EditError::Transport => "The server returned an incomplete response. Reload accepted data before retrying.".into(),
                    EditError::ViewValidation(reason)=>reason.message().into(),
                    _=>"Could not load all matching items. Your settings and previous calendar are kept.".into()
                });
                if matches!(
                    error,
                    EditError::SessionRejected | EditError::PermissionDenied | EditError::Missing
                ) {
                    let _ = self.owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
                }
            }
        }
        cx.notify();
    }
    fn ensure_calendar_month(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.calendar.month_control_focus.is_none() {
            let focus = cx.focus_handle().tab_stop(false);
            self.calendar._month_control_events = vec![
                cx.on_focus_in(&focus, w, |_, _, cx| cx.notify()),
                cx.on_focus_out(&focus, w, |_, _, _, cx| cx.notify()),
            ];
            self.calendar.month_control_focus = Some(focus);
        }
        if self.presentation.is_touch() || self.calendar.month_input.is_some() {
            return;
        }
        let value = self
            .calendar
            .month
            .map_or(String::new(), desktop_month_caption);
        let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
        let focus_events = cx.subscribe_in(&input, w, |screen, _, event, w, cx| {
            if matches!(event, InputEvent::Focus) {
                if w.last_input_was_keyboard() {
                    screen.calendar.month_part = if w.modifiers().shift {
                        DesktopMonthPart::Year
                    } else {
                        DesktopMonthPart::Month
                    };
                }
                screen.select_desktop_month_part(cx);
            }
            if matches!(event, InputEvent::Blur) {
                screen.calendar.month_typeahead.clear();
                screen.calendar.month_typed_at = None;
            }
            if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                cx.notify();
            }
        });
        let edit_events =
            cx.subscribe_in(&input, w, |screen, _, event: &InputEditsEvent, w, cx| {
                for (edit, after) in event.edits() {
                    let replacement = after.slice(edit.start_byte..edit.new_end_byte).to_string();
                    let separator = after.to_string().find(' ').unwrap_or(after.len());
                    let part = if edit.start_byte <= separator {
                        DesktopMonthPart::Month
                    } else {
                        DesktopMonthPart::Year
                    };
                    screen.edit_desktop_month_part(part, &replacement, w, cx);
                }
            });
        let owner = cx.weak_entity();
        let key_events = cx.intercept_keystrokes(move |event, w, cx| {
            let _ = owner.update(cx, |screen, cx| {
                screen.desktop_month_key(&event.keystroke, w, cx)
            });
        });
        self.calendar.month_input = Some(input);
        self.calendar._month_events = vec![focus_events, edit_events, key_events];
        let picker = cx.new(|cx| MonthPickerState::new(w, cx).year_range((1, 10000)));
        let events = cx.observe_in(&picker, w, |screen, picker, w, cx| {
            if !screen.calendar.month_popup {
                return;
            }
            let picker = picker.read(cx);
            if picker.view() == CalendarView::Day {
                screen.calendar.jump_today = false;
                screen.calendar.month =
                    Some((picker.current_year() as i64, picker.current_month() as i64));
                screen.calendar.selected = None;
                screen.calendar.date_page = 0;
                screen.calendar.interval_page = 0;
                screen.calendar.month_popup = false;
                screen.sync_calendar_month(w, cx);
            }
            cx.notify();
        });
        self.calendar.month_picker = Some(picker);
        self.calendar._picker_events = Some(events);
    }
    fn select_desktop_month_part(&self, cx: &mut Context<Self>) {
        if let (Some(input), Some((_, month))) = (&self.calendar.month_input, self.calendar.month) {
            let length = DESKTOP_MONTH_NAMES[month as usize - 1].len();
            let range = match self.calendar.month_part {
                DesktopMonthPart::Month => 0..length,
                DesktopMonthPart::Year => length + 1..length + 5,
            };
            input.update(cx, |input, cx| input.set_selected_range(range, cx));
        }
    }
    fn commit_desktop_month(&mut self, month: (i64, i64), w: &mut Window, cx: &mut Context<Self>) {
        if self.calendar.month != Some(month) {
            self.calendar.month = Some(month);
            self.calendar.jump_today = false;
            self.calendar.selected = None;
            self.calendar.date_page = 0;
            self.calendar.interval_page = 0;
        }
        self.sync_calendar_month(w, cx);
        cx.notify();
    }
    fn edit_desktop_month_part(
        &mut self,
        part: DesktopMonthPart,
        replacement: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.presentation.is_touch() {
            return;
        }
        let now = cx.background_executor().now();
        if self.calendar.month_typeahead_part != part
            || self
                .calendar
                .month_typed_at
                .is_none_or(|last| now.duration_since(last) > Duration::from_secs(1))
        {
            self.calendar.month_typeahead.clear();
        }
        self.calendar.month_typeahead_part = part;
        self.calendar.month_typed_at = Some(now);
        if replacement.is_empty() {
            self.calendar.month_typeahead.clear();
        }
        for character in replacement.chars() {
            let Some((year, month)) = self.calendar.month else {
                break;
            };
            let next = match part {
                DesktopMonthPart::Year if character.is_ascii_digit() => {
                    self.calendar.month_typeahead.push(character);
                    self.calendar
                        .month_typeahead
                        .parse::<i64>()
                        .ok()
                        .filter(|year| (1..=9999).contains(year))
                        .map(|year| (year, month))
                }
                DesktopMonthPart::Month if character.is_ascii_digit() => {
                    if !self
                        .calendar
                        .month_typeahead
                        .chars()
                        .all(|ch| ch.is_ascii_digit())
                    {
                        self.calendar.month_typeahead.clear();
                    }
                    self.calendar.month_typeahead.push(character);
                    self.calendar
                        .month_typeahead
                        .parse::<i64>()
                        .ok()
                        .filter(|month| (1..=12).contains(month))
                        .map(|month| (year, month))
                }
                DesktopMonthPart::Month if character.is_ascii_alphabetic() => {
                    let character = character.to_ascii_lowercase();
                    let repeated = self.calendar.month_typeahead == character.to_string();
                    if !self
                        .calendar
                        .month_typeahead
                        .chars()
                        .all(|ch| ch.is_ascii_alphabetic())
                    {
                        self.calendar.month_typeahead.clear();
                    }
                    if !repeated {
                        self.calendar.month_typeahead.push(character);
                    }
                    let candidates: Vec<usize> = DESKTOP_MONTH_NAMES
                        .iter()
                        .enumerate()
                        .filter_map(|(index, name)| {
                            name.to_ascii_lowercase()
                                .starts_with(&self.calendar.month_typeahead)
                                .then_some(index)
                        })
                        .collect();
                    let index = if self.calendar.month_typeahead.len() == 1 {
                        candidates
                            .iter()
                            .copied()
                            .find(|index| *index + 1 > month as usize)
                            .or_else(|| candidates.first().copied())
                    } else {
                        candidates.first().copied()
                    };
                    index.map(|index| (year, index as i64 + 1))
                }
                _ => None,
            };
            if let Some(next) = next {
                self.commit_desktop_month(next, w, cx);
            }
        }
        self.sync_calendar_month(w, cx);
    }
    fn desktop_month_pointer_up(
        &mut self,
        event: &gpui_kit::MouseUpEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.presentation.is_touch() || self.calendar.month_popup {
            return;
        }
        let Some(input) = &self.calendar.month_input else {
            return;
        };
        let state = input.read(cx);
        if !state.focus_handle(cx).is_focused(w) || !state.input_bounds().contains(&event.position)
        {
            return;
        }
        let Some((_, month)) = self.calendar.month else {
            return;
        };
        let length = DESKTOP_MONTH_NAMES[month as usize - 1].len();
        let year = state.range_to_bounds(&(length + 1..length + 5));
        self.calendar.month_part = if year.is_some_and(|bounds| event.position.x >= bounds.left()) {
            DesktopMonthPart::Year
        } else {
            DesktopMonthPart::Month
        };
        self.calendar.month_typeahead.clear();
        self.calendar.month_typed_at = None;
        self.select_desktop_month_part(cx);
    }
    fn desktop_month_key(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_date_view() || self.presentation.is_touch() || self.calendar.month_popup {
            return;
        }
        let Some(input) = &self.calendar.month_input else {
            return;
        };
        if !input.read(cx).focus_handle(cx).is_focused(w) {
            return;
        }
        let Some((year, month)) = self.calendar.month else {
            return;
        };
        let key = keystroke.key.as_str();
        if matches!(key, "home" | "end") {
            self.select_desktop_month_part(cx);
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        let select_all =
            key == "a" && (keystroke.modifiers.control || keystroke.modifiers.platform);
        match key {
            "left" => self.calendar.month_part = DesktopMonthPart::Month,
            "right" => self.calendar.month_part = DesktopMonthPart::Year,
            "up" | "down" => {
                let step = if key == "up" { 1 } else { -1 };
                let next = match self.calendar.month_part {
                    DesktopMonthPart::Month => (year, (month - 1 + step).rem_euclid(12) + 1),
                    DesktopMonthPart::Year => ((year + step).clamp(1, 9999), month),
                };
                self.commit_desktop_month(next, w, cx);
            }
            "tab" => match (self.calendar.month_part, keystroke.modifiers.shift) {
                (DesktopMonthPart::Month, false) => {
                    self.calendar.month_part = DesktopMonthPart::Year
                }
                (DesktopMonthPart::Year, true) => {
                    self.calendar.month_part = DesktopMonthPart::Month
                }
                (_, false) => w.focus_next(cx),
                (_, true) => w.focus_prev(cx),
            },
            _ if select_all => {}
            _ => return,
        }
        self.calendar.month_typeahead.clear();
        self.calendar.month_typed_at = None;
        self.select_desktop_month_part(cx);
        cx.stop_propagation();
        w.prevent_default();
    }
    fn sync_calendar_month(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let (Some(input), Some((year, month))) =
            (&self.calendar.month_input, self.calendar.month)
        {
            let value = desktop_month_caption((year, month));
            if input.read(cx).value().as_str() != value {
                input.update(cx, |input, cx| input.set_value(value, w, cx));
            }
        }
        self.select_desktop_month_part(cx);
    }
    fn shift_calendar_month(&mut self, shift: i64, w: &mut Window, cx: &mut Context<Self>) {
        let Some((year, month)) = self.calendar.month else {
            return;
        };
        let (year, month, _) = civil_date(calendar_utc_day(year, month - 1 + shift, 1));
        let next = (year, month);
        if !(1..=9999).contains(&next.0) {
            return;
        }
        self.calendar.month = Some(next);
        self.calendar.jump_today = false;
        self.calendar.selected = None;
        self.calendar.date_page = 0;
        self.calendar.interval_page = 0;
        self.sync_calendar_month(w, cx);
        cx.notify();
    }
    fn calendar_today(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(today) = self
            .calendar
            .report
            .as_ref()
            .and_then(|report| day_key(&report.today))
            .or(self.calendar.initial_today)
        {
            let (year, month, _) = civil_date(today);
            self.calendar.month = Some((year, month));
        }
        self.calendar.selected = None;
        self.calendar.date_page = 0;
        self.calendar.interval_page = 0;
        self.calendar.jump_today = true;
        self.sync_calendar_month(w, cx);
        self.reload(w, cx);
    }
    fn select_calendar_day(&mut self, day: i64, toggle: bool, cx: &mut Context<Self>) {
        self.calendar.jump_today = false;
        self.calendar.selected = if toggle && self.calendar.selected == Some(day) {
            None
        } else {
            Some(day)
        };
        self.calendar.date_page = 0;
        self.calendar.interval_page = 0;
        cx.notify();
    }
    fn calendar_day_caption(&self, day: i64) -> String {
        civil_key(day).map_or(String::new(), |key| {
            super::super::text_cell::date_caption(
                &key,
                true,
                self.binding.user_presentation().date_format,
            )
        })
    }
    pub(super) fn calendar_month_control_focused(&self, w: &Window, cx: &App) -> bool {
        self.is_date_view()
            && (self.calendar.month_popup
                || self
                    .calendar
                    .month_control_focus
                    .as_ref()
                    .is_some_and(|focus| focus.contains_focused(w, cx)))
    }
    fn open_native_month_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((year, month)) = self.calendar.month else {
            return;
        };
        if self.calendar.month_popup {
            return;
        }
        if self.calendar.native_month.is_none() {
            let month_input = cx.new(|cx| {
                InputState::new(w, cx).validate(|raw, _| {
                    NATIVE_MONTH_NAMES.iter().any(|name| {
                        name.to_ascii_lowercase()
                            .starts_with(&raw.to_ascii_lowercase())
                    })
                })
            });
            let year_input = cx.new(|cx| {
                InputState::new(w, cx).validate(|raw, _| {
                    raw.is_empty()
                        || (raw.len() <= 6
                            && raw.bytes().all(|byte| byte.is_ascii_digit())
                            && raw
                                .parse::<i64>()
                                .is_ok_and(|year| year <= NATIVE_LAST_YEAR))
                })
            });
            let mut events = Vec::new();
            for (input, wheel) in [
                (&month_input, MonthWheel::Month),
                (&year_input, MonthWheel::Year),
            ] {
                let focus = input.read(cx).focus_handle(cx);
                events.push(cx.on_focus_out(&focus, w, |screen, _, w, cx| {
                    if screen.calendar.month_popup {
                        screen.validate_native_month_buffers(w, cx);
                    }
                }));
                events.push(
                    cx.subscribe_in(input, w, move |screen, input, event, w, cx| {
                        if !screen.calendar.month_popup {
                            return;
                        }
                        match event {
                            InputEvent::Focus => {
                                input.update(cx, |input, cx| input.select_all(w, cx))
                            }
                            InputEvent::Change => {
                                let value = input.read(cx).value().to_string();
                                match wheel {
                                    MonthWheel::Month => {
                                        if !value.is_empty()
                                            && let Some(name) =
                                                NATIVE_MONTH_NAMES.iter().find(|name| {
                                                    name.to_lowercase()
                                                        .starts_with(&value.to_lowercase())
                                                })
                                            && value != *name
                                        {
                                            let name = name.to_string();
                                            input.update(cx, |input, cx| {
                                                input.set_value(name.clone(), w, cx);
                                                input.set_selected_range(
                                                    value.len()..name.len(),
                                                    cx,
                                                );
                                            });
                                        }
                                    }
                                    MonthWheel::Year => {}
                                }
                            }
                            _ => {}
                        }
                    }),
                );
            }
            self.calendar.native_month = Some(NativeMonthState {
                year,
                month,
                month_input,
                year_input,
                _events: events,
                month_scroll: UniformListScrollHandle::new(),
                year_scroll: UniformListScrollHandle::new(),
                month_origin: 0,
                first_pointer_center: None,
            });
        }
        self.set_native_month_choice(year, month, None, w, cx);
        self.calendar.month_popup = true;
        self.fullscreen_focus.focus(w, cx);
        cx.notify();
    }
    pub(super) fn native_calendar_month_picker(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.presentation.is_touch() || !self.is_date_view() || !self.calendar.month_popup {
            return None;
        }
        let owner = cx.weak_entity();
        Some(
            gpui_kit::base::Dialog::new(cx)
                .layer(gpui_kit::base::POPUP_PRIORITY, true)
                .focus_handle(self.fullscreen_focus.clone())
                .accessibility_label("Set month")
                .open(true)
                .on_ok(|_, _, _| false)
                .on_open_change(move |open, _, w, cx| {
                    if !open {
                        let _ = owner.update(cx, |screen, cx| {
                            screen.dismiss_calendar_month_picker(w, cx);
                        });
                    }
                })
                .backdrop(div().size_full().bg(cx.theme().overlay.alpha(0.8)))
                .popup(self.render_native_month_picker(cx))
                .into_any_element(),
        )
    }
    pub(super) fn dismiss_calendar_month_picker(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.presentation.is_touch() || !self.calendar.month_popup {
            return false;
        }
        self.calendar.month_popup = false;
        if let Some(focus) = &self.calendar.month_control_focus {
            focus.focus(w, cx);
        }
        cx.notify();
        true
    }
    fn set_native_month_choice(
        &mut self,
        year: i64,
        month: i64,
        moving: Option<MonthWheel>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(native) = &mut self.calendar.native_month else {
            return;
        };
        let year = year.clamp(1, NATIVE_LAST_YEAR);
        let month = month.clamp(1, if year == NATIVE_LAST_YEAR { 9 } else { 12 });
        native.year = year;
        native.month = month;
        for (input, value) in [
            (
                &native.month_input,
                NATIVE_MONTH_NAMES[month as usize - 1].to_string(),
            ),
            (&native.year_input, year.to_string()),
        ] {
            if input.read(cx).value().as_str() != value {
                input.update(cx, |input, cx| input.set_value(value, w, cx));
            }
        }
        let index = ((year - 1) * 12 + month - 1) as usize;
        if !matches!(moving, Some(MonthWheel::Month)) {
            native.month_origin = index
                .saturating_sub(NATIVE_MONTH_WINDOW / 2)
                .min(NATIVE_MONTH_COUNT - NATIVE_MONTH_WINDOW);
            native
                .month_scroll
                .scroll_to_item_strict(index - native.month_origin + 1, ScrollStrategy::Center);
        }
        if !matches!(moving, Some(MonthWheel::Year)) {
            native
                .year_scroll
                .scroll_to_item_strict(year as usize, ScrollStrategy::Center);
        }
        w.refresh();
        cx.notify();
    }
    fn validate_native_month_buffers(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = &self.calendar.native_month else {
            return;
        };
        let old_month = native.month;
        let mut year = native
            .year_input
            .read(cx)
            .value()
            .parse::<i64>()
            .unwrap_or(native.year)
            .clamp(1, NATIVE_LAST_YEAR);
        let text = native.month_input.read(cx).value().to_lowercase();
        let month = if text.is_empty() {
            old_month
        } else {
            NATIVE_MONTH_NAMES
                .iter()
                .position(|name| name.to_lowercase().starts_with(&text))
                .map_or(old_month, |index| index as i64 + 1)
        };
        if old_month == 12 && month == 1 {
            year = (year + 1).min(NATIVE_LAST_YEAR);
        }
        if old_month == 1 && month == 12 {
            year = (year - 1).max(1);
        }
        let month = month.min(if year == NATIVE_LAST_YEAR { 9 } else { 12 });
        if (year, month) == (native.year, native.month)
            && native.year_input.read(cx).value().as_str() == year.to_string()
            && native.month_input.read(cx).value().as_str()
                == NATIVE_MONTH_NAMES[month as usize - 1]
        {
            return;
        }
        self.set_native_month_choice(year, month, None, w, cx);
    }
    fn move_native_month(
        &mut self,
        wheel: MonthWheel,
        delta: i64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.validate_native_month_buffers(w, cx);
        let Some(native) = &self.calendar.native_month else {
            return;
        };
        let (year, month) = match wheel {
            MonthWheel::Month => {
                let index = ((native.year - 1) * 12 + native.month - 1 + delta)
                    .clamp(0, NATIVE_MONTH_COUNT as i64 - 1);
                (index / 12 + 1, index % 12 + 1)
            }
            MonthWheel::Year => (
                (native.year + delta).clamp(1, NATIVE_LAST_YEAR),
                native.month,
            ),
        };
        self.set_native_month_choice(year, month, None, w, cx);
    }
    fn scroll_native_month(
        &mut self,
        wheel: MonthWheel,
        event: &ScrollEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.touch_phase == TouchPhase::Started {
            let Some(native) = &self.calendar.native_month else {
                return;
            };
            let handle = match wheel {
                MonthWheel::Month => &native.month_scroll,
                MonthWheel::Year => &native.year_scroll,
            };
            let base = handle.0.borrow().base_handle.clone();
            let row_height = f32::from(rems(NATIVE_ROW_REMS).to_pixels(w.rem_size()));
            let index = match wheel {
                MonthWheel::Month => {
                    ((native.year - 1) * 12 + native.month - 1) as usize - native.month_origin
                }
                MonthWheel::Year => native.year as usize - 1,
            };
            let delta = base.offset().y + px(index as f32 * row_height);
            self.validate_native_month_buffers(w, cx);
            let native = self.calendar.native_month.as_ref().unwrap();
            let handle = match wheel {
                MonthWheel::Month => &native.month_scroll,
                MonthWheel::Year => &native.year_scroll,
            };
            let index = match wheel {
                MonthWheel::Month => {
                    ((native.year - 1) * 12 + native.month - 1) as usize - native.month_origin
                }
                MonthWheel::Year => native.year as usize - 1,
            };
            handle.0.borrow_mut().deferred_scroll_to_item = None;
            base.set_offset(gpui_kit::point(
                base.offset().x,
                px(-(index as f32) * row_height) + delta,
            ));
            self.fullscreen_focus.focus(w, cx);
        }
        let Some(native) = &mut self.calendar.native_month else {
            return;
        };
        let handle = match wheel {
            MonthWheel::Month => &native.month_scroll,
            MonthWheel::Year => &native.year_scroll,
        };
        let base = handle.0.borrow().base_handle.clone();
        let offset = base.offset();
        let row_height = f32::from(rems(NATIVE_ROW_REMS).to_pixels(w.rem_size()));
        let position = (-f32::from(offset.y) / row_height).max(0.);
        let (year, month) = match wheel {
            MonthWheel::Month => {
                let absolute = (native.month_origin as f64 + position as f64)
                    .clamp(0., (NATIVE_MONTH_COUNT - 1) as f64);
                let index = absolute.round() as usize;
                let near_edge = position < 128. || position > (NATIVE_MONTH_WINDOW - 129) as f32;
                if near_edge
                    || matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled)
                {
                    let origin = index
                        .saturating_sub(NATIVE_MONTH_WINDOW / 2)
                        .min(NATIVE_MONTH_COUNT - NATIVE_MONTH_WINDOW);
                    if origin != native.month_origin {
                        native.month_origin = origin;
                        base.set_offset(gpui_kit::point(
                            offset.x,
                            px(-((absolute - origin as f64) as f32) * row_height),
                        ));
                    }
                }
                (index as i64 / 12 + 1, index as i64 % 12 + 1)
            }
            MonthWheel::Year => (
                (position.round() as i64 + 1).clamp(1, NATIVE_LAST_YEAR),
                native.month,
            ),
        };
        self.set_native_month_choice(year, month, Some(wheel), w, cx);
        if matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled)
            && let Some(native) = &self.calendar.native_month
        {
            match wheel {
                MonthWheel::Month => native.month_scroll.scroll_to_item_strict(
                    ((year - 1) * 12 + month - 1) as usize - native.month_origin + 1,
                    ScrollStrategy::Center,
                ),
                MonthWheel::Year => native
                    .year_scroll
                    .scroll_to_item_strict(year as usize, ScrollStrategy::Center),
            }
        }
    }
    fn commit_native_month(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.validate_native_month_buffers(w, cx);
        if let Some(native) = &self.calendar.native_month
            && native.year <= 9999
        {
            self.calendar.month = Some((native.year, native.month));
            self.calendar.jump_today = false;
            self.calendar.selected = None;
            self.calendar.date_page = 0;
            self.calendar.interval_page = 0;
        }
        self.dismiss_calendar_month_picker(w, cx);
    }
    fn render_native_month_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let accent = super::super::text_cell::mobile_date_accent();
        let action = |id: &'static str, label: &'static str| {
            Button::new(id)
                .accessibility_label(label)
                .ghost()
                .h(rems(3.))
                .w(rems(4.))
                .min_w_0()
                .px_3()
                .text_color(accent)
                .child(div().text_sm().child(label))
        };
        div()
            .id("calendar-native-month-dialog")
            .test_support()
            .w(rems(19.5))
            .h(rems(17.625))
            .bg(cx.theme().background)
            .font_family(cx.theme().font_family.clone())
            .text_color(cx.theme().foreground)
            .rounded(rems(0.125))
            .shadow_lg()
            .occlude()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(rems(2.8125))
                    .flex_none()
                    .px_6()
                    .flex()
                    .items_end()
                    .font_medium()
                    .text_size(rems(1.25))
                    .line_height(gpui_kit::relative(1.2))
                    .child("Set month"),
            )
            .child(
                div()
                    .h(rems(11.25))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .gap(rems(2.))
                    .child(self.render_native_month_wheel(MonthWheel::Month, cx))
                    .child(self.render_native_month_wheel(MonthWheel::Year, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(rems(3.5625))
                    .flex_none()
                    .px_3()
                    .child(action("calendar-month-clear", "Clear").on_click({
                        let owner = owner.clone();
                        move |_, w, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                s.dismiss_calendar_month_picker(w, cx);
                            });
                        }
                    }))
                    .child(div().flex_1())
                    .child(action("calendar-month-cancel", "Cancel").on_click({
                        let owner = owner.clone();
                        move |_, w, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                s.dismiss_calendar_month_picker(w, cx);
                            });
                        }
                    }))
                    .child(
                        action("calendar-month-set", "Set").on_click(move |_, w, cx| {
                            let _ = owner.update(cx, |s, cx| s.commit_native_month(w, cx));
                        }),
                    ),
            )
            .into_any_element()
    }
    fn render_native_month_wheel(&self, wheel: MonthWheel, cx: &mut Context<Self>) -> AnyElement {
        let native = self.calendar.native_month.as_ref().unwrap();
        let (name, origin, count, selected, input, handle) = match wheel {
            MonthWheel::Month => (
                "month",
                native.month_origin,
                NATIVE_MONTH_WINDOW,
                ((native.year - 1) * 12 + native.month - 1) as usize,
                native.month_input.clone(),
                native.month_scroll.clone(),
            ),
            MonthWheel::Year => (
                "year",
                0,
                NATIVE_LAST_YEAR as usize,
                native.year as usize - 1,
                native.year_input.clone(),
                native.year_scroll.clone(),
            ),
        };
        let owner = cx.weak_entity();
        let rows = owner.clone();
        let line = cx.theme().muted_foreground;
        let foreground = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        div()
            .id(key(format!("calendar-{name}-wheel")))
            .test_support()
            .relative()
            .w(rems(4.))
            .h(rems(11.25))
            .overflow_hidden()
            .focusable()
            .capture_key_down({
                let owner = owner.clone();
                move |event, w, cx| {
                    if event.keystroke.key == "tab" {
                        let _ = owner.update(cx, |s, cx| s.validate_native_month_buffers(w, cx));
                        return;
                    }
                    let delta = match event.keystroke.key.as_str() {
                        "up" => -1,
                        "down" => 1,
                        _ => return,
                    };
                    let _ = owner.update(cx, |s, cx| s.move_native_month(wheel, delta, w, cx));
                    cx.stop_propagation();
                    w.prevent_default();
                }
            })
            .child(
                uniform_list(
                    key(format!("calendar-{name}-wheel-list")),
                    count + 2,
                    move |range, _, _| {
                        range
                            .map(|index| {
                                let row = div()
                                    .h(rems(NATIVE_ROW_REMS))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_center();
                                if index == 0 || index > count {
                                    return row.into_any_element();
                                }
                                let absolute = origin + index - 1;
                                let row = row
                                    .id(key(format!("calendar-{name}-row-{absolute}")))
                                    .test_support();
                                if absolute == selected {
                                    let pressed = rows.clone();
                                    let released = rows.clone();
                                    row.child(
                                        Input::new(&input)
                                            .id(key(format!("calendar-{name}-input")))
                                            .aria_label(if name == "month" {
                                                "Month"
                                            } else {
                                                "Year"
                                            })
                                            .appearance(false)
                                            .bordered(false)
                                            .focus_bordered(false)
                                            .w(rems(4.))
                                            .px_0()
                                            .text_center()
                                            .text_size(rems(0.875))
                                            .text_color(foreground),
                                    )
                                    .capture_any_mouse_down(move |event, w, cx| {
                                        if event.button == MouseButton::Left {
                                            let _ = pressed.update(cx, |screen, cx| {
                                                let first = screen
                                                    .calendar
                                                    .native_month
                                                    .as_ref()
                                                    .is_some_and(|native| {
                                                        let input = match wheel {
                                                            MonthWheel::Month => {
                                                                &native.month_input
                                                            }
                                                            MonthWheel::Year => &native.year_input,
                                                        };
                                                        !input
                                                            .read(cx)
                                                            .focus_handle(cx)
                                                            .is_focused(w)
                                                    });
                                                if first {
                                                    screen.validate_native_month_buffers(w, cx);
                                                }
                                                if let Some(native) =
                                                    &mut screen.calendar.native_month
                                                {
                                                    native.first_pointer_center =
                                                        first.then_some(wheel);
                                                }
                                            });
                                        }
                                    })
                                    .on_mouse_up(MouseButton::Left, move |_, w, cx| {
                                        let _ = released.update(cx, |screen, cx| {
                                            if let Some(native) = &mut screen.calendar.native_month
                                                && native.first_pointer_center.take() == Some(wheel)
                                            {
                                                let input = match wheel {
                                                    MonthWheel::Month => &native.month_input,
                                                    MonthWheel::Year => &native.year_input,
                                                };
                                                if input.read(cx).selected_range().is_empty() {
                                                    input.update(cx, |input, cx| {
                                                        input.select_all(w, cx)
                                                    });
                                                }
                                            }
                                        });
                                    })
                                    .into_any_element()
                                } else {
                                    let label = if name == "month" {
                                        NATIVE_MONTH_NAMES[absolute % 12].to_string()
                                    } else {
                                        (absolute + 1).to_string()
                                    };
                                    let owner = rows.clone();
                                    row.child(
                                        Button::new(key(format!(
                                            "calendar-{name}-value-{absolute}"
                                        )))
                                        .accessibility_label(label.clone())
                                        .ghost()
                                        .w_full()
                                        .h_full()
                                        .text_color(muted)
                                        .opacity(0.6)
                                        .child(div().text_size(rems(0.875)).child(label))
                                        .on_click(
                                            move |_, w, cx| {
                                                let _ = owner.update(cx, |screen, cx| {
                                                    screen.validate_native_month_buffers(w, cx);
                                                    let Some(native) =
                                                        &screen.calendar.native_month
                                                    else {
                                                        return;
                                                    };
                                                    let (year, month) = if name == "month" {
                                                        (
                                                            absolute as i64 / 12 + 1,
                                                            absolute as i64 % 12 + 1,
                                                        )
                                                    } else {
                                                        (absolute as i64 + 1, native.month)
                                                    };
                                                    screen.set_native_month_choice(
                                                        year, month, None, w, cx,
                                                    );
                                                });
                                            },
                                        ),
                                    )
                                    .into_any_element()
                                }
                            })
                            .collect::<Vec<_>>()
                    },
                )
                .track_scroll(&handle)
                .h_full()
                .w_full()
                .on_scroll({
                    let owner = owner.clone();
                    move |event, w, cx| {
                        let _ =
                            owner.update(cx, |s, cx| s.scroll_native_month(wheel, event, w, cx));
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(rems(4.0625))
                    .left_0()
                    .w(rems(4.))
                    .h(rems(3.125))
                    .border_y_2()
                    .border_color(line),
            )
            .into_any_element()
    }
    fn calendar_month_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let picker = self.calendar.month_picker.as_ref().unwrap().clone();
        Popover::new("calendar-month-popover")
            .open(self.calendar.month_popup)
            .trigger(
                Button::new("calendar-open-month-picker")
                    .icon(IconName::Calendar)
                    .accessibility_label("Choose month and year")
                    .ghost()
                    .small()
                    .w(rems(1.))
                    .h(rems(1.))
                    .p_0(),
            )
            .on_open_change(move |open, w, cx| {
                let _ = owner.update(cx, |screen, cx| {
                    screen.calendar.month_popup = *open;
                    if *open
                        && let Some((year, month)) = screen.calendar.month
                        && let Some(picker) = &screen.calendar.month_picker
                    {
                        picker.update(cx, |picker, cx| {
                            if let Ok(date) = format!("{year:04}-{month:02}-01").parse() {
                                picker.set_date(Date::Single(Some(date)), w, cx);
                            }
                            picker.set_year_range((1, 10000), cx);
                            picker.set_view(CalendarView::Month);
                            cx.notify();
                        });
                    }
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                div()
                    .id("calendar-month-picker")
                    .test_support()
                    .p_3()
                    .w(rems(18.))
                    .bg(cx.theme().popover)
                    .child(MonthPicker::new(&picker))
            })
            .into_any_element()
    }
    fn calendar_item_link(
        &self,
        item: &VisualItem,
        context: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, title) = (item.id, item.name.clone());
        Link::new(key(format!("calendar-item-{context}-{id}")))
            .href(format!(
                "{}/pulses/{id}",
                crate::workspace::BoardDestination::view(self.board, Some(self.view.id)).web_path()
            ))
            .accessibility_label(title.clone())
            .text_color(if context == "selected" {
                cx.theme().link
            } else {
                cx.theme().foreground
            })
            .when(matches!(context, "selected" | "unscheduled"), |link| {
                link.text_decoration_1()
            })
            .when(
                !matches!(
                    context,
                    "selected" | "unscheduled" | "interval-title" | "interval-bar"
                ),
                |link| {
                    link.text_size(rems(0.6875))
                        .line_height(gpui_kit::relative(1.2))
                        .p(rems(0.3125))
                },
            )
            .when(context == "interval-title", |link| {
                link.flex_shrink_1().truncate()
            })
            .when(context == "interval-bar", |link| {
                link.h(rems(1.5625))
                    .px(rems(0.625))
                    .py(rems(0.25))
                    .text_size(rems(0.6875))
                    .line_height(gpui_kit::relative(1.2))
                    .text_color(crate::theme::view_lane_foreground())
                    .truncate()
            })
            .hover(|style| style.text_decoration_1())
            .min_w_0()
            .when(context != "interval-title", |link| link.w_full())
            .child(title.clone())
            .on_click(cx.listener(move |screen, event, _, cx| {
                screen.activate_item_link(id, title.clone(), event, cx)
            }))
            .into_any_element()
    }
    fn calendar_pager(
        &self,
        total: usize,
        page: usize,
        list: ListPage,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if total <= 100 {
            return None;
        }
        let context = match list {
            ListPage::Selected => "selected",
            ListPage::Unscheduled => "unscheduled",
            ListPage::Interval => "interval",
        };
        Some(
            div()
                .id(key(format!("calendar-{context}-pager")))
                .test_support()
                .flex()
                .items_center()
                .gap_2()
                .py_2()
                .text_xs()
                .child(
                    map_button(format!("calendar-{context}-previous"), "Previous")
                        .ghost()
                        .disabled(page == 0)
                        .on_click(cx.listener(move |screen, _, _, cx| {
                            match list {
                                ListPage::Selected => {
                                    screen.calendar.date_page = page.saturating_sub(1)
                                }
                                ListPage::Unscheduled => {
                                    screen.calendar.unscheduled_page = page.saturating_sub(1)
                                }
                                ListPage::Interval => {
                                    screen.calendar.interval_page = page.saturating_sub(1)
                                }
                            };
                            cx.notify();
                        })),
                )
                .child(format!(
                    "{}–{} of {}",
                    grouped_number(page * 100 + 1),
                    grouped_number(total.min((page + 1) * 100)),
                    grouped_number(total)
                ))
                .child(
                    map_button(format!("calendar-{context}-next"), "Next")
                        .ghost()
                        .disabled((page + 1) * 100 >= total)
                        .on_click(cx.listener(move |screen, _, _, cx| {
                            match list {
                                ListPage::Selected => screen.calendar.date_page = page + 1,
                                ListPage::Unscheduled => {
                                    screen.calendar.unscheduled_page = page + 1
                                }
                                ListPage::Interval => screen.calendar.interval_page = page + 1,
                            };
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
    fn render_date_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let month = self.calendar.month;
        let month_text = month.map_or(String::new(), month_name);
        let status_text = if self.loading {
            self.calendar.loading_total.map_or_else(
                || "Loading all matching items…".to_owned(),
                |total| format!("Loading all matching items… 0 / {}", grouped_number(total)),
            )
        } else if self.error.is_some() {
            String::new()
        } else {
            self.calendar
                .report
                .as_ref()
                .map_or(String::new(), |report| {
                    format!("{} matching items", grouped_number(report.matched_items))
                })
        };
        let month_field = if self.presentation.is_touch() {
            Button::new("calendar-go-month")
                .accessibility_label("Go to month")
                .small()
                .w(rems(8.5))
                .h(rems(1.75))
                .px_2()
                .bg(cx.theme().background)
                .child(div().flex_1().text_xs().child(month_text.clone()))
                .child(
                    div()
                        .id("calendar-open-month-picker")
                        .test_support()
                        .size(rems(0.875))
                        .flex_none()
                        .child(
                            gpui_kit::component::Icon::new(IconName::Calendar).size(rems(0.875)),
                        ),
                )
                .on_click(cx.listener(|screen, _, w, cx| screen.open_native_month_picker(w, cx)))
                .into_any_element()
        } else {
            div()
                .id("calendar-desktop-month-control")
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|screen, event, w, cx| {
                        screen.desktop_month_pointer_up(event, w, cx)
                    }),
                )
                .child(
                    Input::new(self.calendar.month_input.as_ref().unwrap())
                        .id("calendar-go-month")
                        .aria_label("Go to month")
                        .w(rems(8.5))
                        .min_h(rems(1.75))
                        .small()
                        .text_xs()
                        .pl(rems(0.3125))
                        .suffix(self.calendar_month_picker(cx)),
                )
                .into_any_element()
        };
        let month_button = |id: &'static str, label: &'static str| {
            Button::new(id)
                .accessibility_label(label)
                .child(
                    div()
                        .id(key(format!("{id}-text")))
                        .test_support()
                        .text_size(rems(0.875))
                        .child(label),
                )
                .xsmall()
                .h_auto()
                .line_height(gpui_kit::relative(1.2))
                .px(rems(0.375))
                .py(rems(0.3125))
                .ghost()
        };
        (div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .pt_1()
            .pb(rems(1.125))
            .child(
                month_button("calendar-previous-month", "‹")
                    .accessibility_label("Previous month")
                    .disabled(month.is_none() || month == Some((1, 1)))
                    .on_click(
                        cx.listener(|screen, _, w, cx| screen.shift_calendar_month(-1, w, cx)),
                    ),
            )
            .child(
                month_button("calendar-today", "Today")
                    .on_click(cx.listener(|screen, _, w, cx| screen.calendar_today(w, cx))),
            )
            .child(
                month_button("calendar-next-month", "›")
                    .accessibility_label("Next month")
                    .disabled(month.is_none() || month == Some((9999, 12)))
                    .on_click(
                        cx.listener(|screen, _, w, cx| screen.shift_calendar_month(1, w, cx)),
                    ),
            )
            .child(
                div()
                    .id("calendar-month-heading")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(month_text.clone())
                    .mx_3()
                    .font_medium()
                    .text_size(rems(1.125))
                    .child(month_text.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.375))
                    .text_xs()
                    .track_focus(self.calendar.month_control_focus.as_ref().unwrap())
                    .capture_any_mouse_down(cx.listener(
                        |screen, event: &gpui_kit::MouseDownEvent, w, cx| {
                            if event.button == MouseButton::Left
                                && let Some(focus) = &screen.calendar.month_control_focus
                                && !focus.contains_focused(w, cx)
                            {
                                w.focus(focus, cx);
                            }
                        },
                    ))
                    .child("Go to month")
                    .child(month_field),
            )
            .child(
                map_button("calendar-view-settings", "View settings")
                    .ghost()
                    .on_click(cx.listener(|screen, _, w, cx| screen.open_settings(w, cx))),
            )
            .child(
                div()
                    .id("calendar-match-count")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(status_text.clone())
                    .ml_auto()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(status_text),
            ))
        .into_any_element()
    }
    fn render_unscheduled(
        &self,
        unscheduled: &[&VisualItem],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut list = div()
            .id("calendar-unscheduled")
            .test_support()
            .mt_6()
            .py(rems(1.125))
            .border_t_1()
            .border_color(cx.theme().border)
            .text_size(rems(0.8125))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .font_medium()
                    .text_size(rems(0.9375))
                    .my(rems(0.9375))
                    .line_height(gpui_kit::relative(1.2))
                    .child("Unscheduled")
                    .child(
                        div()
                            .ml(rems(0.4375))
                            .text_size(rems(0.8125))
                            .font_normal()
                            .text_color(cx.theme().muted_foreground)
                            .child(grouped_number(unscheduled.len())),
                    ),
            );
        if unscheduled.is_empty() {
            list = list.child(
                div()
                    .mb(rems(0.8125))
                    .line_height(gpui_kit::relative(1.2))
                    .child("All matching items have dates."),
            );
        } else {
            list = list.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .justify_start()
                    .child(
                        map_button("calendar-unscheduled-toggle", "Show items without a date")
                            .icon(if self.calendar.unscheduled_open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .ghost()
                            .w_auto()
                            .flex_none()
                            .self_start()
                            .on_click(cx.listener(|screen, _, _, cx| {
                                screen.calendar.unscheduled_open =
                                    !screen.calendar.unscheduled_open;
                                cx.notify();
                            })),
                    ),
            );
            if self.calendar.unscheduled_open {
                let page = self
                    .calendar
                    .unscheduled_page
                    .min(unscheduled.len().saturating_sub(1) / 100);
                list = list.children(self.calendar_pager(
                    unscheduled.len(),
                    page,
                    ListPage::Unscheduled,
                    cx,
                ));
                for (index, item) in unscheduled.iter().skip(page * 100).take(100).enumerate() {
                    list = list.child(
                        div()
                            .id(key(format!("calendar-unscheduled-row-{}", item.id)))
                            .test_support()
                            .mt(rems(0.8125))
                            .when(
                                index + 1 == unscheduled.len().saturating_sub(page * 100).min(100),
                                |row| row.mb(rems(0.8125)),
                            )
                            .line_height(gpui_kit::relative(1.2))
                            .child(self.calendar_item_link(item, "unscheduled", cx)),
                    );
                }
            }
        }
        list.into_any_element()
    }
    fn render_intervals(
        &self,
        report: &VisualReport,
        month: (i64, i64),
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items: Vec<_> = report
            .cards
            .iter()
            .filter_map(|item| {
                let (start, end, reversed) = item_range(item)?;
                let clipped = clipped_interval(start, end, month)?;
                Some((item, start, end, reversed, clipped))
            })
            .collect();
        let page = self
            .calendar
            .interval_page
            .min(items.len().saturating_sub(1) / 100);
        let (first, next) = interval_bounds(month);
        let days = (next - first) as usize;
        let pinned = (-self.calendar.scroll.offset().x).max(px(0.));
        let historical = days > 31;
        let day_width = w.rem_size() * (23. / 16.);
        // Low-year source axes contain roughly 694,000 day tracks. Keep that
        // scroll extent while laying out only cells intersecting this viewport.
        let visible_days = ((f32::from(pinned) / f32::from(day_width)).floor() as usize)
            .saturating_sub(2)
            ..(((f32::from(pinned + w.viewport_size().width) / f32::from(day_width)).ceil()
                as usize)
                + 2)
            .min(days);
        let mut axis = div().ml(rems(16.25)).flex_1().min_w_0();
        if historical {
            axis = axis
                .relative()
                .h(rems(2.25))
                .children(visible_days.clone().map(|index| {
                    div()
                        .id(key(format!("interval-axis-day-{}", index + 1)))
                        .test_support()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(day_width * index as f32)
                        .w(day_width)
                        .text_size(rems(0.6875))
                        .line_height(gpui_kit::relative(1.2))
                        .text_center()
                        .py(rems(0.625))
                        .border_r_1()
                        .border_color(cx.theme().border)
                        .text_color(cx.theme().muted_foreground)
                        .child((index + 1).to_string())
                }));
        } else {
            axis = axis
                .grid()
                .grid_cols(days as u16)
                .children((1..=days).map(|day| {
                    div()
                        .id(key(format!("interval-axis-day-{day}")))
                        .test_support()
                        .text_size(rems(0.6875))
                        .line_height(gpui_kit::relative(1.2))
                        .text_center()
                        .py(rems(0.625))
                        .border_r_1()
                        .border_color(cx.theme().border)
                        .text_color(cx.theme().muted_foreground)
                        .child(day.to_string())
                }));
        }
        let mut grid = div()
            .id("interval-grid")
            .test_support()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|screen, _, w, cx| {
                    if screen
                        .calendar
                        .month_control_focus
                        .as_ref()
                        .is_some_and(|focus| focus.contains_focused(w, cx))
                    {
                        w.blur(cx);
                    }
                }),
            )
            .w_full()
            .min_w(rems(66.25))
            .when(historical, |grid| {
                grid.min_w(w.rem_size() * 16.25 + day_width * days as f32 + px(2.))
            })
            .border_1()
            .border_b_0()
            .border_color(cx.theme().border);
        let header = div()
            .id("interval-axis")
            .test_support()
            .relative()
            .flex()
            .w_full()
            .min_h(rems(2.3125))
            .border_b_1()
            .border_color(cx.theme().border)
            .child(axis)
            .child(
                div()
                    .id("interval-pinned-header")
                    .test_support()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(pinned)
                    .w(rems(16.25))
                    .px_3()
                    .py(rems(0.625))
                    .bg(cx.theme().background)
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .text_size(rems(0.8125))
                    .line_height(gpui_kit::relative(1.2))
                    .font_bold()
                    .block_mouse_except_scroll()
                    .child("Item"),
            );
        grid = grid.child(header);
        for (item, start, end, reversed, (offset, span, _)) in
            items.iter().skip(page * 100).take(100)
        {
            let caption = format!(
                "{} – {}",
                self.calendar_day_caption(*start),
                self.calendar_day_caption(*end)
            );
            let bar = div()
                .id(key(format!("interval-bar-{}", item.id)))
                .test_support()
                .absolute()
                .top(rems(0.4375))
                .left(gpui_kit::relative(*offset as f32 / days as f32))
                .w(gpui_kit::relative(*span as f32 / days as f32))
                .h(rems(1.5625))
                .rounded(interval_radius(self.view.kind == ViewKind::Gantt))
                .overflow_hidden()
                .bg(gpui_kit::Hsla::parse_hex(&item.color).unwrap_or(cx.theme().primary))
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(caption.clone()).build(w, cx)
                })
                .child(self.calendar_item_link(item, "interval-bar", cx));
            let mut lines = div().absolute().inset_0();
            if historical {
                lines = lines.children(visible_days.clone().map(|index| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(day_width * (index + 1) as f32 - px(1.))
                        .w(px(1.))
                        .bg(cx.theme().border)
                }));
            } else {
                lines = lines.grid().grid_cols(days as u16).children(
                    (0..days).map(|_| div().border_r_1().border_color(cx.theme().border)),
                );
            }
            let track = div()
                .id(key(format!("interval-track-{}", item.id)))
                .test_support()
                .relative()
                .ml(rems(16.25))
                .flex_1()
                .min_w_0()
                .min_h(rems(2.4375))
                .child(lines)
                .child(bar);
            let mut title = div()
                .id(key(format!("interval-title-{}", item.id)))
                .test_support()
                .absolute()
                .top_0()
                .bottom_0()
                .left(pinned)
                .w(rems(16.25))
                .px_3()
                .py(rems(0.625))
                .bg(cx.theme().background)
                .border_r_1()
                .border_color(cx.theme().border)
                .flex()
                .items_center()
                .gap_1()
                .text_size(rems(0.8125))
                .line_height(gpui_kit::relative(1.2))
                .overflow_hidden()
                .block_mouse_except_scroll()
                .child(self.calendar_item_link(item, "interval-title", cx));
            if *reversed {
                title = title.child(
                    div()
                        .id(key(format!("interval-reversed-{}", item.id)))
                        .test_support()
                        .role(Role::Image)
                        .aria_label("End date precedes start date")
                        .flex_none()
                        .size(rems(0.8125))
                        .child(
                            gpui_kit::component::Icon::new(IconName::TriangleAlert)
                                .size(rems(0.8125)),
                        )
                        .tooltip(|w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(
                                "End date precedes start date",
                            )
                            .build(w, cx)
                        }),
                );
            }
            grid = grid.child(
                div()
                    .id(key(format!("interval-row-{}", item.id)))
                    .test_support()
                    .relative()
                    .flex()
                    .w_full()
                    .min_h(rems(2.4375))
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(track)
                    .child(title),
            );
        }
        div()
            .id("interval-results")
            .test_support()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .id("interval-scheduled-count")
                    .test_support()
                    .text_size(rems(0.875))
                    .line_height(gpui_kit::relative(1.2))
                    .mt(rems(
                        if report
                            .cards
                            .iter()
                            .filter_map(item_range)
                            .any(|(_, _, reversed)| reversed)
                        {
                            0.25
                        } else {
                            0.875
                        },
                    ))
                    .mb(rems(0.875))
                    .child(format!(
                        "{} scheduled items in this month",
                        grouped_number(items.len())
                    )),
            )
            .children(self.calendar_pager(items.len(), page, ListPage::Interval, cx))
            .child(grid)
            .into_any_element()
    }
    fn calendar_body_scroll(&self, body: AnyElement) -> AnyElement {
        let interval_width = self.calendar.month.map_or(66.25, |month| {
            let (first, next) = interval_bounds(month);
            66.25f32.max(16.25 + (next - first) as f32 * (23. / 16.) + 0.125)
        });
        div()
            .id("calendar-body-scroll")
            .test_support()
            .w_full()
            .min_w_0()
            .overflow_x_scroll()
            .when(
                self.calendar.month_popup
                    || (self.presentation.is_touch() && self.settings.is_some()),
                |scroll| scroll.overflow_x_hidden(),
            )
            .restrict_scroll_to_axis()
            .track_scroll(&self.calendar.scroll)
            .child(body)
            .children(self.is_interval().then(|| {
                div()
                    .id("interval-scroll-extent")
                    .w(rems(interval_width))
                    .h_0()
                    .flex_none()
            }))
            .into_any_element()
    }
    pub(super) fn render_calendar(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_calendar_month(w, cx);
        let mut body = div()
            .id("board-calendar-view")
            .test_support()
            .w_full()
            .min_w(rems(46.25))
            .flex()
            .flex_col()
            .pb_6();
        if let Some(note) = self
            .view
            .settings
            .as_ref()
            .and_then(|settings| settings.configuration_note.as_ref())
            .filter(|note| !note.trim().is_empty())
        {
            let colors = crate::theme::map_palette(cx);
            body = body.child(
                div()
                    .id("calendar-configuration-note")
                    .role(Role::Status)
                    .px_3()
                    .py_2()
                    .border_l(px(3.))
                    .border_color(colors.notice_border)
                    .bg(colors.notice_background)
                    .text_sm()
                    .child(note.clone()),
            );
        }
        let setup = self.effective_settings().date_column_id.is_none()
            || self
                .calendar
                .report
                .as_ref()
                .is_some_and(|report| !report.issues.is_empty());
        if setup {
            return self.calendar_body_scroll(
                body.child(
                    div()
                        .p_6()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(div().font_semibold().child("Choose a date column"))
                        .child("Choose the board dates to display in this view.")
                        .children(
                            self.calendar
                                .report
                                .as_ref()
                                .into_iter()
                                .flat_map(|report| report.issues.iter())
                                .map(|issue| div().text_sm().child(issue.clone())),
                        )
                        .child(
                            map_button("calendar-setup", "Open view settings")
                                .ghost()
                                .on_click(
                                    cx.listener(|screen, _, w, cx| screen.open_settings(w, cx)),
                                ),
                        ),
                )
                .into_any_element(),
            );
        }
        let month = self.calendar.month;
        let month_text = month.map_or(String::new(), month_name);
        body = body.child(self.render_date_toolbar(cx));
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("calendar-error")
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .test_support()
                    .p_3()
                    .mb_3()
                    .border_1()
                    .border_color(cx.theme().danger)
                    .bg(cx.theme().danger.opacity(0.1))
                    .text_color(cx.theme().foreground)
                    .text_size(rems(0.8125))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .child(error.clone())
                    .child(
                        Button::new("calendar-retry")
                            .accessibility_label("Retry view")
                            .ghost()
                            .xsmall()
                            .h_auto()
                            .px_2()
                            .py_1()
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .text_decoration_1()
                                    .child("Retry view"),
                            )
                            .on_click(cx.listener(|screen, _, w, cx| screen.reload(w, cx))),
                    ),
            );
        }
        if let Some(error) = &self.draft_error {
            body = body.child(div().text_sm().child(error.clone()));
        }
        if self.loading {
            return self.calendar_body_scroll(body.into_any_element());
        }
        let Some(month) = month else {
            return self.calendar_body_scroll(body.into_any_element());
        };
        let report = self.calendar.report.as_ref();
        let cards: &[VisualItem] = report.map_or(&[], |report| report.cards.as_slice());
        let empty = report.is_some() && cards.is_empty() && self.error.is_none();
        if empty {
            body = body.child(
                div()
                    .id("calendar-no-matching")
                    .test_support()
                    .p_6()
                    .child(div().font_semibold().child("No matching items"))
                    .child("Change the filters or add items in Main table."),
            );
        }
        let dated: Vec<_> = cards
            .iter()
            .filter_map(|item| item_range(item).map(|range| (item, range)))
            .collect();
        let unscheduled: Vec<_> = cards
            .iter()
            .filter(|item| item_range(item).is_none())
            .collect();
        let reversed = dated
            .iter()
            .filter(|(_, (_, _, reversed))| *reversed)
            .count();
        if reversed > 0 {
            let colors = crate::theme::map_palette(cx);
            body=body.child(div().id("calendar-reversed-ranges").test_support().role(Role::Status).w_full().px_3().py_2().mb(rems(0.625)).border_l(px(3.)).border_color(colors.notice_border).bg(colors.notice_background).text_color(cx.theme().muted_foreground).text_size(rems(0.8125)).line_height(gpui_kit::relative(1.2)).child(format!("{} items have an end date before the start date. They appear on the start date; open an item to correct its dates.",grouped_number(reversed))));
        }
        if self.is_interval()
            && !empty
            && let Some(report) = report
        {
            body = body.child(self.render_intervals(report, month, w, cx));
        }
        if !self.is_interval()
            && !empty
            && (report.is_some() || self.error.is_some())
            && let Some(week_start) = self.calendar.week_start
        {
            let weekdays = match week_start {
                UserWeekStart::Monday => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
                UserWeekStart::Sunday => ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
            };
            let mut grid = div()
                .id("calendar-grid")
                .test_support()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|screen, _, w, cx| {
                        if screen
                            .calendar
                            .month_control_focus
                            .as_ref()
                            .is_some_and(|focus| focus.contains_focused(w, cx))
                        {
                            w.blur(cx);
                        }
                    }),
                )
                .role(Role::Grid)
                .aria_label(month_text)
                .grid()
                .grid_cols(7)
                .w_full()
                .min_w(rems(46.25))
                .border_l_1()
                .border_t_1()
                .border_color(cx.theme().border);
            for name in weekdays {
                grid = grid.child(
                    div()
                        .id(key(format!("calendar-weekday-{name}")))
                        .test_support()
                        .role(Role::ColumnHeader)
                        .aria_label(name)
                        .text_xs()
                        .line_height(gpui_kit::relative(1.2))
                        .text_center()
                        .p(rems(0.625))
                        .border_r_1()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .text_color(cx.theme().muted_foreground)
                        .child(name),
                );
            }
            let today = self.calendar.initial_today;
            for day in month_days(month, week_start) {
                let (_, actual_month, number) = civil_date(day);
                let entries: Vec<_> = dated
                    .iter()
                    .filter(|(_, (start, end, _))| *start <= day && *end >= day)
                    .collect();
                let key_date = civil_key(day).unwrap_or_else(|| format!("outside-{day}"));
                let mut cell = div()
                    .id(key(format!("calendar-day-{key_date}")))
                    .test_support()
                    .role(Role::GridCell)
                    .min_h(rems(9.375))
                    .p(rems(0.3125))
                    .min_w_0()
                    .border_r_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .when(actual_month != month.1, |cell| {
                        cell.bg(cx.theme().muted)
                            .text_color(cx.theme().muted_foreground)
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_start()
                            .justify_start()
                            .child(
                                map_button(
                                    format!("calendar-select-{key_date}"),
                                    number.to_string(),
                                )
                                .accessibility_label(self.calendar_day_caption(day))
                                .ghost()
                                .w_auto()
                                .self_start()
                                .flex_none()
                                .rounded_full()
                                .px(rems(0.4375))
                                .py(rems(0.3125))
                                .mb_1()
                                .disabled(civil_key(day).is_none())
                                .when(today == Some(day), |button| {
                                    button
                                        .bg(cx.theme().primary)
                                        .text_color(crate::theme::view_lane_foreground())
                                })
                                .on_click(cx.listener(
                                    move |screen, _, _, cx| {
                                        screen.select_calendar_day(day, true, cx)
                                    },
                                )),
                            ),
                    );
                for (item, _) in entries.iter().take(4) {
                    let color =
                        gpui_kit::Hsla::parse_hex(&item.color).unwrap_or(cx.theme().primary);
                    cell = cell.child(
                        div()
                            .id(key(format!("calendar-event-{key_date}-{}", item.id)))
                            .test_support()
                            .my(rems(0.1875))
                            .rounded(rems(0.1875))
                            .border_l(rems(0.25))
                            .border_color(color)
                            .bg(cx.theme().list_hover)
                            .text_size(rems(0.6875))
                            .line_height(gpui_kit::relative(1.2))
                            .min_w_0()
                            .truncate()
                            .child(self.calendar_item_link(item, &key_date, cx)),
                    );
                }
                if entries.len() > 4 {
                    cell = cell.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_start()
                            .justify_start()
                            .child(
                                Button::new(format!("calendar-more-{key_date}"))
                                    .accessibility_label(format!("+{} more", entries.len() - 4))
                                    .child(
                                        div()
                                            .text_size(rems(0.6875))
                                            .line_height(gpui_kit::relative(1.2))
                                            .child(format!("+{} more", entries.len() - 4)),
                                    )
                                    .ghost()
                                    .xsmall()
                                    .h_auto()
                                    .w_auto()
                                    .flex_none()
                                    .self_start()
                                    .p_1()
                                    .text_color(cx.theme().primary)
                                    .on_click(cx.listener(move |screen, _, _, cx| {
                                        screen.select_calendar_day(day, false, cx)
                                    })),
                            ),
                    );
                }
                grid = grid.child(cell);
            }
            if !empty && !self.is_interval() {
                body = body.child(grid);
            }
            if let Some(selected) = self
                .calendar
                .selected
                .filter(|_| !empty && !self.is_interval())
            {
                let items: Vec<_> = dated
                    .iter()
                    .filter(|(_, (start, end, _))| *start <= selected && *end >= selected)
                    .collect();
                let page = self
                    .calendar
                    .date_page
                    .min(items.len().saturating_sub(1) / 100);
                let caption = format!(
                    "{} · {} items",
                    self.calendar_day_caption(selected),
                    grouped_number(items.len())
                );
                let mut list = div()
                    .id("calendar-selected-items")
                    .test_support()
                    .py(rems(1.125))
                    .child(
                        div()
                            .id("calendar-selected-heading")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(caption.clone())
                            .font_medium()
                            .text_size(rems(0.9375))
                            .my(rems(0.9375))
                            .line_height(gpui_kit::relative(1.2))
                            .child(caption),
                    )
                    .children(self.calendar_pager(items.len(), page, ListPage::Selected, cx));
                for (item, (start, end, _)) in items.iter().skip(page * 100).take(100) {
                    list = list.child(
                        div()
                            .id(key(format!("calendar-selected-row-{}", item.id)))
                            .test_support()
                            .flex()
                            .justify_between()
                            .gap_5()
                            .p_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .text_size(rems(0.8125))
                            .line_height(gpui_kit::relative(1.2))
                            .child(self.calendar_item_link(item, "selected", cx))
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} – {}",
                                        self.calendar_day_caption(*start),
                                        self.calendar_day_caption(*end)
                                    )),
                            ),
                    );
                }
                body = body.child(list);
            }
        }
        if self.error.is_none() && report.is_some() {
            body = body.child(self.render_unscheduled(&unscheduled, cx));
        }
        self.calendar_body_scroll(body.into_any_element())
    }
}
