//! Retained dashboard, widget drafts, and report-driven chart presentations.
use super::calendar::grouped_number;
use super::*;
use boardcraft_client::{
    ChartAggregationKind as Calculation, ChartDateBucket as Bucket, ChartPoint, ChartReport,
    ChartWidgetDefinition as Definition, ChartWidgetKind as Kind, ChartWidgetResult as Widget,
    SaveVisualView, VisualQuery,
};
use serde::{Deserialize, Serialize};

mod editor;
mod plot;
#[cfg(all(test, not(target_family = "wasm")))]
mod tests;
fn key_id(name: &str) -> gpui_kit::ElementId {
    key(format!("chart-widget-{name}")).into()
}

#[derive(Clone, Serialize, Deserialize)]
struct WidgetDraft {
    widget: Definition,
    revision: i64,
}
#[derive(Default)]
struct Presentation {
    card_focus: Option<FocusHandle>,
    _card_focus_events: Vec<Subscription>,
    width: f32,
    selection: Option<(String, f64, Option<String>)>,
    page: usize,
    series_page: usize,
    data_page: usize,
    data_open: bool,
    signature: String,
    plot_scroll: gpui_kit::ScrollHandle,
    data_scroll: gpui_kit::ScrollHandle,
}
struct Editor {
    draft: WidgetDraft,
    title: Entity<InputState>,
    _title_events: Subscription,
    filters: Entity<MapSettings>,
    filters_open: bool,
    open_sections: HashSet<String>,
    report: Option<Widget>,
    loading: bool,
    error: Option<String>,
    preview_error: Option<String>,
    preview_scope: Option<ViewSettings>,
    generation: u64,
    request: Option<Task<()>>,
    choices: BTreeMap<String, Entity<SelectState<Vec<Choice>>>>,
    _choice_events: Vec<Subscription>,
}
#[derive(Clone)]
struct Choice {
    id: String,
    label: SharedString,
}
impl SelectItem for Choice {
    type Value = String;
    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &String {
        &self.id
    }
}
pub(super) struct ChartsState {
    pub(super) query_search: Option<String>,
    pub(super) preview_suspended: bool,
    dialog: Option<Entity<editor::ChartDialog>>,
    pub(super) maps: BTreeMap<String, Entity<ViewScreen>>,
    report: Option<ChartReport>,
    presentations: BTreeMap<String, Presentation>,
    editor: Option<Editor>,
    fullscreen: Option<String>,
    removing: Option<String>,
    saving: bool,
    save_error: Option<String>,
    save_request: Option<Task<()>>,
    policy_open: bool,
    menu_open: Option<String>,
    scroll: gpui_kit::ScrollHandle,
    viewport_width: Option<Pixels>,
    journal_key: Option<String>,
    journal: BTreeMap<String, WidgetDraft>,
    stored: Option<String>,
    journal_loading: bool,
    journal_writing: bool,
    journal_error: Option<String>,
    journal_request: Option<Task<()>>,
}
impl ChartsState {
    pub(super) fn new(actor: Option<Uuid>, board: Uuid, view: Uuid) -> Self {
        Self {
            query_search: None,
            preview_suspended: false,
            dialog: None,
            maps: BTreeMap::new(),
            report: None,
            presentations: BTreeMap::new(),
            editor: None,
            fullscreen: None,
            removing: None,
            saving: false,
            save_error: None,
            save_request: None,
            policy_open: false,
            menu_open: None,
            scroll: Default::default(),
            viewport_width: None,
            journal_key: actor.map(|a| format!("chart-widgets:{a}:{board}:{view}")),
            journal: BTreeMap::new(),
            stored: None,
            journal_loading: false,
            journal_writing: false,
            journal_error: None,
            journal_request: None,
        }
    }
}
fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Bar => "Bar",
        Kind::Pie => "Pie",
        Kind::Donut => "Donut",
        Kind::Line => "Line",
        Kind::Area => "Area",
        Kind::Map => "Map",
        Kind::StackedBar => "Stacked bar",
        Kind::Number => "Numbers",
    }
}
fn calculation(value: Calculation) -> &'static str {
    match value {
        Calculation::Count => "Count",
        Calculation::Sum => "sum",
        Calculation::Average => "average",
        Calculation::Median => "median",
        Calculation::Min => "min",
        Calculation::Max => "max",
    }
}
fn number(value: f64) -> String {
    if value.fract() == 0. && value.abs() <= i64::MAX as f64 {
        let s = grouped_number(value.abs() as usize);
        return if value < 0. { format!("-{s}") } else { s };
    }
    let value = format!("{value:.4}");
    value.trim_end_matches('0').trim_end_matches('.').into()
}
fn evaluated_clock(value: &str) -> &str {
    value
        .split_once('T')
        .and_then(|(_, clock)| clock.get(..5))
        .unwrap_or(value)
}
fn widget_settings(widget: &Definition) -> ViewSettings {
    let mut settings = ViewSettings::default();
    settings.filters = widget.filters.clone();
    settings.filter_mode = widget.filter_mode;
    settings.filter_group = widget.filter_group.clone();
    settings.group_ids = widget.group_ids.clone();
    settings
}

impl ViewScreen {
    pub(super) fn set_chart_query(
        &mut self,
        query: String,
        delay: Duration,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.charts.query_search = Some(query);
        self.read_charts(delay, w, cx);
    }
    fn chart_report_settings(&self) -> ViewSettings {
        let mut settings = self.settings_snapshot();
        if let Some(search) = &self.charts.query_search {
            settings.search = search.clone();
        }
        settings
    }
    fn accept_chart_saved(&mut self, saved: SavedView, w: &mut Window, cx: &mut Context<Self>) {
        self.charts.preview_suspended = true;
        if self.accept_saved_definition(self.board, self.view.id, saved.revision, &saved, 0, w, cx)
        {
            self.publish_query(w, cx);
            self.reload(w, cx);
        }
    }
    pub(super) fn chart_active_context(&self) -> &'static str {
        if self.charts.editor.is_some() {
            "editor:"
        } else if self.charts.fullscreen.is_some() {
            "fullscreen:"
        } else {
            "dashboard:"
        }
    }
    pub(super) fn active_chart_map(&self, cx: &App) -> Option<Entity<ViewScreen>> {
        self.charts
            .maps
            .values()
            .find(|map| map.read(cx).expanded)
            .cloned()
    }
    fn sync_chart_maps(
        &mut self,
        context: &str,
        report: &ChartReport,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefix = format!("{context}:");
        self.charts.maps.retain(|key, _| {
            !key.starts_with(&prefix)
                || report.widgets.iter().any(|widget| {
                    widget.kind == Kind::Map && key == &format!("{context}:{}", widget.id)
                })
        });
        for widget in report.widgets.iter().filter(|v| v.kind == Kind::Map) {
            let key = format!("{context}:{}", widget.id);
            if !self.charts.maps.contains_key(&key) {
                let map = cx.new(|cx| {
                    Self::new_chart_map(
                        self.owner.clone(),
                        self.binding.clone(),
                        self.board,
                        self.view.clone(),
                        self.columns.clone(),
                        self.presentation,
                        cx,
                    )
                });
                self.charts.maps.insert(key.clone(), map);
            }
            let map = self.charts.maps.get(&key).unwrap();
            map.update(cx, |map, cx| {
                map.chart_map_fullscreen = context == "fullscreen";
                map.available_height = self.available_height;
                map.content_bounds = self.content_bounds;
                map.set_chart_map_report(report, widget, w, cx);
            });
        }
    }
    fn chart_writable(&self, cx: &App) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).read.is_editable())
    }
    pub(super) fn read_charts(&mut self, delay: Duration, w: &mut Window, cx: &mut Context<Self>) {
        self.preview_chart(w, cx);
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.loading = self.charts.report.is_none();
        self.error = None;
        self.request = None;
        let (binding, board, view) = (self.binding.clone(), self.board, self.view.id);
        let query = if (self.draft.is_some() && !self.charts.preview_suspended)
            || self.charts.query_search.is_some()
        {
            VisualQuery::preview(self.chart_report_settings())
        } else {
            VisualQuery::saved()
        };
        self.request = Some(cx.spawn_in(w, async move |screen, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let report =
                session::read_chart_report(&binding, board, view, &query, cx.background_executor())
                    .await;
            let _ = screen.update_in(cx, |screen, w, cx| {
                screen.accept_charts(generation, report, w, cx);
                screen.catch_up_items(generation, w, cx);
            });
        }));
        cx.notify();
    }
    fn accept_charts(
        &mut self,
        generation: u64,
        report: Result<ChartReport, EditError>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation {
            return;
        }
        self.request = None;
        self.loading = false;
        match report {
            Ok(report) => {
                if self.accept_saved_definition(
                    report.board_id,
                    report.view_id,
                    report.view_revision,
                    &report.saved_view,
                    0,
                    w,
                    cx,
                ) {
                    self.sync_chart_maps("dashboard", &report, w, cx);
                    for (key, state) in &mut self.charts.presentations {
                        if !key.starts_with("editor:") {
                            state.selection = None;
                        }
                    }
                    self.charts.report = Some(report);
                    self.preview_chart(w, cx);
                }
            }
            Err(error) => {
                self.error = Some(match &error {
                    EditError::ViewValidation(reason) => reason.message().into(),
                    _ => {
                        "Could not load charts. Your settings and previous results are kept.".into()
                    }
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
    pub(super) fn load_chart_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.charts.journal_key.clone() else {
            return;
        };
        if self.charts.journal_loading {
            return;
        }
        self.charts.journal_loading = true;
        let binding = self.binding.clone();
        self.charts.journal_request=Some(cx.spawn_in(w,async move |screen,cx|{
            let stored=binding.read_label_draft(key).await;
            let _=screen.update_in(cx,|screen,_,cx|{
                screen.charts.journal_loading=false;screen.charts.journal_request=None;
                match stored {Ok(stored)=>{screen.charts.journal=stored.as_ref().and_then(|s|serde_json::from_str(s).ok()).unwrap_or_default();screen.charts.stored=stored;},Err(_)=>screen.charts.journal_error=Some("Device storage is unavailable. Keep these widget settings open until saved.".into())}cx.notify();
            });
        }));
    }
    fn persist_chart_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.charts.journal_loading || self.charts.journal_writing {
            return;
        }
        let Some(key) = self.charts.journal_key.clone() else {
            return;
        };
        let wanted = if self.charts.journal.is_empty() {
            None
        } else {
            serde_json::to_string(&self.charts.journal).ok()
        };
        if wanted == self.charts.stored {
            return;
        }
        let expected = self.charts.stored.clone();
        let binding = self.binding.clone();
        self.charts.journal_writing = true;
        let retained = cx.entity();
        cx.spawn_in(w,async move |_,cx|{
            let saved=binding.update_label_draft(key.clone(),expected.clone(),wanted.clone()).await;
            let latest=if matches!(saved,Ok(false)){binding.read_label_draft(key).await}else{Ok(None)};
            let _=retained.update_in(cx,|screen,w,cx|{
                screen.charts.journal_writing=false;screen.charts.journal_request=None;
                match saved {
                    Ok(true)=>{screen.charts.stored=wanted;screen.charts.journal_error=None;screen.persist_chart_drafts(w,cx);}
                    Ok(false)=>{
                        let Ok(latest)=latest else{screen.charts.journal_error=Some("Device storage is unavailable. Keep these widget settings open until saved.".into());cx.notify();return;};
                        let old:BTreeMap<String,WidgetDraft>=expected.as_ref().and_then(|s|serde_json::from_str(s).ok()).unwrap_or_default();
                        let mut merged:BTreeMap<String,WidgetDraft>=latest.as_ref().and_then(|s|serde_json::from_str(s).ok()).unwrap_or_default();
                        for (id,draft) in &screen.charts.journal {if old.get(id).and_then(|v|serde_json::to_string(v).ok())!=serde_json::to_string(draft).ok(){merged.insert(id.clone(),draft.clone());}}
                        for id in old.keys(){if !screen.charts.journal.contains_key(id){merged.remove(id);}}
                        screen.charts.journal=merged;screen.charts.stored=latest;screen.persist_chart_drafts(w,cx);
                    }
                    Err(_)=>screen.charts.journal_error=Some("Device storage is unavailable. Keep these widget settings open until saved.".into())
                }cx.notify();
            });
        }).detach();
    }
    fn new_chart(&mut self, kind: Kind, w: &mut Window, cx: &mut Context<Self>) {
        if !self.chart_writable(cx) || self.charts.saving || self.charts.journal_loading {
            return;
        }
        let mut widget = Definition::default();
        widget.id = Uuid::new_v4().to_string();
        widget.kind = kind;
        widget.name = match kind {
            Kind::Map => "Map",
            Kind::Number => "Numbers",
            _ => "Chart",
        }
        .into();
        if kind == Kind::Bar {
            widget.breakdown_column_id = self
                .columns
                .iter()
                .filter(|c| c.kind == ColumnKind::Status)
                .min_by_key(|c| c.position)
                .map(|c| c.id.to_string());
        }
        self.edit_chart(widget, w, cx);
    }
    fn chart_command(&mut self, id: &str, command: &str, w: &mut Window, cx: &mut Context<Self>) {
        let widgets = self.settings_snapshot().chart_widgets;
        let Some(index) = widgets.iter().position(|widget| widget.id == id) else {
            return;
        };
        match command {
            "fullscreen" => {
                self.charts.fullscreen = Some(id.into());
                self.charts.maps.remove(&format!("fullscreen:{id}"));
                self.charts
                    .presentations
                    .remove(&format!("fullscreen:{id}"));
                if let Some(report) = self.charts.report.clone() {
                    self.sync_chart_maps("fullscreen", &report, w, cx);
                }
                self.open_chart_dialog(false, w, cx);
            }
            "settings" => self.edit_chart(widgets[index].clone(), w, cx),
            "delete" => {
                self.charts.removing = Some(id.into());
                self.open_chart_delete(w, cx);
            }
            _ => {
                if !self.chart_writable(cx) || self.charts.saving {
                    return;
                }
                let mut next = widgets;
                match command {
                    "duplicate" => {
                        let mut widget = next[index].clone();
                        widget.id = Uuid::new_v4().to_string();
                        widget.name = format!("Duplicate of {}", widget.name);
                        next.insert(index + 1, widget);
                    }
                    "back" if index > 0 => next.swap(index, index - 1),
                    "ahead" if index + 1 < next.len() => next.swap(index, index + 1),
                    _ => return,
                }
                self.save_chart_widgets(next, false, w, cx);
            }
        }
        cx.notify();
    }
    fn save_chart_widgets(
        &mut self,
        widgets: Vec<Definition>,
        reviewed: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.charts.saving || !self.chart_writable(cx) {
            return;
        }
        let mut settings = self.settings_snapshot();
        settings.chart_widgets = widgets;
        if reviewed {
            settings.configuration_note = None;
        }
        let revision = self
            .charts
            .editor
            .as_ref()
            .map_or(self.view.revision, |editor| editor.draft.revision);
        if revision != self.view.revision {
            if let Some(editor) = &mut self.charts.editor {
                editor.error=Some("This dashboard changed while settings were open. Close settings, review the latest dashboard, then edit this widget again. Your draft stays open.".into());
            }
            cx.notify();
            return;
        }
        let input = SaveVisualView::new(
            self.view.id,
            self.view.name.clone(),
            revision,
            ViewKind::Charts,
            settings,
        );
        let (binding, board) = (self.binding.clone(), self.board);
        self.charts.saving = true;
        self.charts.save_error = None;
        self.charts.save_request=Some(cx.spawn_in(w,async move |screen,cx|{
            let saved=session::save_visual_view(&binding,board,&input,cx.background_executor()).await;
            let _=screen.update_in(cx,|screen,w,cx|{
                screen.charts.saving=false;screen.charts.save_request=None;
                match saved {
                    Ok(saved)=>{
                        if let Some(editor)=screen.charts.editor.take(){screen.charts.journal.remove(&editor.draft.widget.id);screen.persist_chart_drafts(w,cx);w.close_dialog(cx);}
                        if screen.charts.removing.take().is_some(){w.close_dialog(cx);}
                        screen.accept_chart_saved(saved,w,cx);
                    }
                    Err(error)=>{let text=match error{EditError::ViewValidation(reason)=>reason.message(),EditError::Conflict=>"This dashboard changed. Your widget draft is retained. Review the latest dashboard before retrying.",_=>"Widget settings were not saved. Your draft is retained. Review the latest dashboard before retrying."}.to_owned();screen.charts.save_error=Some(text.clone());if let Some(editor)=&mut screen.charts.editor{editor.error=Some(text);}screen.charts.preview_suspended=true;screen.reload(w,cx);}
                }cx.notify();
            });
        }));
        cx.notify();
    }
    fn open_chart_delete(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, cx| {
            let Some(screen) = owner.upgrade() else {
                return dialog;
            };
            let state = screen.read(cx);
            let name = state
                .settings_snapshot()
                .chart_widgets
                .iter()
                .find(|v| Some(&v.id) == state.charts.removing.as_ref())
                .map_or(String::new(), |v| v.name.clone());
            let cancel = owner.clone();
            let remove = owner.clone();
            let close = owner.clone();
            dialog
                .title("Delete widget")
                .close_button(!state.charts.saving)
                .keyboard(!state.charts.saving)
                .overlay_closable(!state.charts.saving)
                .child(
                    div()
                        .child(format!("Delete “{name}” from this dashboard?"))
                        .children(state.charts.save_error.clone())
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    map_button("chart-delete-cancel", "Cancel")
                                        .disabled(state.charts.saving)
                                        .on_click(move |_, w, cx| {
                                            let _ = cancel.update(cx, |s, cx| {
                                                s.charts.removing = None;
                                                w.close_dialog(cx);
                                            });
                                        }),
                                )
                                .child(
                                    map_button("chart-delete-confirm", "Delete widget")
                                        .danger()
                                        .disabled(state.charts.saving)
                                        .on_click(move |_, w, cx| {
                                            let _ = remove.update(cx, |s, cx| {
                                                let widgets = s
                                                    .settings_snapshot()
                                                    .chart_widgets
                                                    .into_iter()
                                                    .filter(|v| {
                                                        Some(&v.id) != s.charts.removing.as_ref()
                                                    })
                                                    .collect();
                                                s.save_chart_widgets(widgets, false, w, cx);
                                            });
                                        }),
                                ),
                        ),
                )
                .on_close(move |_, _, cx| {
                    let _ = close.update(cx, |s, cx| {
                        s.charts.removing = None;
                        cx.notify();
                    });
                })
        });
    }
    pub(super) fn render_charts(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.settings_snapshot();
        let writable = self.chart_writable(cx);
        let owner = cx.weak_entity();
        let updated = if self.loading {
            "Loading charts…".into()
        } else {
            self.charts.report.as_ref().map_or(String::new(), |r| {
                let mut p = boardcraft_client::UserPresentation::default();
                if let Some((_, _, f)) = self.binding.local_clock() {
                    p.time_format = f;
                }
                format!(
                    "Updated {} · {}",
                    super::super::hour_caption(evaluated_clock(&r.evaluated_at), &p),
                    r.time_zone
                )
            })
        };
        let mut body = div()
            .id("board-charts-view")
            .test_support()
            .w_full()
            .min_w(px(900.))
            .pb(rems(2.5))
            .line_height(gpui_kit::relative(1.2));
        let mut heading = div()
            .flex()
            .items_center()
            .justify_between()
            .mb(rems(0.875))
            .child(
                div()
                    .id("charts-load-status")
                    .role(Role::Status)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(updated),
            );
        if writable {
            heading = heading.child(
                Button::new("chart-add-widget")
                    .label("Add widget")
                    .icon(IconName::Plus)
                    .outline()
                    .disabled(self.charts.journal_loading)
                    .dropdown_menu(move |menu, _, _| {
                        [
                            ("Chart", Kind::Bar),
                            ("Map", Kind::Map),
                            ("Numbers", Kind::Number),
                        ]
                        .into_iter()
                        .fold(menu, |menu, (name, kind)| {
                            let owner = owner.clone();
                            menu.item(PopupMenuItem::new(name).on_click(move |_, w, cx| {
                                let _ = owner.update(cx, |s, cx| s.new_chart(kind, w, cx));
                            }))
                        })
                    }),
            );
        }
        body = body.child(heading);
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("charts-error")
                    .test_support()
                    .role(Role::Alert)
                    .text_color(cx.theme().danger)
                    .child(error.clone())
                    .child(
                        map_button("charts-retry", "Retry charts")
                            .on_click(cx.listener(|s, _, w, cx| s.reload(w, cx))),
                    ),
            );
        }
        if let Some(error) = &self.charts.save_error {
            body = body.child(
                div()
                    .id("charts-save-error")
                    .role(Role::Alert)
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if let Some(note) = settings
            .configuration_note
            .as_ref()
            .filter(|n| !n.is_empty())
        {
            body = body.child(div().p_3().bg(cx.theme().muted).child(note.clone()).when(
                writable,
                |row| {
                    row.child(
                        map_button(
                            "charts-review-import",
                            "I have reviewed the imported settings",
                        )
                        .disabled(self.charts.saving)
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.save_chart_widgets(s.settings_snapshot().chart_widgets, true, w, cx)
                        })),
                    )
                },
            ));
        }
        if !self.loading && self.error.is_none() && settings.chart_widgets.is_empty() {
            body = body.child(
                div()
                    .py(rems(2.25))
                    .child(div().text_xl().font_medium().child(if writable {
                        "Build your dashboard"
                    } else {
                        "No widgets yet"
                    }))
                    .when(writable, |empty| {
                        empty.child(
                            map_button("chart-add-first", "Add chart")
                                .primary()
                                .on_click(cx.listener(|s, _, w, cx| s.new_chart(Kind::Bar, w, cx))),
                        )
                    }),
            );
        }
        let mut grid = div()
            .id("chart-widget-grid")
            .test_support()
            .grid()
            .grid_cols(2)
            .gap(rems(1.125));
        self.charts.presentations.retain(|key, _| {
            !key.starts_with("dashboard:")
                || settings
                    .chart_widgets
                    .iter()
                    .any(|widget| key == &format!("dashboard:{}", widget.id))
        });
        for (index, definition) in settings.chart_widgets.iter().enumerate() {
            let result = self
                .charts
                .report
                .as_ref()
                .and_then(|r| r.widgets.iter().find(|v| v.id == definition.id))
                .cloned();
            let id = definition.id.clone();
            let state = self
                .charts
                .presentations
                .entry(format!("dashboard:{id}"))
                .or_default();
            if state.card_focus.is_none() {
                let focus = cx.focus_handle().tab_stop(false);
                let enter = cx.weak_entity();
                let leave = enter.clone();
                state
                    ._card_focus_events
                    .push(w.on_focus_in(&focus, cx, move |_, cx| {
                        let _ = enter.update(cx, |_, cx| cx.notify());
                    }));
                state
                    ._card_focus_events
                    .push(w.on_focus_out(&focus, cx, move |_, _, cx| {
                        let _ = leave.update(cx, |_, cx| cx.notify());
                    }));
                state.card_focus = Some(focus);
            }
            let focus = state.card_focus.as_ref().unwrap().clone();
            let focused = focus.contains_focused(w, cx);
            let configured = self
                .charts
                .editor
                .as_ref()
                .is_some_and(|editor| editor.draft.widget.id == id)
                || self.charts.fullscreen.as_ref() == Some(&id)
                || self.charts.menu_open.as_ref() == Some(&id);
            let hover_group = key(format!("chart-hover-{}-{id}", self.view.id));
            let reveal = self.presentation.is_touch() || focused || configured;
            let menu_state_id = id.clone();
            let menu_state_owner = cx.weak_entity();
            let menu_owner = cx.weak_entity();
            let count = settings.chart_widgets.len();
            let saving = self.charts.saving;
            let name = definition.name.clone();
            let mut widget = div()
                .id(key(format!("chart-widget-{id}")))
                .test_support()
                .group(hover_group.clone())
                .track_focus(&focus)
                .min_w_0()
                .border_1()
                .border_color(cx.theme().border)
                .when(focused || configured, |card| {
                    card.border_color(cx.theme().primary)
                })
                .hover(|style| style.border_color(cx.theme().primary))
                .rounded(rems(0.5))
                .pt_4()
                .px(rems(1.125))
                .pb(rems(0.625))
                .bg(cx.theme().background)
                .when(definition.kind == Kind::StackedBar, |v| v.col_span(2))
                .when(definition.kind == Kind::Number, |v| v.min_h(rems(11.25)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .mb(rems(0.875))
                        .child(
                            div()
                                .text_size(rems(1.0625))
                                .font_medium()
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .when(!reveal, |control| {
                                    control
                                        .opacity(0.)
                                        .group_hover(hover_group.clone(), |style| style.opacity(1.))
                                })
                                .child(
                                    Button::new(key(format!("chart-menu-{id}")))
                                        .icon(IconName::Ellipsis)
                                        .ghost()
                                        .accessibility_label(format!("Widget menu for {name}"))
                                        .dropdown_menu(move |menu, _, _| {
                                            let actions = [
                                                ("Full screen", "fullscreen", false),
                                                ("Settings", "settings", saving),
                                                ("Duplicate", "duplicate", saving),
                                                ("Move back", "back", saving || index == 0),
                                                (
                                                    "Move ahead",
                                                    "ahead",
                                                    saving || index + 1 == count,
                                                ),
                                                ("Delete", "delete", saving),
                                            ];
                                            actions
                                                .into_iter()
                                                .take(if writable { 6 } else { 1 })
                                                .fold(menu, |menu, (name, command, disabled)| {
                                                    let owner = menu_owner.clone();
                                                    let id = id.clone();
                                                    menu.item(
                                                        PopupMenuItem::new(name)
                                                            .disabled(disabled)
                                                            .on_click(move |_, w, cx| {
                                                                let _ =
                                                                    owner.update(cx, |s, cx| {
                                                                        s.chart_command(
                                                                            &id, command, w, cx,
                                                                        )
                                                                    });
                                                            }),
                                                    )
                                                })
                                        })
                                        .on_open_change(move |open, _, cx| {
                                            let _ = menu_state_owner.update(cx, |screen, cx| {
                                                if *open {
                                                    screen.charts.menu_open =
                                                        Some(menu_state_id.clone());
                                                } else if screen.charts.menu_open.as_ref()
                                                    == Some(&menu_state_id)
                                                {
                                                    screen.charts.menu_open = None;
                                                }
                                                cx.notify();
                                            });
                                        }),
                                ),
                        ),
                );
            if let Some(result) = result {
                widget = widget.child(self.render_chart_widget(
                    &result,
                    definition,
                    "dashboard",
                    writable,
                    w,
                    cx,
                ));
            } else if !self.loading && self.error.is_none() {
                widget = widget.child(div().p_6().child("Chart data is unavailable."));
            }
            grid = grid.child(widget);
        }
        body = body.child(grid);
        if let Some(report) = &self.charts.report {
            let policy = report.policy.clone();
            body = body.child(
                div()
                    .mt(rems(1.125))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div().flex().child(
                            Button::new("chart-policy")
                                .accessibility_label("How these charts calculate results")
                                .ghost()
                                .h_auto()
                                .p_0()
                                .border_0()
                                .line_height(gpui_kit::relative(1.2))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .child(
                                            gpui_kit::component::Icon::new(
                                                if self.charts.policy_open {
                                                    IconName::ChevronDown
                                                } else {
                                                    IconName::ChevronRight
                                                },
                                            )
                                            .size(rems(0.625)),
                                        )
                                        .child("How these charts calculate results"),
                                )
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.charts.policy_open = !s.charts.policy_open;
                                    cx.notify();
                                })),
                        ),
                    )
                    .when(self.charts.policy_open, |row| row.child(policy)),
            );
        }
        let measured = cx.weak_entity();
        div()
            .id("charts-body-scroll")
            .test_support()
            .w_full()
            .when(self.presentation.is_touch(), |scroll| {
                let (left, right) = crate::board_chrome::board_content_insets(self.presentation);
                scroll.w(
                    (w.viewport_size().width - rems(left + right).to_pixels(w.rem_size()))
                        .max(px(0.)),
                )
            })
            .min_w_0()
            .overflow_x_scroll()
            .when(
                self.presentation.is_touch()
                    && (self.settings.is_some() || self.has_chart_overlay()),
                |scroll| scroll.overflow_x_hidden(),
            )
            .restrict_scroll_to_axis()
            .track_scroll(&self.charts.scroll)
            .on_prepaint(move |bounds, w, cx| {
                let measured = measured.clone();
                w.defer(cx, move |_, cx| {
                    let _ = measured.update(cx, |screen, cx| {
                        if screen.charts.viewport_width != Some(bounds.size.width) {
                            screen.charts.viewport_width = Some(bounds.size.width);
                            cx.notify();
                        }
                    });
                });
            })
            .child(body)
            .into_any_element()
    }
}
