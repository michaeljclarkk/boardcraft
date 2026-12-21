use super::*;
use gpui_kit::{TestAppContext, test::TestWindowExt};
use serde_json::json;

fn definition(id: &str, kind: Kind) -> Definition {
    let mut widget = Definition::default();
    widget.id = id.into();
    widget.name = format!("{} chart", label(kind));
    widget.kind = kind;
    widget.breakdown_column_id = Some("$group".into());
    widget
}
fn result(definition: &Definition, count: usize) -> Widget {
    serde_json::from_value(json!({"id":definition.id,"name":definition.name,"kind":definition.kind,"total":count,"matched_items":count,"plotted_items":count,"issues":[],"map_points":if definition.kind==Kind::Map{Some(vec![json!({"id":Uuid::from_u128(1),"name":"Brisbane","address":"Brisbane","latitude":"-27.47","longitude":"153.02"})])}else{None},"series":[{"id":"s","name":"Items","color":"","points":(0..count).map(|i|json!({"key":format!("p{i}"),"label":format!("Category {i}"),"value":i+1,"color":""})).collect::<Vec<_>>()}]})).unwrap()
}
fn report(screen: &ViewScreen, widgets: Vec<Widget>) -> ChartReport {
    serde_json::from_value(json!({"board_id":screen.board,"view_id":screen.view.id,"view_revision":screen.view.revision,"saved_view":screen.view,"board_revision":1,"evaluated_at":"11:22","time_zone":"Australia/Brisbane","policy":"The complete active board is included.","widgets":widgets})).unwrap()
}
fn mount(
    table: &Entity<Table>,
    definitions: Vec<Definition>,
    w: &mut Window,
    cx: &mut App,
) -> Entity<ViewScreen> {
    let saved:SavedView=serde_json::from_value(json!({"id":Uuid::from_u128(907),"name":"Charts","filter":"","shared":false,"owner":Uuid::from_u128(1),"filters":{},"kind":"charts","settings":{"chart_widgets":definitions},"revision":1})).unwrap();
    table.update(cx, |table, cx| {
        table.mount_saved_view(&saved, None, None, w, cx)
    });
    let screen = table.read(cx).map_view.clone().unwrap();
    screen.update(cx, |screen, cx| {
        screen.request = None;
        screen.draft_request = None;
        screen.draft_loading = false;
        screen.charts.journal_request = None;
        screen.charts.journal_loading = false;
        let widgets = definitions.iter().map(|d| result(d, 2)).collect();
        let report = report(screen, widgets);
        screen.accept_charts(screen.generation, Ok(report), w, cx);
    });
    screen
}

#[gpui_kit::test]
fn charts_stacked_single_series_legend_uses_shared_row_and_preserves_series_pages(
    cx: &mut TestAppContext,
) {
    for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
        for kind in [Kind::StackedBar, Kind::Line, Kind::Area, Kind::Bar] {
            let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
            let width = if presentation.is_touch() { 420. } else { 1500. };
            cx.simulate_window_resize(window, gpui_kit::size(px(width), px(1000.)));
            let d = definition("legend", kind);
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| table.set_presentation(presentation, cx));
                let screen = mount(&table, vec![d.clone()], w, cx);
                w.render_frame(cx);
                let legend = key_id("dashboard:legend-series-legend");
                if kind == Kind::StackedBar {
                    assert!(
                        w.find(legend).visible(),
                        "{presentation:?}: Stacked keeps its single-series legend"
                    );
                    let row = w.find(key_id("dashboard:legend-series-legend-s")).bounds();
                    let swatch = w
                        .find(key_id("dashboard:legend-series-legend-s-swatch"))
                        .bounds();
                    let label = w.find(key_id("dashboard:legend-series-legend-s-label"));
                    assert_eq!(label.label(), Some("Items"));
                    let label = label.bounds();
                    assert!((swatch.size.width - px(10.)).abs() < px(1.));
                    assert!((swatch.size.height - px(10.)).abs() < px(1.));
                    assert!((label.left() - swatch.right() - px(5.)).abs() < px(1.));
                    assert!((label.center().y - swatch.center().y).abs() < px(1.));
                    assert!(row.left() <= swatch.left() && row.right() >= label.right());
                    if !presentation.is_touch() {
                        screen.update(cx, |screen, cx| {
                            let mut widget = result(&d, 1);
                            let single = widget.series[0].clone();
                            widget.series = (0..21)
                                .map(|index| {
                                    let mut series = single.clone();
                                    series.id = format!("s{index}");
                                    series.name = format!("Series {index}");
                                    series
                                })
                                .collect();
                            widget.total = 21.;
                            widget.matched_items = 21;
                            widget.plotted_items = 21;
                            let report = report(screen, vec![widget]);
                            screen.accept_charts(screen.generation, Ok(report), w, cx);
                        });
                        w.render_frame(cx);
                        assert!(
                            w.find(key_id("dashboard:legend-series-legend-s0"))
                                .visible()
                        );
                        assert!(
                            w.find(key_id("dashboard:legend-series-legend-s19"))
                                .visible()
                        );
                        assert!(
                            w.try_find(key_id("dashboard:legend-series-legend-s20"))
                                .is_none()
                        );
                        w.click(key_id("dashboard:legend-series-Next"), cx);
                        w.render_frame(cx);
                        assert!(
                            w.try_find(key_id("dashboard:legend-series-legend-s0"))
                                .is_none()
                        );
                        assert_eq!(
                            w.find(key_id("dashboard:legend-series-legend-s20-label"))
                                .label(),
                            Some("Series 20")
                        );
                    }
                } else {
                    assert!(
                        w.try_find(legend).is_none(),
                        "{kind:?}/{presentation:?}: a single series has no legend"
                    );
                }
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn charts_marks_selection_data_paging_and_smaller_refresh_keep_requested_pages(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(window, gpui_kit::size(px(1500.), px(1600.)));
    let d = definition("w", Kind::Bar);
    let screen = cx
        .update_window(window, |_, w, cx| {
            let screen = mount(&table, vec![d.clone()], w, cx);
            w.render_frame(cx);
            screen
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let plot = w.find(key_id("dashboard:w-plot")).bounds();
        let viewport = w.find(key_id("dashboard:w-plot-scroll")).bounds();
        assert!(viewport.size.width > px(460.));
        assert!((plot.size.width - viewport.size.width).abs() < px(1.));
        let disclosure = w.find(key_id("dashboard:w-view-data")).bounds();
        assert!(disclosure.size.width < px(200.) && disclosure.size.height <= px(16.));
        assert!(
            (disclosure.left() - w.find("chart-widget-w").bounds().left() - px(19.)).abs() < px(2.)
        );
        let policy = w.find("chart-policy").bounds();
        assert!(policy.size.width < px(400.));
        assert!((policy.left() - w.find("board-charts-view").bounds().left()).abs() < px(1.));
        screen.update(cx, |s, cx| {
            let report = report(s, vec![result(&d, 101)]);
            s.accept_charts(s.generation, Ok(report), w, cx);
        });
        w.render_frame(cx);
        w.click(key_id("dashboard:w-categories-Next"), cx);
        assert_eq!(screen.read(cx).charts.presentations["dashboard:w"].page, 1);
        w.click(key_id("dashboard:w-mark-p100"), cx);
        assert!(w.find(key_id("dashboard:w-selection")).visible());
        assert_eq!(
            screen.read(cx).charts.presentations["dashboard:w"]
                .selection
                .as_ref()
                .unwrap()
                .0,
            "Category 100"
        );
        w.click(key_id("dashboard:w-clear"), cx);
        assert!(
            screen.read(cx).charts.presentations["dashboard:w"]
                .selection
                .is_none()
        );
        w.click(key_id("dashboard:w-view-data"), cx);
        w.click(key_id("dashboard:w-data rows-Next"), cx);
        assert!(w.find(key_id("dashboard:w-data-s-p100")).visible());
        screen.update(cx, |s, cx| {
            let report = report(s, vec![result(&d, 1)]);
            s.accept_charts(s.generation, Ok(report), w, cx);
        });
        w.render_frame(cx);
        assert_eq!(screen.read(cx).charts.presentations["dashboard:w"].page, 1);
        assert_eq!(
            screen.read(cx).charts.presentations["dashboard:w"].data_page,
            1
        );
        assert!(w.find(key_id("dashboard:w-data-s-p0")).visible());
        screen.update(cx, |s, cx| {
            let report = report(s, vec![result(&d, 0)]);
            s.accept_charts(s.generation, Ok(report), w, cx);
        });
        w.render_frame(cx);
        assert!(w.find(key_id("dashboard:w-empty-settings")).visible());
        assert!(
            screen.read(cx).charts.presentations["dashboard:w"]
                .selection
                .is_none()
        );
    })
    .unwrap();
}

#[test]
fn charts_evaluated_timestamp_uses_report_local_clock_and_personal_hour_format() {
    let mut personal = boardcraft_client::UserPresentation::default();
    let raw = "2026-12-11T23:56:59.679372+10:00";
    assert_eq!(evaluated_clock(raw), "23:56");
    assert_eq!(
        super::super::super::hour_caption(evaluated_clock(raw), &personal),
        "23:56"
    );
    personal.time_format = boardcraft_client::UserTimeFormat::TwelveHour;
    assert_eq!(
        super::super::super::hour_caption(evaluated_clock(raw), &personal),
        "11:56 PM"
    );
    assert_eq!(evaluated_clock("11:22"), "11:22");
}

#[gpui_kit::test]
fn charts_editor_has_all_types_calculations_and_preserves_independent_widget_filters(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(window, gpui_kit::size(px(1500.), px(1800.)));
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |t, _| {
            let mut schema = crate::groups::columns::tests::snapshot(160);
            schema.columns[0].kind = ColumnKind::Number;
            schema.columns[0].title = "Capacity".into();
            t.columns.accepted = Some(schema);
        });
        let d = definition("w", Kind::Bar);
        let screen = mount(&table, vec![d.clone()], w, cx);
        screen.update(cx, |s, cx| s.edit_chart(d, w, cx));
        w.render_frame(cx);
        assert!((w.find("chart-dialog-header").bounds().size.height - px(65.)).abs() < px(1.));
        assert!((w.find("chart-editor-toolbar").bounds().size.height - px(52.)).abs() < px(1.));
        for kind in [
            Kind::Pie,
            Kind::Donut,
            Kind::Line,
            Kind::Area,
            Kind::StackedBar,
            Kind::Number,
            Kind::Map,
            Kind::Bar,
        ] {
            w.click(key(format!("chart-type-{kind:?}")), cx);
            assert_eq!(
                screen
                    .read(cx)
                    .charts
                    .editor
                    .as_ref()
                    .unwrap()
                    .draft
                    .widget
                    .kind,
                kind
            );
        }
        w.click("chart-section-Y-axis", cx);
        for calc in [
            Calculation::Sum,
            Calculation::Average,
            Calculation::Median,
            Calculation::Min,
            Calculation::Max,
            Calculation::Count,
        ] {
            w.click(key(format!("chart-calculate-{calc:?}")), cx);
            assert_eq!(
                screen
                    .read(cx)
                    .charts
                    .editor
                    .as_ref()
                    .unwrap()
                    .draft
                    .widget
                    .aggregation,
                calc
            );
        }
        w.click("chart-calculate-Sum", cx);
        w.click(key_id("value"), cx);
        w.press("down", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        assert_eq!(
            screen
                .read(cx)
                .charts
                .editor
                .as_ref()
                .unwrap()
                .draft
                .widget
                .value_column_id
                .as_deref(),
            Some(Uuid::from_u128(500).to_string().as_str())
        );
        w.click("chart-calculate-Count", cx);
        w.click("chart-calculate-Sum", cx);
        let editor = screen.read(cx).charts.editor.as_ref().unwrap();
        assert!(editor.draft.widget.value_column_id.is_none());
        assert_eq!(
            editor.choices["value"]
                .read(cx)
                .selected_value()
                .map(String::as_str),
            Some("")
        );
        w.click("chart-widget-filters", cx);
        assert!(screen.read(cx).charts.editor.as_ref().unwrap().filters_open);
        screen.update(cx, |s, cx| {
            let mut filters = ViewSettings::default();
            filters
                .filters
                .push(ViewFilter::new("$name", ViewFilterOperator::Equals));
            s.edit_chart_filters(filters, w, cx);
        });
        assert_eq!(
            screen
                .read(cx)
                .charts
                .editor
                .as_ref()
                .unwrap()
                .draft
                .widget
                .filters
                .len(),
            1
        );
        assert!(screen.read(cx).settings_snapshot().filters.is_empty());
        assert!(screen.read(cx).draft.is_none());
        w.click("chart-close-filters", cx);
        assert!(!screen.read(cx).charts.editor.as_ref().unwrap().filters_open);
        let generation = screen.read(cx).charts.editor.as_ref().unwrap().generation;
        screen.update(cx, |s, cx| {
            s.set_query(
                "Preview quick find".into(),
                ViewFilters::default(),
                Duration::ZERO,
                w,
                cx,
            )
        });
        assert!(screen.read(cx).charts.editor.as_ref().unwrap().generation > generation);
        assert_eq!(
            screen
                .read(cx)
                .charts
                .editor
                .as_ref()
                .unwrap()
                .preview_scope
                .as_ref()
                .unwrap()
                .search,
            "Preview quick find"
        );
    })
    .unwrap();
    cx.simulate_window_resize(window, gpui_kit::size(px(650.), px(900.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        assert!(!screen.read(cx).presentation.is_touch());
        assert!(w.try_find("chart-native-dialog").is_none());
        assert!(
            w.find("chart-editor-settings").bounds().bottom()
                <= w.find("chart-editor-preview").bounds().top() + px(1.)
        );
        assert!(w.find("chart-widget-title").bounds().size.width > px(200.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn charts_widget_draft_survives_close_and_real_remount_with_revision_identity(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    let d = definition("not-a-uuid-chart", Kind::Bar);
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, _| {
            table.columns.accepted = Some(crate::groups::columns::tests::snapshot(160))
        });
        let screen = mount(&table, vec![d.clone()], w, cx);
        screen.update(cx, |s, cx| s.edit_chart(d.clone(), w, cx));
        w.render_frame(cx);
        w.click("chart-widget-title", cx);
        w.press("secondary-a", cx);
        w.input("My retained chart", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.press("escape", cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        assert!(screen.read(cx).charts.editor.is_none());
        screen.update(cx, |s, cx| s.load_chart_drafts(w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let screen = mount(&table, vec![d.clone()], w, cx);
        screen.update(cx, |s, cx| s.load_chart_drafts(w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        screen.update(cx, |s, cx| s.edit_chart(d.clone(), w, cx));
        w.render_frame(cx);
        let editor = screen.read(cx).charts.editor.as_ref().unwrap();
        assert_eq!(editor.draft.widget.id, d.id);
        assert_eq!(editor.draft.widget.name, "My retained chart");
        assert_eq!(editor.draft.revision, 1);
        w.scroll(
            "chart-editor-settings",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-1000.))),
            cx,
        );
        assert!(w.find("chart-discard-draft").visible());
        assert!(
            w.find("chart-editor-settings")
                .bounds()
                .contains(&w.find("chart-discard-draft").bounds().center())
        );
        w.click("chart-discard-draft", cx);
        assert!(screen.read(cx).charts.editor.is_none());
        assert!(!screen.read(cx).charts.journal.contains_key(&d.id));
    })
    .unwrap();
}

#[gpui_kit::test]
async fn charts_peer_revision_requires_explicit_adoption_and_retry_keeps_accepted_results(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(window, gpui_kit::size(px(1500.), px(1800.)));
    let (binding, key) = cx
        .update_window(window, |_, w, cx| {
            table.update(cx, |t, _| {
                t.columns.accepted = Some(crate::groups::columns::tests::snapshot(160))
            });
            let d = definition("w", Kind::Bar);
            let screen = mount(&table, vec![d.clone()], w, cx);
            screen.update(cx, |s, cx| {
                let mut personal = s.settings_snapshot();
                let mut filter = ViewFilter::new("$name", ViewFilterOperator::Contains);
                filter.values = vec!["London".into()];
                personal.filters.push(filter);
                s.preview_settings(personal, w, cx);
                s.set_query(
                    "Transient quick find".into(),
                    ViewFilters::default(),
                    Duration::ZERO,
                    w,
                    cx,
                );
            });
            assert!(screen.read(cx).settings_snapshot().search.is_empty());
            assert_eq!(
                screen.read(cx).chart_report_settings().search,
                "Transient quick find"
            );
            screen.update(cx, |s, cx| s.edit_chart(d.clone(), w, cx));
            w.render_frame(cx);
            screen.update(cx, |s, cx| {
                let mut report = report(s, vec![result(&d, 5)]);
                report.view_revision = 2;
                report.saved_view.revision = 2;
                report.saved_view.settings.as_mut().unwrap().chart_widgets[0].include_empty = true;
                s.accept_charts(s.generation, Ok(report), w, cx);
            });
            w.render_frame(cx);
            assert!(w.find("chart-widget-conflict").visible());
            assert_eq!(w.find("chart-widget-save").disabled(), Some(true));
            assert_eq!(
                screen
                    .read(cx)
                    .charts
                    .editor
                    .as_ref()
                    .unwrap()
                    .draft
                    .revision,
                1
            );
            w.click("chart-adopt-revision", cx);
            assert_eq!(
                screen
                    .read(cx)
                    .charts
                    .editor
                    .as_ref()
                    .unwrap()
                    .draft
                    .revision,
                2
            );
            assert_ne!(w.find("chart-widget-save").disabled(), Some(true));
            w.press("escape", cx);
            screen.update(cx, |s, cx| {
                s.accept_charts(s.generation, Err(EditError::Transport), w, cx)
            });
            w.render_frame(cx);
            assert!(w.find("charts-error").visible());
            assert!(w.find("chart-widget-w").visible());
            let accepted = screen.read(cx).charts.report.clone().unwrap();
            w.click("charts-retry", cx);
            assert!(screen.read(cx).request.is_some());
            assert!(!screen.read(cx).loading);
            assert_eq!(screen.read(cx).charts.report.as_ref(), Some(&accepted));
            screen.update(cx, |s, cx| {
                let mut saved = s.view.clone();
                saved.revision = 3;
                saved.settings = Some(s.settings_snapshot());
                saved.settings.as_mut().unwrap().chart_widgets[0].name = "Saved widget".into();
                s.accept_chart_saved(saved, w, cx);
            });
            assert!(screen.read(cx).charts.preview_suspended);
            assert_eq!(
                screen.read(cx).settings_snapshot().chart_widgets[0].name,
                "Saved widget"
            );
            assert_eq!(screen.read(cx).draft.as_ref().unwrap().revision, 1);
            assert_eq!(
                screen
                    .read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .chart_widgets[0]
                    .name,
                "Bar chart"
            );
            assert_eq!(
                screen.read(cx).view.settings.as_ref().unwrap().filters[0].values,
                vec!["London"]
            );
            assert!(
                screen
                    .read(cx)
                    .view
                    .settings
                    .as_ref()
                    .unwrap()
                    .search
                    .is_empty()
            );
            assert_eq!(screen.read(cx).current_search(), "Transient quick find");
            (
                screen.read(cx).binding.clone(),
                screen.read(cx).draft_key.clone().unwrap(),
            )
        })
        .unwrap();
    cx.run_until_parked();
    let stored = binding.read_label_draft(key).await.unwrap().unwrap();
    let draft: MapDraft = serde_json::from_str(&stored).unwrap();
    assert_eq!(draft.revision, 1);
    assert_eq!(draft.settings.filters[0].values, vec!["London"]);
    assert!(draft.settings.search.is_empty());
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        screen.update(cx, |s, cx| {
            let mut changed = s.draft.as_ref().unwrap().settings.clone();
            changed.filters[0].values = vec!["Sydney".into()];
            s.preview_settings(changed, w, cx);
            s.chart_command("w", "settings", w, cx);
        });
        w.render_frame(cx);
        w.click("chart-adopt-revision", cx);
        w.click("chart-widget-save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        let state = screen.read(cx);
        assert!(state.charts.save_error.is_some());
        assert!(state.charts.editor.is_some());
        assert!(state.charts.preview_suspended);
        assert_eq!(state.settings_snapshot().filters[0].values, vec!["London"]);
        assert_eq!(state.draft.as_ref().unwrap().revision, 1);
        assert_eq!(
            state.draft.as_ref().unwrap().settings.filters[0].values,
            vec!["Sydney"]
        );
        assert_eq!(
            state
                .charts
                .editor
                .as_ref()
                .unwrap()
                .preview_scope
                .as_ref()
                .unwrap()
                .filters[0]
                .values,
            vec!["London"]
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn charts_mobile_body_pans_and_editor_reflows_above_preview_with_fixed_dock(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    let tap = Rc::new(RefCell::new(None));
    cx.simulate_window_resize(window, gpui_kit::size(px(360.), px(900.)));
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |t, cx| {
            t.set_presentation(UiPresentation::Mobile, cx);
            let mut schema = crate::groups::columns::tests::snapshot(160);
            schema.columns.truncate(1);
            schema.columns[0].kind = ColumnKind::People;
            schema.columns[0].title = "Assignee".into();
            t.columns.accepted = Some(schema);
        });
        let d = definition("w", Kind::Bar);
        let screen = mount(&table, vec![d.clone(), definition("n", Kind::Map)], w, cx);
        w.render_frame(cx);
        let dashboard = w.find("board-charts-view").bounds();
        assert!((dashboard.size.width - px(900.)).abs() < px(1.));
        let viewport = w.find("charts-body-scroll").bounds();
        assert!((viewport.right() - w.viewport_size().width).abs() < px(1.));
        assert!(
            (screen.read(cx).charts.scroll.max_offset().x - (px(900.) - viewport.size.width)).abs()
                < px(1.)
        );
        let y = dashboard.top() + px(20.);
        for gesture in 0..3 {
            for (phase, x, time) in [
                (TouchPhase::Started, 300., 0),
                (TouchPhase::Moved, 190., 30),
                (TouchPhase::Moved, 60., 60),
                (TouchPhase::Ended, 60., 90),
            ] {
                w.dispatch_event(
                    gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                        id: gpui_kit::TouchId(301 + gesture),
                        phase,
                        position: gpui_kit::point(px(x), y),
                        predicted_position: None,
                        force: None,
                        timestamp: Some(Duration::from_millis(time + gesture * 100)),
                    }),
                    cx,
                );
                w.render_frame(cx);
            }
        }
        assert!(screen.read(cx).charts.scroll.offset().x < px(-100.));
        assert!(w.find("chart-add-widget").bounds().right() <= w.viewport_size().width + px(1.));
        assert!(w.find("chart-menu-n").bounds().right() <= w.viewport_size().width + px(1.));
        // A real touch catches the fling before the following menu/settings actions.
        // Mouse clicks do not resolve the portable recognizer's retained momentum.
        let position = w.find("chart-menu-n").bounds().center();
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            w.dispatch_event(
                gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                    id: gpui_kit::TouchId(390),
                    phase,
                    position,
                    predicted_position: None,
                    force: None,
                    timestamp: None,
                }),
                cx,
            );
        }
        w.click("chart-menu-n", cx);
        w.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        w.render_frame(cx);
        let viewport = screen.read(cx).charts.viewport_width.unwrap();
        let maximum = viewport - rems(2.25).to_pixels(w.rem_size());
        let canvas = w.find("board-map-canvas").bounds();
        assert!(canvas.size.width <= maximum + px(1.));
        assert!((w.find("chart-widget-n").bounds().size.width - px(441.)).abs() < px(1.));
        assert!((w.find("board-charts-view").bounds().size.width - px(900.)).abs() < px(1.));
        screen.update(cx, |s, cx| s.open_section(Section::Person, w, cx));
        w.render_frame(cx);
        assert!(w.try_find("map-settings-saved-issues").is_none());
        let map = screen.read(cx).charts.maps["dashboard:n"].clone();
        assert!(map.read(cx).chart_input_blocked);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        let map = screen.read(cx).charts.maps["dashboard:n"].clone();
        let position = w
            .find(format!("map-quick-{}-me", Uuid::from_u128(500)))
            .bounds()
            .center();
        *tap.borrow_mut() = Some(position);
        assert!(
            map.read(cx).viewport.unwrap().contains(&position),
            "Me must overlap the underlying Map canvas"
        );
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            w.dispatch_event(
                gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                    id: gpui_kit::TouchId(401),
                    phase,
                    position,
                    predicted_position: None,
                    force: None,
                    timestamp: None,
                }),
                cx,
            );
        }
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        let map = screen.read(cx).charts.maps["dashboard:n"].clone();
        assert!(
            screen
                .read(cx)
                .settings_snapshot()
                .filters
                .iter()
                .any(|filter| filter.current_user),
            "tap={:?}; settled_me={:?}; filters={:?}; tree={:?}; draft_revision={:?}; panel_dirty={:?}; map_blocked={}; map_dragging={:?}; body_scroll={:?}; parent_scroll={:?}",
            tap.borrow(),w.try_find(format!("map-quick-{}-me",Uuid::from_u128(500))).map(|element|element.bounds()),screen.read(cx).settings_snapshot().filters,screen.read(cx).settings_snapshot().filter_group,screen.read(cx).draft.as_ref().map(|draft|draft.revision),screen.read(cx).settings.as_ref().map(|settings|settings.read(cx).dirty),map.read(cx).chart_input_blocked,map.read(cx).dragging,screen.read(cx).charts.scroll.offset(),table.read(cx).scroll.offset()
        );
        assert!(map.read(cx).dragging.is_none());
        w.click("map-settings-apply", cx);
        w.render_frame(cx);
        assert!(!map.read(cx).chart_input_blocked);
        let d = screen.read(cx).settings_snapshot().chart_widgets[0].clone();
        screen.update(cx, |s, cx| s.edit_chart(d, w, cx));
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        let title_input = screen
            .read(cx)
            .charts
            .editor
            .as_ref()
            .unwrap()
            .title
            .clone();
        assert!(title_input.read(cx).focus_handle(cx).is_focused(w));
        assert!(w.try_find("map-find-dock-overlay").is_none());
        w.click("chart-section-Chart type", cx);
        w.render_frame(cx);
        assert!(!title_input.read(cx).focus_handle(cx).is_focused(w));
        assert!(
            !screen
                .read(cx)
                .charts
                .editor
                .as_ref()
                .unwrap()
                .open_sections
                .contains("Chart type")
        );
        let settings = w.find("chart-editor-settings").bounds();
        let preview = w.find("chart-editor-preview").bounds();
        assert!(settings.bottom() <= preview.top() + px(1.));
        assert!(w.find("chart-native-dialog").visible());
        assert!(w.find("map-find-dock-overlay").visible());
        w.click("chart-section-X-axis", cx);
        w.render_frame(cx);
        w.click(key_id("axis"), cx);
        w.render_frame(cx);
        assert_eq!(w.find(key_id("axis")).expanded(), Some(true));
        assert!(w.try_find("map-find-dock-overlay").is_none());
        w.press("escape", cx);
        w.render_frame(cx);
        let axis = screen.read(cx).charts.editor.as_ref().unwrap().choices["axis"].clone();
        assert_eq!(w.find(key_id("axis")).expanded(), Some(false));
        assert!(axis.read(cx).focus_handle(cx).is_focused(w));
        assert!(
            w.try_find("map-find-dock-overlay").is_none(),
            "closing the popup retains its trigger focus"
        );
        w.click("chart-section-Y-axis", cx);
        w.render_frame(cx);
        assert!(!axis.read(cx).focus_handle(cx).contains_focused(w, cx));
        assert!(w.find("map-find-dock-overlay").visible());
        w.click(key_id("axis"), cx);
        w.render_frame(cx);
        assert_eq!(w.find(key_id("axis")).expanded(), Some(true));
        assert!(w.try_find("map-find-dock-overlay").is_none());
        // The initial Group selection follows the fixture's sole Assignee option.
        w.press("up", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        let axis = screen.read(cx).charts.editor.as_ref().unwrap().choices["axis"].clone();
        assert_eq!(w.find(key_id("axis")).expanded(), Some(false));
        assert_eq!(
            screen
                .read(cx)
                .charts
                .editor
                .as_ref()
                .unwrap()
                .draft
                .widget
                .breakdown_column_id
                .as_deref(),
            Some(Uuid::from_u128(500).to_string().as_str())
        );
        assert!(axis.read(cx).focus_handle(cx).is_focused(w));
        assert!(w.try_find("map-find-dock-overlay").is_none());
        w.click("chart-section-X-axis", cx);
        w.render_frame(cx);
        assert!(!axis.read(cx).focus_handle(cx).contains_focused(w, cx));
        assert!(w.find("map-find-dock-overlay").visible());
        let title = screen
            .read(cx)
            .charts
            .editor
            .as_ref()
            .unwrap()
            .title
            .entity_id();
        screen.update(cx, |s, cx| s.open_section(Section::Filters, w, cx));
        w.render_frame(cx);
        assert!(w.find("map-native-settings-sheet").visible());
        assert!(screen.update(cx, |s, cx| s.dismiss_overlay(w, cx)));
        assert!(screen.read(cx).settings.is_none());
        assert_eq!(
            screen
                .read(cx)
                .charts
                .editor
                .as_ref()
                .unwrap()
                .title
                .entity_id(),
            title
        );
        screen.update(cx, |s, cx| s.open_section(Section::Filters, w, cx));
        w.render_frame(cx);
        w.click("map-settings-apply", cx);
        w.render_frame(cx);
        assert!(screen.read(cx).settings.is_none());
        assert_eq!(
            screen
                .read(cx)
                .charts
                .editor
                .as_ref()
                .unwrap()
                .title
                .entity_id(),
            title
        );
        assert!(screen.update(cx, |s, cx| s.dismiss_overlay(w, cx)));
        assert!(screen.read(cx).charts.editor.is_none());
        assert!(screen.read(cx).charts.scroll.offset().x < px(-100.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn charts_map_widget_uses_existing_map_camera_fullscreen_and_return_handlers(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(window, gpui_kit::size(px(1100.), px(1500.)));
    let camera = cx
        .update_window(window, |_, w, cx| {
            let d = definition("m", Kind::Map);
            let screen = mount(&table, vec![d], w, cx);
            w.render_frame(cx);
            let map = screen.read(cx).charts.maps["dashboard:m"].clone();
            assert!(map.read(cx).embedded_map);
            assert!(map.read(cx).draft_key.is_none());
            assert!(map.read(cx).request.is_none());
            assert_eq!(map.read(cx).points().len(), 1);
            assert!(w.find("map-fit-all").visible());
            assert!((map.read(cx).viewport.unwrap().size.height - px(380.)).abs() < px(1.));
            w.click("map-fit-all", cx);
            map.read(cx).camera
        })
        .unwrap();
    cx.simulate_window_resize(window, gpui_kit::size(px(550.), px(1500.)));
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        let map = screen.read(cx).charts.maps["dashboard:m"].clone();
        assert!((map.read(cx).viewport.unwrap().size.height - px(330.)).abs() < px(1.));
    })
    .unwrap();
    cx.simulate_window_resize(window, gpui_kit::size(px(1100.), px(1500.)));
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        screen.update(cx, |s, cx| s.chart_command("m", "fullscreen", w, cx));
        w.render_frame(cx);
        let map = screen.read(cx).charts.maps["fullscreen:m"].clone();
        assert!(map.read(cx).chart_map_fullscreen);
        assert!((map.read(cx).viewport.unwrap().size.height - px(800.)).abs() < px(1.));
        w.press("escape", cx);
        w.render_frame(cx);
        let normal = screen.read(cx).charts.maps["dashboard:m"].clone();
        assert_eq!(normal.read(cx).camera, camera);
        assert!((normal.read(cx).viewport.unwrap().size.height - px(380.)).abs() < px(1.));
    })
    .unwrap();
    for (presentation, width) in [
        (UiPresentation::Desktop, 1100.),
        (UiPresentation::Mobile, 420.),
    ] {
        cx.simulate_window_resize(window, gpui_kit::size(px(width), px(900.)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(presentation, cx);
                let mut schema = crate::groups::columns::tests::snapshot(160);
                schema.columns.truncate(1);
                schema.columns[0].kind = ColumnKind::Location;
                schema.columns[0].title = "Venue".into();
                table.columns.accepted = Some(schema);
            });
            let mut widget = definition("m", Kind::Map);
            widget.breakdown_column_id = None;
            let screen = mount(&table, vec![widget.clone()], w, cx);
            screen.update(cx, |screen, cx| screen.edit_chart(widget, w, cx));
            w.render_frame(cx);
            w.click("chart-section-Chart type", cx);
            w.render_frame(cx);
            let section = w.find("chart-section-Locations").bounds();
            let field = w.find("chart-location-field").bounds();
            let label = w.find("chart-location-label").bounds();
            let trigger = w.find(key_id("location")).bounds();
            let description = w.find("chart-location-description").bounds();
            let style = w.text_style();
            let measured_label = w.text_system().shape_line("Location column".into(), px(14.),
                &[style.to_run("Location column".len())], None).width;
            let measured_option = w.text_system().shape_line("Choose a Location column".into(), px(14.),
                &[style.to_run("Choose a Location column".len())], None).width;
            // NoopTextSystem uses fixed 0.6em glyphs, wider than the production font.
            let natural_row_width = measured_label + measured_option + px(24.);
            if presentation.is_touch() {
                assert!(natural_row_width < field.size.width);
                assert!(label.top() < trigger.bottom() && trigger.top() < label.bottom(),
                    "{presentation:?}: fitting label and picker share a row; label={label:?}; trigger={trigger:?}; field={field:?}");
                assert!(trigger.left() >= label.right() - px(1.));
            } else {
                assert!(natural_row_width > field.size.width);
                assert!((trigger.top() - label.bottom()).abs() < px(1.),
                    "{presentation:?}: non-fitting picker wraps below label; label={label:?}; trigger={trigger:?}; field={field:?}");
                assert!((trigger.left() - field.left()).abs() < px(1.));
            }
            assert!((trigger.size.width - measured_option - px(24.)).abs() < px(1.));
            assert!((trigger.size.height - px(20.)).abs() < px(1.));
            assert!(
                trigger.size.width < field.size.width - px(20.),
                "{presentation:?}: the Location picker keeps its natural option width"
            );
            assert!(
                (field.left() - section.left()).abs() < px(2.),
                "{presentation:?}: Locations has no extra content inset"
            );
            assert!((field.top() - section.bottom()).abs() < px(2.));
            assert!((description.left() - field.left()).abs() < px(1.));
            assert!((description.top() - field.bottom() - px(14.)).abs() < px(1.));
            assert!(
                (w.find("chart-include-subitems").bounds().top() - description.bottom() - px(14.))
                    .abs()
                    < px(1.)
            );
            w.click("chart-dialog-close", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}
