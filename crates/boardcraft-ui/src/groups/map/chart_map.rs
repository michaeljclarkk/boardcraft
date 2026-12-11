//! The existing Map viewport supplied by a Charts aggregate result.
use super::*;
use boardcraft_mobile_edit_client::{ChartReport, ChartWidgetKind, ChartWidgetResult};

impl ViewScreen {
    pub(super) fn new_chart_map(
        owner: WeakEntity<Table>,
        binding: session::Session,
        board: Uuid,
        view: SavedView,
        columns: Vec<BoardColumn>,
        presentation: UiPresentation,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut map = Self::new(owner, binding, board, view, columns, None, presentation, cx);
        map.embedded_map = true;
        map.draft_key = None;
        map.loading = false;
        map.retry_background(cx);
        map
    }

    pub(super) fn set_chart_map_report(
        &mut self,
        report: &ChartReport,
        widget: &ChartWidgetResult,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.embedded_map
            || report.board_id != self.board
            || report.view_id != self.view.id
            || widget.kind != ChartWidgetKind::Map
        {
            return;
        }
        let mapped = MapReport::from_chart(report, widget);
        if self.report.as_ref() == Some(&mapped) && self.view == report.saved_view {
            return;
        }
        self.view = report.saved_view.clone();
        self.accept_report(self.generation, Ok(mapped), w, cx);
    }

    pub(super) fn render_map_viewport(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let measured = cx.weak_entity();
        let embedded_normal = self.embedded_map && !self.expanded;
        let mut body = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .on_prepaint(move |bounds, _, cx| {
                if embedded_normal {
                    let _ = measured.update(cx, |map, _| {
                        if !map.expanded {
                            map.normal_height = bounds.size.height;
                        }
                    });
                }
            });
        if self.report.is_some() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        map_button("map-fit-all", "Fit all locations")
                            .disabled(self.points().is_empty())
                            .on_click(cx.listener(|map, _, w, cx| map.fit_all(w, cx))),
                    )
                    .when(self.report.is_some(), |row| {
                        row.child(
                            div()
                                .id("map-location-count")
                                .test_support()
                                .text_xs()
                                .child(format!(
                                    "{} locations · OpenStreetMap",
                                    self.points().len()
                                )),
                        )
                    }),
            );
        }
        if self.report.is_some() && self.background_error.is_some() {
            body=body.child(div().id("map-background-error").role(Role::Status).flex().flex_wrap().items_center().gap_2().text_xs().p(rems(0.375)).child("The street map background is unavailable. Locations and their details remain available.")
                .child(map_button("map-retry-background","Retry background").on_click(cx.listener(|map,_,_,cx|map.retry_background(cx)))));
        }
        body = body
            .when(self.report.is_some(), |body| body.child(self.canvas(w, cx)))
            .when(self.report.is_some() && self.camera.zoom > 6., |body| {
                body.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Offline map · zoom 0–6"),
                )
            });
        if self.points().iter().any(|point| {
            point
                .latitude
                .parse::<f64>()
                .is_ok_and(|latitude| latitude.abs() > MAX_LATITUDE)
        }) {
            body=body.child(div().text_xs().p(rems(0.375)).child("Polar locations appear at the map edge. Their exact stored coordinates are listed below."));
        }
        if self.report.is_some() && self.points().is_empty() {
            body = body.child(
                div()
                    .id("map-empty")
                    .test_support()
                    .role(Role::Status)
                    .text_xs()
                    .p(rems(0.375))
                    .child("No matching items have a stored location."),
            );
        }
        let selected = self.selected_points();
        if !selected.is_empty() {
            let label = if selected.len() == 1 {
                selected[0].name.clone()
            } else {
                format!("{} selected locations", selected.len())
            };
            body =
                body.child(
                    div()
                        .id("map-selection")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .text_size(rems(0.8125))
                        .child(label)
                        .child(map_button("map-show-all", "Show all locations").on_click(
                            cx.listener(|map, _, _, cx| {
                                map.selected.clear();
                                map.details_open = false;
                                map.page = 0;
                                cx.notify();
                            }),
                        )),
                );
        }
        if self.report.is_some() {
            body = body.child(self.details(w, cx));
        }
        body.into_any_element()
    }
}
