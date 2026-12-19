use super::*;
use gpui_kit::{Hsla, PathBuilder, relative};

struct Scale {
    minimum: f64,
    maximum: f64,
    ticks: Vec<f64>,
}
impl Scale {
    fn new(values: impl IntoIterator<Item = f64>, whole: bool) -> Self {
        let (mut minimum, mut maximum) = (0f64, 0f64);
        for value in values {
            minimum = minimum.min(value);
            maximum = maximum.max(value);
        }
        if minimum == maximum {
            maximum = minimum + 1.;
        }
        let rough = (maximum - minimum) / 4.;
        let magnitude = 10f64.powf(rough.log10().floor());
        let fraction = rough / magnitude;
        let mut step = (if fraction <= 1. {
            1.
        } else if fraction <= 2. {
            2.
        } else if fraction <= 5. {
            5.
        } else {
            10.
        }) * magnitude;
        if whole {
            step = step.ceil().max(1.);
        }
        minimum = (minimum / step).floor() * step;
        maximum = (maximum / step).ceil() * step;
        let ticks = (0..=((maximum - minimum) / step).round() as usize)
            .map(|i| minimum + i as f64 * step)
            .collect();
        Self {
            minimum,
            maximum,
            ticks,
        }
    }
    fn position(&self, value: f64) -> f32 {
        ((self.maximum - value) / (self.maximum - self.minimum)) as f32
    }
}
fn color(value: &str, index: usize, cx: &App) -> Hsla {
    // These colors are the application chart's categorical data palette.
    const COLORS: [&str; 10] = [
        "#579bfc", "#00c875", "#fdab3d", "#a25ddc", "#e2445c", "#26ada6", "#ffcb00", "#037f4c",
        "#ff158a", "#784bd1",
    ];
    Hsla::parse_hex(if value.is_empty() {
        COLORS[index % COLORS.len()]
    } else {
        value
    })
    .unwrap_or(cx.theme().primary)
}
fn categories(widget: &Widget, definition: &Definition) -> Vec<(String, String)> {
    let pie = matches!(widget.kind, Kind::Pie | Kind::Donut);
    let mut result = Vec::new();
    for series in &widget.series {
        for point in &series.points {
            let key = if pie {
                format!("{}:{}", series.id, point.key)
            } else {
                point.key.clone()
            };
            if pie || !result.iter().any(|(id, _)| id == &key) {
                result.push((key, point.label.clone()));
            }
        }
    }
    if definition.date_column_id.is_some() {
        result.sort_by(|a, b| a.0.cmp(&b.0));
    }
    result
}
fn signature(widget: &Definition) -> String {
    format!(
        "{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}",
        widget.kind,
        widget.breakdown_column_id,
        widget.date_column_id,
        widget.stack_column_id,
        widget.aggregation,
        widget.value_column_id,
        widget.date_bucket
    )
}
fn short(value: &str) -> String {
    if value.chars().count() > 14 {
        value.chars().take(13).collect::<String>() + "…"
    } else {
        value.into()
    }
}
#[derive(Clone, Copy)]
enum Page {
    Categories,
    Series,
    Data,
}

impl ViewScreen {
    fn select_chart(
        &mut self,
        key: &str,
        label: String,
        value: f64,
        series: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self.charts.presentations.get_mut(key) {
            state.selection = Some((label, value, series));
        }
        cx.notify();
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn chart_pager(
        &self,
        key: &str,
        total: usize,
        page: usize,
        size: usize,
        unit: &'static str,
        field: Page,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if total <= size {
            return None;
        }
        let last = total.saturating_sub(1) / size;
        let mut buttons = div().flex().gap(rems(0.125));
        for (name, next, disabled) in [
            ("First", 0, page == 0),
            ("Previous", page.saturating_sub(1), page == 0),
            ("Next", (page + 1).min(last), page == last),
            ("Last", last, page == last),
        ] {
            let key = key.to_owned();
            buttons = buttons.child(
                map_button(key_id(&format!("{key}-{unit}-{name}")), name)
                    .outline()
                    .disabled(disabled)
                    .on_click(cx.listener(move |screen, _, _, cx| {
                        if let Some(s) = screen.charts.presentations.get_mut(&key) {
                            match field {
                                Page::Categories => s.page = next,
                                Page::Series => s.series_page = next,
                                Page::Data => s.data_page = next,
                            }
                            if !matches!(field, Page::Data) {
                                s.selection = None;
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        Some(
            div()
                .id(key_id(&format!("{key}-{unit}-pager")))
                .test_support()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(rems(0.375))
                .mt(rems(0.375))
                .mb_3()
                .text_xs()
                .child(format!(
                    "{}–{} of {} {unit}",
                    grouped_number(page * size + 1),
                    grouped_number(total.min((page + 1) * size)),
                    grouped_number(total)
                ))
                .child(buttons)
                .into_any_element(),
        )
    }
    fn chart_mark(
        &self,
        key: &str,
        id: &str,
        point: &ChartPoint,
        series: Option<String>,
        fill: Option<Hsla>,
        cx: &mut Context<Self>,
    ) -> Button {
        let selection = key.to_owned();
        let label = point.label.clone();
        let value = point.value;
        let tooltip = match &series {
            Some(series) => format!("{series}, {label}: {}", number(value)),
            None => format!("{label}: {}", number(value)),
        };
        Button::new(key_id(&format!("{key}-mark-{id}")))
            .ghost()
            .p_0()
            .h_auto()
            .min_w_0()
            .accessibility_label(tooltip.clone())
            .tooltip(tooltip)
            .when_some(fill, |button, fill| {
                button.custom(
                    ButtonCustomVariant::new(cx)
                        .color(fill)
                        .hover(fill.opacity(0.8))
                        .active(fill.opacity(0.8))
                        .foreground(cx.theme().foreground),
                )
            })
            .on_click(cx.listener(move |screen, _, _, cx| {
                screen.select_chart(&selection, label.clone(), value, series.clone(), cx)
            }))
    }
    pub(super) fn render_chart_widget(
        &mut self,
        widget: &Widget,
        definition: &Definition,
        context: &str,
        configure: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("{context}:{}", widget.id);
        let sig = signature(definition);
        let state = self.charts.presentations.entry(key.clone()).or_default();
        if state.signature != sig {
            state.page = 0;
            state.series_page = 0;
            state.data_page = 0;
            state.signature = sig;
        }
        let values = categories(widget, definition);
        let page = state.page.min(values.len().saturating_sub(1) / 100);
        let series_page = state
            .series_page
            .min(widget.series.len().saturating_sub(1) / 20);
        let data_open = state.data_open;
        let data_page = state.data_page;
        let selection = state.selection.clone();
        let width = state.width;
        let mut body = div()
            .id(key_id(&format!("{key}-content")))
            .test_support()
            .min_w_0();
        if !widget.issues.is_empty() {
            let definition = definition.clone();
            body = body.child(
                div()
                    .id(key_id(&format!("{key}-issues")))
                    .role(Role::Status)
                    .p_3()
                    .mb(rems(0.625))
                    .rounded(rems(0.25))
                    .bg(cx.theme().muted)
                    .text_xs()
                    .children(
                        widget
                            .issues
                            .iter()
                            .map(|issue| div().my(rems(0.1875)).child(issue.clone())),
                    )
                    .when(configure, |row| {
                        row.child(
                            map_button(key_id(&format!("{key}-open-settings")), "Open settings")
                                .ghost()
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.edit_chart(definition.clone(), w, cx)
                                })),
                        )
                    }),
            );
        }
        if widget.kind == Kind::Map {
            if let Some(map) = self.charts.maps.get(&key) {
                let maximum = self
                    .charts
                    .viewport_width
                    .map(|width| (width - rems(2.25).to_pixels(w.rem_size())).max(px(1.)));
                body = body.child(
                    div()
                        .id(key_id(&format!("{key}-map")))
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .when(context == "dashboard", |map| {
                            map.when_some(maximum, |map, width| map.max_w(width))
                        })
                        .child(map.clone()),
                );
            }
            return body
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_2()
                        .text_size(rems(0.6875))
                        .text_color(cx.theme().muted_foreground)
                        .mt(rems(0.625))
                        .mb_1()
                        .child(format!(
                            "{} matching items",
                            grouped_number(widget.matched_items)
                        ))
                        .child(format!(
                            "{} locations plotted",
                            grouped_number(widget.plotted_items)
                        )),
                )
                .into_any_element();
        }
        let count = definition.aggregation == Calculation::Count;
        let line = matches!(widget.kind, Kind::Line | Kind::Area);
        let pie = matches!(widget.kind, Kind::Pie | Kind::Donut);
        let stacked = widget.kind == Kind::StackedBar || (!line && !pie && widget.series.len() > 1);
        if widget.kind != Kind::Number && widget.plotted_items > 0 {
            body = body.children(self.chart_pager(
                &key,
                values.len(),
                page,
                100,
                "categories",
                Page::Categories,
                cx,
            ));
            if pie && values.len() > 100 {
                body=body.child(div().text_xs().text_color(cx.theme().muted_foreground).mb(rems(0.625)).child("The “Other pages” slice keeps the pie proportional to the complete total."));
            }
            if (stacked || line) && widget.series.len() > 20 {
                body = body
                    .children(self.chart_pager(
                        &key,
                        widget.series.len(),
                        series_page,
                        20,
                        "series",
                        Page::Series,
                        cx,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .mb(rems(0.625))
                            .child(
                                "Only the displayed series are drawn. Totals include all series.",
                            ),
                    );
            }
        }
        let zero = widget
            .series
            .iter()
            .all(|s| s.points.iter().all(|p| p.value == 0.));
        let negative = widget
            .series
            .iter()
            .any(|s| s.points.iter().any(|p| p.value < 0.));
        if widget.kind == Kind::Number {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p_3()
                    .min_h(rems(if context == "editor" { 21.25 } else { 8.75 }))
                    .child(
                        div()
                            .id(key_id(&format!("{key}-number")))
                            .test_support()
                            .font_medium()
                            .text_size(rems(if context == "editor" { 6.25 } else { 4. }))
                            .line_height(relative(1.2))
                            .child(number(widget.total)),
                    )
                    .child(
                        div()
                            .mt(rems(0.3125))
                            .text_color(cx.theme().muted_foreground)
                            .child(if count {
                                "Items"
                            } else {
                                calculation(definition.aggregation)
                            }),
                    ),
            );
        } else if widget.plotted_items == 0 || pie && (zero || negative) {
            let (title, help) = if widget.plotted_items == 0 {
                (
                    "No data to display",
                    "Choose other filters or columns in Settings.",
                )
            } else if zero {
                (
                    "All values are zero",
                    "Choose another calculation, or open View data to inspect the result.",
                )
            } else {
                (
                    "Negative values need a bar or line chart",
                    "Open Settings to change the chart type, or View data to inspect every value.",
                )
            };
            let definition = definition.clone();
            body = body.child(
                div()
                    .id(key_id(&format!("{key}-empty")))
                    .role(Role::Status)
                    .py(rems(2.1875))
                    .px_3()
                    .min_h(rems(11.25))
                    .text_color(cx.theme().muted_foreground)
                    .child(div().font_semibold().child(title))
                    .child(div().text_size(rems(0.8125)).my_3().child(help))
                    .when(configure && (widget.plotted_items == 0 || !zero), |row| {
                        row.child(
                            map_button(key_id(&format!("{key}-empty-settings")), "Settings")
                                .outline()
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.edit_chart(definition.clone(), w, cx)
                                })),
                        )
                    }),
            );
        } else if pie {
            body = body.child(self.render_pie(&key, widget, page, context, cx));
        } else {
            let (min_width, min_height): (f32, f32) = if line {
                (
                    (values.len().saturating_sub(page * 100).min(100) * 65).max(620) as f32,
                    270.,
                )
            } else if stacked {
                (
                    (values.len().saturating_sub(page * 100).min(100) * 45).max(620) as f32,
                    280.,
                )
            } else {
                (
                    (values.len().saturating_sub(page * 100).min(100) * 70).max(460) as f32,
                    250.,
                )
            };
            let height = if context == "editor" {
                min_height.max(if w.viewport_size().width <= px(700.) {
                    200.
                } else {
                    380.
                })
            } else if context == "fullscreen" {
                min_height.max(f32::from(w.viewport_size().height) - 248.)
            } else {
                min_height
            };
            let drawing_height = if context == "editor" {
                min_height
            } else {
                height
            };
            let plot = self.render_xy(
                &key,
                widget,
                &values,
                page,
                series_page,
                width.max(min_width),
                drawing_height,
                line,
                stacked,
                count,
                cx,
            );
            let measured = key.clone();
            let measuring = cx.weak_entity();
            let scroll = self.charts.presentations[&key].plot_scroll.clone();
            body = body.child(
                div()
                    .id(key_id(&format!("{key}-plot-scroll")))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&scroll)
                    .on_prepaint(move |bounds, w, cx| {
                        let measuring = measuring.clone();
                        w.defer(cx, move |_, cx| {
                            let _ = measuring.update(cx, |s, cx| {
                                let Some(state) = s.charts.presentations.get_mut(&measured) else {
                                    return;
                                };
                                let width = f32::from(bounds.size.width);
                                if (state.width - width).abs() > 0.5 {
                                    state.width = width;
                                    cx.notify();
                                }
                            });
                        });
                    })
                    .child(
                        div()
                            .id(key_id(&format!("{key}-plot-frame")))
                            .test_support()
                            .w(px(width.max(min_width)))
                            .h(px(height))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .child(plot),
                    ),
            );
        }
        if stacked || (line && widget.series.len() > 1) {
            let mut legend = div()
                .id(key_id(&format!("{key}-series-legend")))
                .test_support()
                .flex()
                .flex_wrap()
                .gap(rems(0.875))
                .my_2();
            for (index, series) in widget
                .series
                .iter()
                .enumerate()
                .skip(series_page * 20)
                .take(20)
            {
                legend = legend.child(
                    div()
                        .id(key_id(&format!("{key}-series-legend-{}", series.id)))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap(rems(0.3125))
                        .text_xs()
                        .child(
                            div()
                                .id(key_id(&format!("{key}-series-legend-{}-swatch", series.id)))
                                .test_support()
                                .size(rems(0.625))
                                .rounded(rems(0.125))
                                .bg(color(&series.color, index, cx)),
                        )
                        .child(
                            div()
                                .id(key_id(&format!("{key}-series-legend-{}-label", series.id)))
                                .test_support()
                                .aria_label(series.name.clone())
                                .child(series.name.clone()),
                        ),
                );
            }
            body = body.child(legend);
        }
        if let Some((label, value, series)) = selection {
            let key = key.clone();
            body = body.child(
                div()
                    .id(key_id(&format!("{key}-selection")))
                    .test_support()
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .gap(rems(0.375))
                    .my(rems(0.75))
                    .px(rems(0.625))
                    .py(rems(0.4375))
                    .rounded(rems(0.25))
                    .bg(cx.theme().muted)
                    .text_xs()
                    .child(format!(
                        "{}{label}:",
                        series.map_or(String::new(), |s| format!("{s} · ")),
                    ))
                    .child(div().font_bold().child(number(value)))
                    .child(
                        Button::new(key_id(&format!("{key}-clear")))
                            .ghost()
                            .h_auto()
                            .border_0()
                            .px(rems(0.375))
                            .py(rems(0.125))
                            .child(
                                gpui_kit::component::Icon::new(IconName::Close).size(rems(1.125)),
                            )
                            .accessibility_label("Clear chart selection")
                            .ml_auto()
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(state) = s.charts.presentations.get_mut(&key) {
                                    state.selection = None;
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let mut footer = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .text_size(rems(0.6875))
            .text_color(cx.theme().muted_foreground)
            .mt(rems(0.625))
            .mb_1()
            .child(format!(
                "{} matching {}",
                grouped_number(widget.matched_items),
                if definition.include_subitems {
                    "items and subitems"
                } else {
                    "items"
                }
            ));
        if widget.kind != Kind::Number {
            footer = footer
                .child(format!("{} plotted", grouped_number(widget.plotted_items)))
                .child(format!(
                    "{}: {}",
                    if count || definition.aggregation == Calculation::Sum {
                        "Total".into()
                    } else {
                        format!("Overall {}", calculation(definition.aggregation))
                    },
                    number(widget.total)
                ));
        }
        body = body.child(footer);
        if widget.kind != Kind::Number && !widget.series.is_empty() {
            let state_key = key.clone();
            body = body.child(
                div().flex().mt_2().child(
                    Button::new(key_id(&format!("{key}-view-data")))
                        .accessibility_label("View data")
                        .ghost()
                        .h_auto()
                        .p_0()
                        .border_0()
                        .line_height(relative(1.2))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .child(
                                    gpui_kit::component::Icon::new(if data_open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .size(rems(0.625)),
                                )
                                .child("View data"),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(state) = s.charts.presentations.get_mut(&state_key) {
                                state.data_open = !state.data_open;
                            }
                            cx.notify();
                        })),
                ),
            );
            if data_open {
                let rows: Vec<_> = widget
                    .series
                    .iter()
                    .flat_map(|s| s.points.iter().map(move |p| (s, p)))
                    .collect();
                let data_page = data_page.min(rows.len().saturating_sub(1) / 100);
                body = body.children(self.chart_pager(
                    &key,
                    rows.len(),
                    data_page,
                    100,
                    "data rows",
                    Page::Data,
                    cx,
                ));
                let mut table = div().w_full().text_xs();
                table = table.child(
                    div()
                        .flex()
                        .bg(cx.theme().muted)
                        .font_medium()
                        .child(data_cell("Category"))
                        .child(data_cell("Series"))
                        .child(data_cell(if count {
                            "Count"
                        } else {
                            calculation(definition.aggregation)
                        })),
                );
                for (series, point) in rows.iter().skip(data_page * 100).take(100) {
                    table = table.child(
                        div()
                            .id(key_id(&format!("{key}-data-{}-{}", series.id, point.key)))
                            .test_support()
                            .flex()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(data_cell(&point.label))
                            .child(data_cell(&series.name))
                            .child(data_cell(&number(point.value))),
                    );
                }
                let scroll = self.charts.presentations[&key].data_scroll.clone();
                body = body.child(
                    div()
                        .id(key_id(&format!("{key}-data-scroll")))
                        .test_support()
                        .max_h(rems(16.25))
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .child(table),
                );
            }
        }
        body.into_any_element()
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn render_xy(
        &self,
        key: &str,
        widget: &Widget,
        categories: &[(String, String)],
        page: usize,
        series_page: usize,
        width: f32,
        height: f32,
        line: bool,
        stacked: bool,
        count: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let visible: Vec<_> = categories.iter().skip(page * 100).take(100).collect();
        let series: Vec<_> = widget
            .series
            .iter()
            .enumerate()
            .skip(series_page * 20)
            .take(20)
            .collect();
        let scale = if stacked {
            let mut totals: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
            for s in &widget.series {
                for p in &s.points {
                    let total = totals.entry(&p.key).or_default();
                    if p.value >= 0. {
                        total.0 += p.value;
                    } else {
                        total.1 += p.value;
                    }
                }
            }
            Scale::new(totals.values().flat_map(|(a, b)| [*a, *b]), count)
        } else {
            Scale::new(
                widget
                    .series
                    .iter()
                    .flat_map(|s| s.points.iter().map(|p| p.value)),
                count,
            )
        };
        let plot = height
            - if line {
                90.
            } else if stacked {
                95.
            } else {
                80.
            };
        let top = if stacked { 15. } else { 20. };
        let left = if line { 45. } else { 40. };
        let right = if line { 20. } else { 10. };
        let mut root = div()
            .id(key_id(&format!("{key}-plot")))
            .test_support()
            .relative()
            .w(px(width))
            .h(px(height))
            .flex_shrink_0()
            .text_size(rems(0.6875));
        for tick in &scale.ticks {
            let y = top + plot * scale.position(*tick);
            root = root
                .child(
                    div()
                        .absolute()
                        .left(px(left))
                        .right(px(right))
                        .top(px(y))
                        .h(px(0.6))
                        .bg(cx.theme().border),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(y - 6.))
                        .w(px(left - 8.))
                        .text_right()
                        .text_color(cx.theme().muted_foreground)
                        .child(number(*tick)),
                );
        }
        if line {
            let slot = (width - 80.) / (visible.len().saturating_sub(1).max(1)) as f32;
            let x = |index: usize| {
                if visible.len() == 1 {
                    width / 2.
                } else {
                    50. + index as f32 * slot
                }
            };
            for (index, entry) in series {
                let marks: Vec<_> = visible
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (id, _))| {
                        entry
                            .points
                            .iter()
                            .find(|p| &p.key == id)
                            .map(|p| (p, x(i), top + plot * scale.position(p.value)))
                    })
                    .collect();
                let points: Vec<_> = marks.iter().map(|(_, x, y)| (*x, *y)).collect();
                let origin = top + plot * scale.position(0.);
                let shade = color(&entry.color, index, cx);
                let area = widget.kind == Kind::Area;
                root = root.child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, w, _| {
                            if points.len() > 1 {
                                if area {
                                    let mut fill = PathBuilder::fill();
                                    fill.move_to(
                                        bounds.origin
                                            + gpui_kit::point(px(points[0].0), px(origin)),
                                    );
                                    for (x, y) in &points {
                                        fill.line_to(
                                            bounds.origin + gpui_kit::point(px(*x), px(*y)),
                                        );
                                    }
                                    fill.line_to(
                                        bounds.origin
                                            + gpui_kit::point(
                                                px(points.last().unwrap().0),
                                                px(origin),
                                            ),
                                    );
                                    fill.close();
                                    if let Ok(path) = fill.build() {
                                        w.paint_path(path, shade.opacity(0.18));
                                    }
                                }
                                let mut path = PathBuilder::stroke(px(3.));
                                for (i, (x, y)) in points.iter().enumerate() {
                                    let p = bounds.origin + gpui_kit::point(px(*x), px(*y));
                                    if i == 0 {
                                        path.move_to(p);
                                    } else {
                                        path.line_to(p);
                                    }
                                }
                                if let Ok(path) = path.build() {
                                    w.paint_path(path, shade);
                                }
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                );
                for (point, x, y) in marks {
                    root = root.child(
                        self.chart_mark(
                            key,
                            &format!("{}:{}", entry.id, point.key),
                            point,
                            (widget.series.len() > 1).then(|| entry.name.clone()),
                            Some(shade),
                            cx,
                        )
                        .absolute()
                        .left(px(x - 5.))
                        .top(px(y - 5.))
                        .size(px(10.))
                        .rounded_full()
                        .bg(shade)
                        .border_1()
                        .border_color(cx.theme().background),
                    );
                }
            }
            for (index, (_, name)) in visible.iter().enumerate() {
                root = root.child(
                    div()
                        .absolute()
                        .left(px(x(index) - 35.))
                        .top(px(height - 48.))
                        .w(px(70.))
                        .text_center()
                        .text_color(cx.theme().muted_foreground)
                        .child(short(name)),
                );
            }
        } else if stacked {
            let slot = (width - 55.) / visible.len().max(1) as f32;
            let bar = 28f32.min(slot * 0.7);
            for (index, (id, name)) in visible.iter().enumerate() {
                let (mut positive, mut negative) = (0., 0.);
                let x = 42. + index as f32 * slot;
                for (series_index, entry) in &series {
                    if let Some(point) = entry.points.iter().find(|p| &p.key == id) {
                        let offset = if point.value >= 0. {
                            positive
                        } else {
                            negative
                        };
                        let end = offset + point.value;
                        if point.value >= 0. {
                            positive = end
                        } else {
                            negative = end
                        }
                        let y = top + scale.position(offset).min(scale.position(end)) * plot;
                        let h = (scale.position(end) - scale.position(offset)).abs() * plot;
                        root = root.child(
                            self.chart_mark(
                                key,
                                &format!("{}:{}", entry.id, point.key),
                                point,
                                Some(entry.name.clone()),
                                Some(color(&entry.color, *series_index, cx)),
                                cx,
                            )
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .w(px(bar))
                            .h(px(h))
                            .rounded_none()
                            .bg(color(&entry.color, *series_index, cx)),
                        );
                    }
                }
                root = root.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(height - 63.))
                        .w(px(slot))
                        .text_color(cx.theme().muted_foreground)
                        .child(name.clone()),
                );
            }
        } else if let Some(entry) = widget.series.first() {
            let points: Vec<_> = entry.points.iter().skip(page * 100).take(100).collect();
            let slot = (width - 60.) / points.len().max(1) as f32;
            let bar = 50f32.min(slot * 0.7);
            for (index, point) in points.iter().enumerate() {
                let x = 44. + index as f32 * slot + (slot - bar) / 2.;
                let h = ((scale.position(point.value) - scale.position(0.)).abs() * plot).max(1.);
                let y = top + scale.position(point.value).min(scale.position(0.)) * plot;
                root = root.child(
                    self.chart_mark(
                        key,
                        &point.key,
                        point,
                        None,
                        Some(color(&point.color, page * 100 + index, cx)),
                        cx,
                    )
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(bar))
                    .h(px(h))
                    .rounded(px(3.))
                    .bg(color(&point.color, page * 100 + index, cx)),
                );
                root = root
                    .child(
                        div()
                            .absolute()
                            .left(px(x - 10.))
                            .top(px(if point.value < 0. {
                                34. + scale.position(point.value) * plot
                            } else {
                                12f32.max(14. + scale.position(point.value) * plot)
                            } - 6.))
                            .w(px(bar + 20.))
                            .text_center()
                            .child(number(point.value)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(x + bar / 2. - 35.))
                            .top(px(height - 40.))
                            .w(px(70.))
                            .text_center()
                            .text_color(cx.theme().muted_foreground)
                            .child(short(&point.label)),
                    );
            }
        }
        root.into_any_element()
    }
    fn render_pie(
        &self,
        key: &str,
        widget: &Widget,
        page: usize,
        context: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut points: Vec<_> = widget
            .series
            .iter()
            .flat_map(|s| {
                s.points.iter().map(move |p| {
                    let mut p = p.clone();
                    p.key = format!("{}:{}", s.id, p.key);
                    if widget.series.len() > 1 {
                        p.label = format!("{} · {}", s.name, p.label);
                    }
                    p
                })
            })
            .collect();
        let total: f64 = points.iter().map(|p| p.value).sum();
        let other = total
            - points
                .iter()
                .skip(page * 100)
                .take(100)
                .map(|p| p.value)
                .sum::<f64>();
        points = points.into_iter().skip(page * 100).take(100).collect();
        if other > 0. {
            let mut point = points.first().cloned().unwrap();
            point.key = "$other-pages".into();
            point.label = "Other pages".into();
            point.value = other;
            point.color = "#aab2c5".into();
            points.push(point);
        }
        let size = if context == "editor" { 380f32 } else { 240. };
        let radius = size * 95. / 240.;
        let inner = if widget.kind == Kind::Donut {
            size * 52. / 240.
        } else {
            0.
        };
        let center = size / 2.;
        let mut angle = -std::f64::consts::FRAC_PI_2;
        let mut graph = div()
            .id(key_id(&format!("{key}-pie")))
            .relative()
            .w(px(size))
            .h(px(size))
            .flex_shrink_0();
        let mut legend = div()
            .id(key_id(&format!("{key}-pie-legend")))
            .flex_1()
            .min_w(rems(8.4375))
            .max_h(rems(18.75))
            .overflow_y_scroll();
        let bounds = Rc::new(RefCell::new(Bounds::<Pixels>::default()));
        let sectors: Vec<_> = points
            .iter()
            .map(|p| {
                let start = angle;
                angle += p.value / total * std::f64::consts::TAU;
                (start, angle, p.clone())
            })
            .collect();
        let painted = sectors.clone();
        let background = cx.theme().background;
        let colors: Vec<_> = points
            .iter()
            .enumerate()
            .map(|(i, p)| color(&p.color, page * 100 + i, cx))
            .collect();
        let paint_colors = colors.clone();
        graph = graph.child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, w, _| {
                    for (index, (start, end, point)) in painted.iter().enumerate() {
                        for outline in [false, true] {
                            if outline && point.value == total {
                                continue;
                            }
                            let mut path = if outline {
                                PathBuilder::stroke(px(size / 120.))
                            } else {
                                PathBuilder::fill()
                            };
                            let c = bounds.origin + gpui_kit::point(px(center), px(center));
                            path.move_to(c);
                            let steps = (((end - start).abs() * radius as f64) / 3.).ceil().max(1.)
                                as usize;
                            for step in 0..=steps {
                                let a = start + (end - start) * step as f64 / steps as f64;
                                path.line_to(
                                    c + gpui_kit::point(
                                        px(a.cos() as f32 * radius),
                                        px(a.sin() as f32 * radius),
                                    ),
                                );
                            }
                            path.close();
                            if let Ok(path) = path.build() {
                                w.paint_path(
                                    path,
                                    if outline {
                                        background
                                    } else {
                                        paint_colors[index]
                                    },
                                );
                            }
                        }
                    }
                    if inner > 0. {
                        w.paint_quad(gpui_kit::quad(
                            Bounds::new(
                                bounds.origin
                                    + gpui_kit::point(px(center - inner), px(center - inner)),
                                gpui_kit::size(px(inner * 2.), px(inner * 2.)),
                            ),
                            px(inner),
                            background,
                            gpui_kit::Edges::default(),
                            background,
                            gpui_kit::BorderStyle::Solid,
                        ));
                    }
                },
            )
            .absolute()
            .inset_0(),
        );
        for (index, (start, end, point)) in sectors.iter().enumerate() {
            let middle = (start + end) / 2.;
            let mark_radius = (radius + inner) / 2.;
            let x = center + middle.cos() as f32 * mark_radius;
            let y = center + middle.sin() as f32 * mark_radius;
            let pointer_bounds = bounds.clone();
            let hit_sectors = sectors.clone();
            let state_key = key.to_owned();
            let keyboard_point = point.clone();
            graph = graph.child(
                Button::new(key_id(&format!("{key}-mark-{}", point.key)))
                    .ghost()
                    .p_0()
                    .size(px(18.))
                    .absolute()
                    .left(px(x - 9.))
                    .top(px(y - 9.))
                    .accessibility_label(format!("{}: {}", point.label, number(point.value)))
                    .on_click(cx.listener(move |screen, event, _, cx| {
                        if matches!(event, gpui_kit::ClickEvent::Keyboard(_)) {
                            screen.select_chart(
                                &state_key,
                                keyboard_point.label.clone(),
                                keyboard_point.value,
                                None,
                                cx,
                            );
                            return;
                        }
                        if let Some(point) = pie_hit(
                            event.position() - pointer_bounds.borrow().origin,
                            center,
                            radius,
                            inner,
                            &hit_sectors,
                        ) {
                            screen.select_chart(
                                &state_key,
                                point.label.clone(),
                                point.value,
                                None,
                                cx,
                            );
                        }
                    })),
            );
            let _ = index;
            legend = legend.child(
                self.chart_mark(key, &format!("legend-{}", point.key), point, None, None, cx)
                    .w_full()
                    .px(rems(0.125))
                    .py(rems(0.375))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.4375))
                            .w_full()
                            .text_xs()
                            .child(
                                div()
                                    .size(rems(0.625))
                                    .rounded(rems(0.125))
                                    .bg(colors[index]),
                            )
                            .child(point.label.clone())
                            .child(div().ml_auto().font_medium().child(number(point.value))),
                    ),
            );
        }
        let pointer_bounds = bounds.clone();
        let state_key = key.to_owned();
        let click_sectors = sectors;
        graph = graph
            .on_prepaint(move |b, _, _| *bounds.borrow_mut() = b)
            .on_click(
                cx.listener(move |screen, event: &gpui_kit::ClickEvent, _, cx| {
                    if let Some(point) = pie_hit(
                        event.position() - pointer_bounds.borrow().origin,
                        center,
                        radius,
                        inner,
                        &click_sectors,
                    ) {
                        screen.select_chart(&state_key, point.label.clone(), point.value, None, cx);
                    }
                }),
            );
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap_3()
            .min_h(rems(if context == "editor" { 26.25 } else { 15.625 }))
            .child(graph)
            .child(legend)
            .into_any_element()
    }
}
fn pie_hit(
    position: Point<Pixels>,
    center: f32,
    radius: f32,
    inner: f32,
    sectors: &[(f64, f64, ChartPoint)],
) -> Option<&ChartPoint> {
    let x = f32::from(position.x) - center;
    let y = f32::from(position.y) - center;
    let distance = x.hypot(y);
    if distance > radius || distance < inner {
        return None;
    }
    let mut angle = (y as f64).atan2(x as f64);
    if angle < -std::f64::consts::FRAC_PI_2 {
        angle += std::f64::consts::TAU;
    }
    sectors
        .iter()
        .find(|(start, end, _)| angle >= *start && angle < *end)
        .map(|(_, _, p)| p)
}
fn data_cell(value: &str) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .px_2()
        .py(rems(0.3125))
        .child(value.to_owned())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn charts_numeric_scale_includes_zero_and_uses_complete_signed_values() {
        let scale = Scale::new([-3., 12., 0.], false);
        assert_eq!(scale.ticks, vec![-5., 0., 5., 10., 15.]);
        assert_eq!(scale.position(-5.), 1.);
        assert_eq!(scale.position(15.), 0.);
        let count = Scale::new([1., 4.], true);
        assert_eq!(count.ticks, vec![0., 1., 2., 3., 4.]);
        let zeros = Scale::new([0., 0.], true);
        assert_eq!(zeros.ticks, vec![0., 1.]);
        let fraction = Scale::new([-0.2, 0.7], false);
        assert!(fraction.minimum <= -0.2 && fraction.maximum >= 0.7);
        assert!(fraction.ticks.windows(2).all(|pair| pair[0] < pair[1]));
    }
    #[test]
    fn charts_pie_hit_uses_actual_sector_and_excludes_donut_hole() {
        let point = |key: &str, value: f64| {
            serde_json::from_value::<ChartPoint>(
                serde_json::json!({"key":key,"label":key,"value":value,"color":""}),
            )
            .unwrap()
        };
        let sectors = vec![
            (-std::f64::consts::FRAC_PI_2, 0., point("first", 1.)),
            (0., std::f64::consts::PI * 1.5, point("remaining", 3.)),
        ];
        assert_eq!(
            pie_hit(gpui_kit::point(px(170.), px(70.)), 120., 95., 52., &sectors)
                .unwrap()
                .key,
            "first"
        );
        assert_eq!(
            pie_hit(gpui_kit::point(px(70.), px(170.)), 120., 95., 52., &sectors)
                .unwrap()
                .key,
            "remaining"
        );
        assert!(
            pie_hit(
                gpui_kit::point(px(120.), px(120.)),
                120.,
                95.,
                52.,
                &sectors
            )
            .is_none()
        );
    }
}
