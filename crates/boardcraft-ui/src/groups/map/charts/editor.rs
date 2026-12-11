use super::*;
use gpui_kit::component::Icon;

fn map_location_choices(columns: &[BoardColumn]) -> Vec<Choice> {
    let mut choices = vec![Choice {
        id: String::new(),
        label: "Choose a Location column".into(),
    }];
    choices.extend(
        columns
            .iter()
            .filter(|column| column.kind == ColumnKind::Location)
            .map(|column| Choice {
                id: column.id.to_string(),
                label: column.title.clone().into(),
            }),
    );
    choices
}

pub(super) struct ChartDialog {
    owner: WeakEntity<ViewScreen>,
    editor: bool,
}
impl Render for ChartDialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner
            .update(cx, |screen, cx| {
                let content = if self.editor {
                    screen.render_chart_editor(w, cx)
                } else {
                    screen.render_chart_fullscreen(w, cx)
                };
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .min_h_0()
                    .child(screen.chart_dialog_header(w, cx))
                    .child(content)
                    .into_any_element()
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

impl ViewScreen {
    fn chart_dialog_title(&self) -> String {
        self.charts
            .editor
            .as_ref()
            .map(|e| e.draft.widget.name.clone())
            .or_else(|| {
                self.charts
                    .fullscreen
                    .as_ref()
                    .and_then(|id| {
                        self.effective_settings()
                            .chart_widgets
                            .iter()
                            .find(|v| &v.id == id)
                    })
                    .map(|v| v.name.clone())
            })
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Chart".into())
    }
    fn chart_dialog_header(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let title = self.chart_dialog_title();
        let touch = self.presentation.is_touch();
        div()
            .id("chart-dialog-header")
            .test_support()
            .flex()
            .items_center()
            .justify_between()
            .flex_none()
            .h(rems(4.0625))
            .px(rems(1.375))
            .py_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                gpui_kit::component::dialog::DialogTitle::new()
                    .text_size(rems(if w.viewport_size().width <= px(700.) {
                        1.125
                    } else {
                        1.3125
                    }))
                    .font_semibold()
                    .child(title.clone()),
            )
            .child(
                Button::new("chart-dialog-close")
                    .icon(IconName::Close)
                    .ghost()
                    .size(rems(2.))
                    .disabled(self.charts.saving)
                    .accessibility_label(format!("Close {title}"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.dismiss_charts_overlay(w, cx);
                        if !touch {
                            w.close_dialog(cx);
                        }
                    })),
            )
            .into_any_element()
    }
    pub(in crate::groups::map) fn has_chart_overlay(&self) -> bool {
        self.is_charts() && (self.charts.editor.is_some() || self.charts.fullscreen.is_some())
    }
    pub(in crate::groups::map) fn chart_editor_input_focused(&self, w: &Window, cx: &App) -> bool {
        !self.charts.saving
            && self.charts.editor.as_ref().is_some_and(|editor| {
                editor.title.read(cx).focus_handle(cx).is_focused(w)
                    || editor
                        .choices
                        .values()
                        .any(|choice| choice.read(cx).focus_handle(cx).contains_focused(w, cx))
            })
    }
    pub(in crate::groups::map) fn dismiss_charts_overlay(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(map) = self.active_chart_map(cx) {
            return map.update(cx, |map, cx| {
                map.dismiss_overlay(w, cx) || map.prepare_navigation_back(cx)
            });
        }
        if !self.has_chart_overlay() {
            return false;
        }
        if !self.charts.saving {
            self.retain_chart_draft(w, cx);
            self.charts.editor = None;
            self.charts.fullscreen = None;
            self.charts.dialog = None;
            cx.notify();
        }
        true
    }
    pub(in crate::groups::map) fn native_charts(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.has_chart_overlay() {
            return None;
        }
        let bounds = self.content_bounds?;
        let content = self.charts.dialog.clone()?;
        let busy = self.charts.saving;
        let title = self.chart_dialog_title();
        let cancelled = cx.weak_entity();
        let panel = div()
            .id("chart-native-dialog")
            .test_support()
            .absolute()
            .inset(px(8.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(rems(0.75))
            .bg(cx.theme().background)
            .shadow_lg()
            .child(content);
        Some(
            gpui_kit::base::Dialog::new(cx)
                .open(true)
                .layer(1, self.settings.is_none())
                .focus_handle(self.fullscreen_focus.clone())
                .accessibility_label(title)
                .close_on_escape(self.settings.is_none())
                .on_cancel(move |_, _, _| !busy)
                .close_on_backdrop_press(false)
                .on_ok(|_, _, _| false)
                .on_open_change(move |open, _, w, cx| {
                    if !open {
                        let _ = cancelled.update(cx, |s, cx| {
                            s.dismiss_charts_overlay(w, cx);
                        });
                    }
                })
                .top(bounds.top())
                .left(bounds.left())
                .w(bounds.size.width)
                .h(bounds.size.height)
                .backdrop(div().size_full().bg(cx.theme().overlay.alpha(0.6)))
                .popup(panel)
                .into_any_element(),
        )
    }
    pub(in crate::groups::map) fn chart_filter_snapshot(&self) -> ViewSettings {
        self.charts
            .editor
            .as_ref()
            .map_or_else(ViewSettings::default, |e| widget_settings(&e.draft.widget))
    }
    pub(in crate::groups::map) fn edit_chart_filters(
        &mut self,
        next: ViewSettings,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_chart(w, cx, move |widget| {
            widget.filters = next.filters;
            widget.filter_mode = next.filter_mode;
            widget.filter_group = next.filter_group;
            widget.group_ids = next.group_ids;
        });
    }
    pub(super) fn edit_chart(
        &mut self,
        widget: Definition,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.chart_writable(cx) || self.charts.saving || self.charts.journal_loading {
            return;
        }
        let draft = self
            .charts
            .journal
            .get(&widget.id)
            .cloned()
            .unwrap_or(WidgetDraft {
                widget,
                revision: self.view.revision,
            });
        let title = cx.new(|cx| InputState::new(w, cx).default_value(draft.widget.name.clone()));
        let events = cx.subscribe_in(&title, w, |screen, title, event, w, cx| {
            if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                cx.notify();
            }
            if matches!(event, InputEvent::Change) {
                let name = title.read(cx).value().to_string();
                screen.change_chart(w, cx, |widget| {
                    widget.name = name.chars().take(100).collect()
                });
            }
            if matches!(event, InputEvent::PressEnter { .. }) {
                screen.save_chart_editor(w, cx);
            }
        });
        let initial = MapDraft {
            revision: draft.revision,
            settings: widget_settings(&draft.widget),
        };
        let owner = cx.weak_entity();
        let filters = cx.new(|cx| {
            let mut filters = MapSettings::new(
                owner,
                self.view.clone(),
                initial,
                false,
                self.columns.clone(),
                true,
                Section::Filters,
                w,
                cx,
            );
            filters.widget_filter = true;
            filters.editors.advanced = true;
            filters
        });
        self.charts.editor = Some(Editor {
            draft,
            title,
            _title_events: events,
            filters: filters.clone(),
            filters_open: false,
            open_sections: HashSet::from(["Chart type".into(), "Locations".into()]),
            report: None,
            loading: true,
            error: None,
            preview_error: None,
            preview_scope: None,
            generation: 0,
            request: None,
            choices: BTreeMap::new(),
            _choice_events: Vec::new(),
        });
        self.charts.fullscreen = None;
        self.charts
            .maps
            .retain(|key, _| !key.starts_with("editor:"));
        self.charts
            .presentations
            .retain(|k, _| !k.starts_with("editor:"));
        self.sync_chart_choices(w, cx);
        self.retain_chart_draft(w, cx);
        self.preview_chart(w, cx);
        self.open_chart_dialog(true, w, cx);
        w.defer(cx, move |w, cx| {
            filters.update(cx, |filters, cx| {
                filters.sync_editors(w, cx);
                filters.refresh_facets(w, cx);
            })
        });
        cx.notify();
    }
    fn retain_chart_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.charts.editor {
            self.charts
                .journal
                .insert(editor.draft.widget.id.clone(), editor.draft.clone());
        }
        self.persist_chart_drafts(w, cx);
    }
    fn change_chart(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Definition),
    ) {
        if self.charts.saving {
            return;
        }
        let Some(editor) = &mut self.charts.editor else {
            return;
        };
        change(&mut editor.draft.widget);
        self.retain_chart_draft(w, cx);
        self.preview_chart(w, cx);
        cx.notify();
    }
    pub(super) fn preview_chart(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut settings = self.chart_report_settings();
        let Some(editor) = &mut self.charts.editor else {
            return;
        };
        settings.chart_widgets = vec![editor.draft.widget.clone()];
        if editor.preview_scope.as_ref() == Some(&settings) {
            return;
        }
        editor.preview_scope = Some(settings.clone());
        editor.generation = editor.generation.wrapping_add(1);
        let generation = editor.generation;
        let id = editor.draft.widget.id.clone();
        editor.request = None;
        let (binding, board, view) = (self.binding.clone(), self.board, self.view.id);
        editor.request = Some(cx.spawn_in(w, async move |screen, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = screen.update_in(cx, |s, _, cx| {
                if let Some(e) = &mut s.charts.editor {
                    if e.generation == generation {
                        e.loading = true;
                        e.preview_error = None;
                        cx.notify();
                    }
                }
            });
            let report = session::read_chart_report(
                &binding,
                board,
                view,
                &VisualQuery::preview(settings),
                cx.background_executor(),
            )
            .await;
            let _ = screen.update_in(cx, |s, w, cx| {
                if !s
                    .charts
                    .editor
                    .as_ref()
                    .is_some_and(|e| e.generation == generation && e.draft.widget.id == id)
                {
                    return;
                }
                match report {
                    Ok(report) => {
                        if !s.accept_saved_definition(
                            report.board_id,
                            report.view_id,
                            report.view_revision,
                            &report.saved_view,
                            0,
                            w,
                            cx,
                        ) {
                            let e = s.charts.editor.as_mut().unwrap();
                            e.loading = false;
                            e.request = None;
                            cx.notify();
                            return;
                        }
                        s.sync_chart_maps("editor", &report, w, cx);
                        let widget = report.widgets.first().filter(|v| v.id == id).cloned();
                        let e = s.charts.editor.as_mut().unwrap();
                        e.report = widget;
                        e.loading = false;
                        e.request = None;
                        if let Some(state) = s.charts.presentations.get_mut(&format!("editor:{id}"))
                        {
                            state.selection = None;
                        }
                    }
                    Err(error) => {
                        let e = s.charts.editor.as_mut().unwrap();
                        e.loading = false;
                        e.request = None;
                        e.preview_error = Some(match error {
                            EditError::ViewValidation(reason) => reason.message().into(),
                            _ => "Could not update the chart preview.".into(),
                        });
                    }
                }
                cx.notify();
            });
        }));
    }
    pub(super) fn open_chart_dialog(
        &mut self,
        editor: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.entity();
        let content = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            ChartDialog {
                owner: owner.downgrade(),
                editor,
            }
        });
        self.charts.dialog = Some(content.clone());
        if self.presentation.is_touch() {
            self.fullscreen_focus.focus(w, cx);
            if editor {
                if let Some(editor) = &self.charts.editor {
                    let title = editor.title.clone();
                    w.defer(cx, move |w, cx| {
                        title.update(cx, |input, cx| input.focus(w, cx))
                    });
                }
            }
            cx.notify();
            return;
        }
        let weak = owner.downgrade();
        w.open_dialog(cx, move |dialog, w, cx| {
            let Some(owner) = weak.upgrade() else {
                return dialog;
            };
            let screen = owner.read(cx);
            let busy = screen.charts.saving;
            let inset = if w.viewport_size().width <= px(700.) {
                8.
            } else {
                24.
            };
            let close = weak.clone();
            dialog
                .font_family(map_font(cx))
                .width((w.viewport_size().width - px(inset * 2.)).max(px(0.)))
                .h((w.viewport_size().height - px(inset * 2.)).max(px(0.)))
                .margin_top(px(inset))
                .p_0()
                .close_button(false)
                .keyboard(!busy)
                .overlay_closable(!busy)
                .child(content.clone())
                .on_close(move |_, w, cx| {
                    let _ = close.update(cx, |s, cx| {
                        s.retain_chart_draft(w, cx);
                        s.charts.editor = None;
                        s.charts.fullscreen = None;
                        cx.notify();
                    });
                })
        });
    }
    fn sync_chart_choices(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.charts.editor else {
            return;
        };
        let widget = editor.draft.widget.clone();
        let columns: Vec<_> = self
            .columns
            .iter()
            .filter(|c| {
                !matches!(
                    c.kind,
                    ColumnKind::Files | ColumnKind::Doc | ColumnKind::Formula
                )
            })
            .collect();
        let options = |columns: Vec<&BoardColumn>, empty: &str| {
            let mut choices = vec![Choice {
                id: String::new(),
                label: empty.to_owned().into(),
            }];
            choices.extend(columns.into_iter().map(|c| Choice {
                id: c.id.to_string(),
                label: c.title.clone().into(),
            }));
            choices
        };
        let mut axis = options(
            columns
                .iter()
                .copied()
                .filter(|c| {
                    widget.kind != Kind::StackedBar
                        || matches!(c.kind, ColumnKind::Date | ColumnKind::Timeline)
                })
                .collect(),
            "Choose a column",
        );
        if widget.kind != Kind::StackedBar {
            axis.push(Choice {
                id: "$group".into(),
                label: "Group".into(),
            });
        }
        let list = [
            (
                "axis",
                axis,
                widget
                    .date_column_id
                    .clone()
                    .or(widget.breakdown_column_id.clone())
                    .unwrap_or_default(),
            ),
            (
                "location",
                map_location_choices(&self.columns),
                widget.breakdown_column_id.clone().unwrap_or_default(),
            ),
            (
                "value",
                options(
                    self.columns
                        .iter()
                        .filter(|c| matches!(c.kind, ColumnKind::Number | ColumnKind::Formula))
                        .collect(),
                    "Choose a number or formula column",
                ),
                widget.value_column_id.clone().unwrap_or_default(),
            ),
            (
                "stack",
                options(
                    columns
                        .iter()
                        .copied()
                        .filter(|c| matches!(c.kind, ColumnKind::People | ColumnKind::Status))
                        .collect(),
                    "Choose a column",
                ),
                widget.stack_column_id.clone().unwrap_or_default(),
            ),
            (
                "bucket",
                [
                    Bucket::Day,
                    Bucket::Week,
                    Bucket::Month,
                    Bucket::Quarter,
                    Bucket::Year,
                ]
                .into_iter()
                .map(|b| Choice {
                    id: format!("{b:?}").to_lowercase(),
                    label: format!("{b:?}").to_lowercase().into(),
                })
                .collect(),
                format!("{:?}", widget.date_bucket).to_lowercase(),
            ),
        ];
        for (key, mut choices, selected) in list {
            if !choices.iter().any(|c| c.id == selected) {
                choices.push(Choice {
                    id: selected.clone(),
                    label: "Unavailable column".into(),
                });
            }
            let editor = self.charts.editor.as_mut().unwrap();
            if let Some(state) = editor.choices.get(key) {
                state.update(cx, |state, cx| {
                    state.set_items(choices, w, cx);
                    state.set_selected_value(&selected, w, cx);
                });
                continue;
            }
            let index = choices
                .iter()
                .position(|c| c.id == selected)
                .map(IndexPath::new);
            let state = cx.new(|cx| SelectState::new(choices, index, w, cx));
            let focus = state.read(cx).focus_handle(cx);
            let focus_in = cx.on_focus_in(&focus, w, |_, _, cx| cx.notify());
            let focus_out = cx.on_focus_out(&focus, w, |_, _, _, cx| cx.notify());
            let observed = cx.observe(&state, |_, _, cx| cx.notify());
            let event = cx.subscribe_in(&state, w, move |screen, _, event, w, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    let value = value.clone();
                    let date = screen.columns.iter().any(|c| {
                        c.id.to_string() == value
                            && matches!(c.kind, ColumnKind::Date | ColumnKind::Timeline)
                    });
                    screen.change_chart(w, cx, |widget| match key {
                        "axis" => {
                            if date {
                                widget.date_column_id = Some(value);
                                widget.breakdown_column_id = None;
                            } else {
                                widget.breakdown_column_id = (!value.is_empty()).then_some(value);
                                widget.date_column_id = None;
                            }
                        }
                        "location" => {
                            widget.breakdown_column_id = (!value.is_empty()).then_some(value)
                        }
                        "value" => widget.value_column_id = (!value.is_empty()).then_some(value),
                        "stack" => widget.stack_column_id = (!value.is_empty()).then_some(value),
                        "bucket" => {
                            widget.date_bucket = match value.as_str() {
                                "day" => Bucket::Day,
                                "month" => Bucket::Month,
                                "quarter" => Bucket::Quarter,
                                "year" => Bucket::Year,
                                _ => Bucket::Week,
                            }
                        }
                        _ => {}
                    });
                }
            });
            let editor = self.charts.editor.as_mut().unwrap();
            editor.choices.insert(key.into(), state);
            editor
                ._choice_events
                .extend([event, focus_in, focus_out, observed]);
        }
    }
    fn save_chart_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.charts.editor else {
            return;
        };
        if editor.draft.widget.name.trim().is_empty() {
            return;
        }
        let widget = editor.draft.widget.clone();
        let mut widgets = self.settings_snapshot().chart_widgets;
        if let Some(existing) = widgets.iter_mut().find(|entry| entry.id == widget.id) {
            *existing = widget;
        } else {
            widgets.push(widget);
        }
        self.save_chart_widgets(widgets, false, w, cx);
    }
    fn chart_section(
        &self,
        name: &'static str,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self
            .charts
            .editor
            .as_ref()
            .is_some_and(|e| e.open_sections.contains(name));
        div()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(rems(0.375))
            .mb_3()
            .child(
                Button::new(key(format!("chart-section-{name}")))
                    .ghost()
                    .w_full()
                    .justify_start()
                    .px(rems(0.875))
                    .py(rems(0.8125))
                    .h_auto()
                    .child(div().flex_1().text_size(rems(0.8125)).child(name))
                    .icon(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.fullscreen_focus.focus(w, cx);
                        if let Some(e) = &mut s.charts.editor {
                            if !e.open_sections.remove(name) {
                                e.open_sections.insert(name.into());
                            }
                        }
                        cx.notify();
                    })),
            )
            .when(open, |row| row.child(content))
            .into_any_element()
    }
    fn chart_select(&self, key: &str, title: &str, aria: &str, w: &Window) -> AnyElement {
        let editor = self.charts.editor.as_ref().unwrap();
        let select = Select::new(editor.choices.get(key).unwrap())
            .id(key_id(key))
            .accessibility_label(aria.to_owned())
            .w_full()
            .disabled(self.charts.saving);
        if key == "location" {
            let style = w.text_style();
            let width = map_location_choices(&self.columns)
                .iter()
                .map(|choice| {
                    w.text_system()
                        .shape_line(
                            choice.label.clone(),
                            px(14.),
                            &[style.to_run(choice.label.len())],
                            None,
                        )
                        .width
                })
                .fold(px(0.), |width, option| width.max(option))
                + px(24.);
            return div()
                .id("chart-location-field")
                .test_support()
                .flex()
                .flex_wrap()
                .items_center()
                .text_size(px(14.))
                .line_height(gpui_kit::relative(1.2))
                .child(
                    div()
                        .id("chart-location-label")
                        .test_support()
                        .flex_none()
                        .child(title.to_owned()),
                )
                .child(
                    div().flex_none().w(width).h(px(20.)).child(
                        select
                            .xsmall()
                            .h(px(20.))
                            .text_size(px(14.))
                            .line_height(gpui_kit::relative(1.2))
                            .px(px(2.))
                            .py_0()
                            .rounded(px(4.)),
                    ),
                )
                .into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(rems(0.8125))
            .child(title.to_owned())
            .child(select)
            .into_any_element()
    }
    fn chart_checkbox(
        &self,
        id: &'static str,
        title: &'static str,
        value: bool,
        change: fn(&mut Definition, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Checkbox::new(id)
            .label(title)
            .checked(value)
            .disabled(self.charts.saving)
            .on_click(cx.listener(move |s, value, w, cx| {
                s.change_chart(w, cx, |widget| change(widget, *value))
            }))
            .into_any_element()
    }
    fn render_chart_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let compact = w.viewport_size().width <= px(700.);
        let Some(editor) = &self.charts.editor else {
            return div().into_any_element();
        };
        let widget = editor.draft.widget.clone();
        let stale = editor.draft.revision != self.view.revision;
        let busy = self.charts.saving;
        let filter_open = editor.filters_open;
        let title = editor.title.clone();
        let filters = editor.filters.clone();
        let result = editor.report.clone();
        let preview_error = editor.preview_error.clone();
        let error = editor.error.clone().or(self.charts.journal_error.clone());
        let loading = editor.loading;
        let filter_count = settings::filter_count(&widget_settings(&widget));
        let toolbar = div()
            .id("chart-editor-toolbar")
            .test_support()
            .min_h(rems(3.25))
            .flex()
            .items_center()
            .gap(rems(if compact { 0.375 } else { 0.875 }))
            .flex_wrap()
            .px(rems(0.875))
            .py_2()
            .border_y_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .when(compact, |v| v.w_full())
                    .child("Title")
                    .child(
                        Input::new(&title)
                            .id("chart-widget-title")
                            .aria_label("Widget title")
                            .disabled(busy)
                            .w(rems(12.5))
                            .when(compact, |v| v.flex_1().min_w_0()),
                    ),
            )
            .child(
                Button::new("chart-widget-filters")
                    .accessibility_label("Filter")
                    .ghost()
                    .h_auto()
                    .border_0()
                    .px(rems(0.75))
                    .py(rems(0.5))
                    .line_height(gpui_kit::relative(1.2))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(rems(0.875))
                            .child(Icon::new(IconName::ListFilter).size(rems(1.125)))
                            .child(if filter_count > 0 {
                                format!("Filter / {filter_count}")
                            } else {
                                "Filter".into()
                            }),
                    )
                    .selected(filter_open)
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(e) = &mut s.charts.editor {
                            e.filters_open = !e.filters_open;
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if loading { "Updating chart…" } else { "" }),
            )
            .child(
                Button::new("chart-widget-save")
                    .accessibility_label(if busy { "Saving…" } else { "Save widget" })
                    .ghost()
                    .h_auto()
                    .border_0()
                    .px(rems(0.75))
                    .py(rems(0.5))
                    .line_height(gpui_kit::relative(1.2))
                    .child(div().text_size(rems(0.875)).child(if busy {
                        "Saving…"
                    } else {
                        "Save widget"
                    }))
                    .disabled(busy || stale || widget.name.trim().is_empty())
                    .on_click(cx.listener(|s, _, w, cx| s.save_chart_editor(w, cx))),
            );
        let mut preview = div()
            .id("chart-editor-preview")
            .test_support()
            .min_w_0()
            .flex_1()
            .px(rems(if compact { 0.75 } else { 1.5 }))
            .py(rems(if compact { 1.125 } else { 1.75 }));
        if filter_open {
            preview = preview.child(
                div()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(rems(0.375))
                    .p_3()
                    .mb_5()
                    .child(filters)
                    .child(
                        map_button("chart-close-filters", "Close filters")
                            .ghost()
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(e) = &mut s.charts.editor {
                                    e.filters_open = false;
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(error) = preview_error {
            preview = preview.child(
                div()
                    .id("chart-preview-error")
                    .role(Role::Alert)
                    .text_color(cx.theme().danger)
                    .child(error)
                    .child("Choose valid columns and filters to refresh the preview."),
            );
        }
        if let Some(result) = result {
            preview =
                preview.child(self.render_chart_widget(&result, &widget, "editor", false, w, cx));
        } else {
            preview = preview.child(div().p_6().child(if loading {
                "Loading chart…"
            } else {
                "Choose chart settings"
            }));
        }
        let mut types = div().grid().grid_cols(2).p_3().gap_2();
        for kind in [
            Kind::Bar,
            Kind::Pie,
            Kind::Donut,
            Kind::Line,
            Kind::Area,
            Kind::Map,
            Kind::StackedBar,
            Kind::Number,
        ] {
            types = types.child(
                Button::new(key(format!("chart-type-{kind:?}")))
                    .outline()
                    .selected(widget.kind == kind)
                    .disabled(busy)
                    .h_auto()
                    .p(rems(0.625))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(rems(0.3125))
                            .child(Icon::new(if kind == Kind::Number {
                                IconName::ListOrdered
                            } else {
                                IconName::ChartPie
                            }))
                            .child(label(kind)),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.change_chart(w, cx, |widget| {
                            let previous = widget.kind;
                            widget.kind = kind;
                            if kind == Kind::Map {
                                widget.breakdown_column_id = None;
                                widget.date_column_id = None;
                                widget.stack_column_id = None;
                                widget.value_column_id = None;
                                widget.aggregation = Calculation::Count;
                                widget.include_empty = false;
                            } else if previous == Kind::Map {
                                widget.breakdown_column_id = None;
                            }
                            if matches!(kind, Kind::Map | Kind::Number) {
                                widget.date_column_id = None;
                            }
                            if kind != Kind::StackedBar {
                                widget.stack_column_id = None;
                            }
                        });
                        s.sync_chart_choices(w, cx);
                    })),
            );
        }
        let mut settings = div()
            .id("chart-editor-settings")
            .test_support()
            .w(rems(21.875))
            .flex_shrink_0()
            .p(rems(1.125))
            .border_l_1()
            .border_color(cx.theme().border)
            .when(compact, |v| v.w_full().border_l_0().border_b_1())
            .child(
                div()
                    .text_size(rems(1.0625))
                    .font_medium()
                    .mb_4()
                    .child("Widget settings"),
            )
            .child(self.chart_section("Chart type", types.into_any_element(), cx));
        if widget.kind == Kind::Map {
            let location = div()
                .child(self.chart_select("location", "Location column", "Map widget location column", w))
                .child(div().id("chart-location-description").test_support().text_size(px(14.)).line_height(gpui_kit::relative(1.2)).my(px(14.)).child("Uses stored coordinates and OpenStreetMap. Items without locations are not plotted."))
                .child(self.chart_checkbox("chart-include-subitems", "Include subitems", widget.include_subitems, |v, x| v.include_subitems = x, cx));
            settings =
                settings.child(self.chart_section("Locations", location.into_any_element(), cx));
        } else {
            if widget.kind != Kind::Number {
                let mut axis = div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap(rems(0.875))
                    .child(self.chart_select("axis", "Column", "X axis column", w));
                if widget.date_column_id.is_some() {
                    axis = axis.child(self.chart_select(
                        "bucket",
                        "Group by",
                        "Chart date grouping",
                        w,
                    ));
                }
                axis = axis.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(if widget.include_subitems {
                            "Parent items and subitems"
                        } else {
                            "Parent items"
                        }),
                );
                settings =
                    settings.child(self.chart_section("X-axis", axis.into_any_element(), cx));
            }
            let mut y = div().p_4().flex().flex_col().gap(rems(0.875));
            let mut buttons = div().flex().flex_wrap().gap_1();
            for (value, name) in [
                (Calculation::Count, "Count items"),
                (Calculation::Sum, "Sum"),
                (Calculation::Average, "Average"),
                (Calculation::Median, "Median"),
                (Calculation::Min, "Min"),
                (Calculation::Max, "Max"),
            ] {
                buttons = buttons.child(
                    map_button(key(format!("chart-calculate-{value:?}")), name)
                        .outline()
                        .selected(widget.aggregation == value)
                        .disabled(busy)
                        .when(value == Calculation::Count, |v| v.w_full())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.change_chart(w, cx, |widget| {
                                widget.aggregation = value;
                                if value == Calculation::Count {
                                    widget.value_column_id = None;
                                }
                            });
                            s.sync_chart_choices(w, cx);
                        })),
                );
            }
            y = y.child(buttons);
            if widget.aggregation != Calculation::Count {
                y = y.child(self.chart_select(
                    "value",
                    "Number or formula column",
                    "Chart number column",
                    w,
                ));
            }
            y = y.child(self.chart_checkbox(
                "chart-include-subitems",
                "Include subitems",
                widget.include_subitems,
                |v, x| v.include_subitems = x,
                cx,
            ));
            if widget.kind == Kind::StackedBar {
                y = y.child(self.chart_select("stack", "Stack by", "Stack by column", w));
            }
            settings = settings.child(self.chart_section("Y-axis", y.into_any_element(), cx));
            if widget.kind != Kind::Number {
                let customize = div().p_4().child(self.chart_checkbox(
                    "chart-include-empty",
                    "Show empty values",
                    widget.include_empty,
                    |v, x| v.include_empty = x,
                    cx,
                ));
                settings = settings.child(self.chart_section(
                    "Customize",
                    customize.into_any_element(),
                    cx,
                ));
            }
        }
        let mut groups = div().p_4().flex().flex_col().gap_2();
        if let Some(owner) = self.owner.upgrade() {
            for group in owner.read(cx).read.groups() {
                let id = group.id().to_owned();
                groups = groups.child(
                    Checkbox::new(key(format!("chart-group-{id}")))
                        .label(group.name().to_owned())
                        .checked(widget.group_ids.is_empty() || widget.group_ids.contains(&id))
                        .disabled(busy)
                        .on_click(cx.listener(move |s, value, w, cx| {
                            let all = s.owner.upgrade().map_or_else(Vec::new, |t| {
                                t.read(cx)
                                    .read
                                    .groups()
                                    .iter()
                                    .map(|g| g.id().to_owned())
                                    .collect()
                            });
                            s.change_chart(w, cx, |widget| {
                                if widget.group_ids.is_empty() {
                                    widget.group_ids = all;
                                }
                                if *value {
                                    if !widget.group_ids.contains(&id) {
                                        widget.group_ids.push(id.clone());
                                    }
                                } else {
                                    widget.group_ids.retain(|g| g != &id);
                                }
                            });
                        })),
                );
            }
        }
        settings = settings.child(self.chart_section("Groups", groups.into_any_element(), cx));
        if let Some(note) = widget.configuration_note.clone() {
            settings = settings.child(
                div()
                    .p_3()
                    .bg(cx.theme().muted)
                    .text_xs()
                    .child(note)
                    .child(
                        map_button("chart-review-people", "Review people filters")
                            .ghost()
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(e) = &mut s.charts.editor {
                                    e.filters_open = true;
                                }
                                cx.notify();
                            })),
                    )
                    .child(self.chart_checkbox(
                        "chart-map-people",
                        "I have mapped the local people",
                        false,
                        |widget, _| widget.configuration_note = None,
                        cx,
                    )),
            );
        }
        settings = settings.child(
            map_button("chart-discard-draft", "Discard widget draft")
                .ghost()
                .mt(rems(1.125))
                .disabled(busy)
                .on_click(cx.listener(|s, _, w, cx| {
                    if let Some(editor) = s.charts.editor.take() {
                        s.charts.journal.remove(&editor.draft.widget.id);
                    }
                    s.persist_chart_drafts(w, cx);
                    w.close_dialog(cx);
                    cx.notify();
                })),
        );
        let mut root = div()
            .id("chart-widget-editor")
            .test_support()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(toolbar);
        if let Some(error) = error {
            root = root.child(
                div()
                    .id("chart-editor-error")
                    .role(Role::Alert)
                    .text_color(cx.theme().danger)
                    .p_3()
                    .child(error),
            );
        }
        if stale {
            let latest = self
                .view
                .settings
                .as_ref()
                .expect("Charts settings initialized")
                .chart_widgets
                .iter()
                .find(|v| v.id == widget.id)
                .map_or(
                    "This widget is not in the latest saved dashboard.".into(),
                    |v| {
                        format!(
                            "{} · {} · {}",
                            v.name,
                            label(v.kind),
                            calculation(v.aggregation)
                        )
                    },
                );
            root=root.child(div().id("chart-widget-conflict").test_support().p_3().bg(cx.theme().muted).child("This dashboard changed after your draft started. Your widget draft is retained.").child(div().flex().gap_4().child(div().flex_1().child("Latest saved widget").child(latest)).child(div().flex_1().child("Your retained widget draft").child(format!("{} · {} · {}",widget.name,label(widget.kind),calculation(widget.aggregation))))).child(map_button("chart-adopt-revision","Use latest dashboard revision and keep this widget draft").on_click(cx.listener(|s,_,w,cx|{if let Some(e)=&mut s.charts.editor{e.draft.revision=s.view.revision;}s.retain_chart_draft(w,cx);cx.notify();}))).child("Saving replaces this widget's settings in the latest dashboard."));
        }
        let layout = if compact {
            div()
                .id("chart-editor-scroll")
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .child(settings)
                .child(preview)
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(preview.overflow_y_scroll())
                .child(settings.overflow_y_scroll())
                .into_any_element()
        };
        root.child(layout).into_any_element()
    }
    fn render_chart_fullscreen(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(id) = self.charts.fullscreen.clone() else {
            return div().into_any_element();
        };
        let settings = self.settings_snapshot();
        let Some(definition) = settings.chart_widgets.iter().find(|v| v.id == id) else {
            return div().into_any_element();
        };
        let result = self
            .charts
            .report
            .as_ref()
            .and_then(|r| r.widgets.iter().find(|v| v.id == id))
            .cloned();
        let writable = self.chart_writable(cx);
        let mut root = div().flex().flex_col().min_h_0().size_full();
        if writable {
            let definition = definition.clone();
            root = root.child(
                map_button("chart-fullscreen-settings", "Widget settings")
                    .ghost()
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.close_dialog(cx);
                        s.edit_chart(definition.clone(), w, cx);
                    })),
            );
        }
        let content = if let Some(result) = result {
            self.render_chart_widget(&result, definition, "fullscreen", false, w, cx)
        } else {
            div()
                .child(if self.loading {
                    "Loading chart…"
                } else {
                    "Chart data is unavailable."
                })
                .into_any_element()
        };
        root.child(
            div()
                .id("chart-fullscreen-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_6()
                .child(content),
        )
        .into_any_element()
    }
}
