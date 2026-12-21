//! Retained saved-view screens for desktop, browser and the phone presentation.
use super::*;
use boardcraft_client::{
    BoardColumn, ColumnKind, MapPoint, MapQuery, MapReport, SaveMapView, SavedView, ViewFilter,
    ViewFilterGroup, ViewFilterMode, ViewFilterOperator, ViewKind, ViewSettings,
};
use gpui_kit::base::{Link, Selectable, StyledExt};
use gpui_kit::component::{
    Colorize, IndexPath,
    button::{ButtonCustomVariant, ButtonVariants},
    popover::Popover,
    select::{Select, SelectEvent, SelectItem, SelectState},
};
use gpui_kit::{
    AnyElement, Bounds, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, PinchEvent,
    Pixels, Point, ScrollEvent, ScrollSource, TouchPhase, canvas, px, rems,
};

mod calendar;
mod chart_map;
mod charts;
mod forms;
mod kanban;
mod offline;
mod settings;
mod table;
pub(super) use settings::Section;

fn saved_map_setup_issues(settings: Option<&ViewSettings>) -> Vec<String> {
    let mut issues = Vec::new();
    if let Some(note) = settings
        .and_then(|settings| settings.configuration_note.as_ref())
        .filter(|note| !note.is_empty())
    {
        issues.push(note.clone());
    }
    if settings
        .and_then(|settings| settings.location_column_id)
        .is_none()
    {
        let issue = "Choose a Location column to configure this map.";
        if !issues.iter().any(|saved| saved == issue) {
            issues.push(issue.into());
        }
    }
    issues
}

struct MapFonts(bool);
impl gpui_kit::Global for MapFonts {}

fn register_map_fonts(cx: &mut App) {
    if cx.has_global::<MapFonts>() {
        return;
    }
    let loaded = match cx.text_system().add_fonts(vec![
        std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Regular.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Medium.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-SemiBold.ttf")),
        std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Bold.ttf")),
    ]) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("Boardcraft: Map font registration failed: {error}");
            false
        }
    };
    cx.set_global(MapFonts(loaded));
}

fn map_font(cx: &App) -> SharedString {
    if cx.try_global::<MapFonts>().is_some_and(|fonts| fonts.0) {
        "Figtree".into()
    } else {
        cx.theme().font_family.clone()
    }
}

const MAX_LATITUDE: f64 = 85.05112878;
const DETAIL_PAGE: usize = 100;
const CALCULATION_POLICY: &str = "Calculations cover the complete matching active board. Each distinct multi-value membership contributes once to each bucket/series. Count totals can exceed unique items. Numeric calculations exclude missing numbers, retain zero and negative values, and calculate the report total over all plotted memberships. Numeric Formula metrics reuse the cell formula engine; inapplicable or failed results are excluded with a warning. Formula calculations require at most 10,000 matching items and 250,000 dependency evaluations/input cells; larger results require narrower filters. Maps require at most 10,000 stored locations and never geocode addresses. Blank axes and subitems are excluded unless selected. Weeks run Monday–Sunday; other date buckets start on the first calendar day. All widgets share one Australia/Brisbane report date. Enabled subitems use their own values in the same board columns; separate subitem column mappings are not provided.";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MapDraft {
    revision: i64,
    settings: ViewSettings,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OldMapDraft {
    revision: i64,
    location_column_id: Option<Uuid>,
    filter: String,
    filters: ViewFilters,
    #[serde(default)]
    configuration_note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    longitude: f64,
    latitude: f64,
    zoom: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            longitude: 0.,
            latitude: 0.,
            zoom: 2.,
        }
    }
}

fn unproject(x: f64, y: f64, zoom: f64) -> (f64, f64) {
    let world = 256. * 2_f64.powf(zoom);
    let longitude = (x / world * 360.).rem_euclid(360.) - 180.;
    let latitude = (std::f64::consts::PI * (1. - 2. * y / world))
        .sinh()
        .atan()
        .to_degrees();
    (longitude, latitude.clamp(-MAX_LATITUDE, MAX_LATITUDE))
}

fn map_button(id: impl Into<gpui_kit::ElementId>, label: impl Into<SharedString>) -> Button {
    let label = label.into();
    Button::new(id)
        .accessibility_label(label.clone())
        .child(div().text_xs().child(label))
        .xsmall()
        .h_auto()
        .line_height(gpui_kit::relative(1.2))
        .px(rems(0.5625))
        .py(rems(0.3125))
}

fn settings_button(id: impl Into<gpui_kit::ElementId>, label: &'static str, touch: bool) -> Button {
    Button::new(id)
        .accessibility_label(label)
        .child(div().text_size(rems(0.8125)).child(label))
        .h_auto()
        .p(rems(0.4375))
        .when(touch, |button| button.min_h(rems(2.75)))
}

fn coordinates(point: &MapPoint) -> Option<(f64, f64)> {
    Some((point.longitude.parse().ok()?, point.latitude.parse().ok()?))
}

fn fit_camera(
    points: &[&MapPoint],
    width: f64,
    height: f64,
    padding: f64,
    maximum: u8,
) -> Option<Camera> {
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    for point in points {
        let (longitude, latitude) = coordinates(point)?;
        let (x, y) = offline::project(longitude, latitude, 0.);
        bounds = Some(match bounds {
            None => (x, y, x, y),
            Some((left, top, right, bottom)) => {
                (left.min(x), top.min(y), right.max(x), bottom.max(y))
            }
        });
    }
    let (left, top, right, bottom) = bounds?;
    let scale_x = (width - 2. * padding).max(1.) / (right - left).max(0.000_001);
    let scale_y = (height - 2. * padding).max(1.) / (bottom - top).max(0.000_001);
    let zoom = scale_x
        .min(scale_y)
        .log2()
        .floor()
        .clamp(1., f64::from(maximum));
    let (longitude, latitude) = unproject((left + right) / 2., (top + bottom) / 2., 0.);
    Some(Camera {
        longitude,
        latitude,
        zoom,
    })
}

#[derive(Clone)]
struct Cluster {
    ids: Vec<Uuid>,
    longitude: f64,
    latitude: f64,
    label: String,
}

fn clusters(points: &[MapPoint], zoom: f64) -> Vec<Cluster> {
    let mut buckets: BTreeMap<(i64, i64), Vec<&MapPoint>> = BTreeMap::new();
    for point in points {
        if let Some((longitude, latitude)) = coordinates(point) {
            let (x, y) = offline::project(longitude, latitude, zoom);
            buckets
                .entry(((x / 60.).floor() as i64, (y / 60.).floor() as i64))
                .or_default()
                .push(point);
        }
    }
    buckets
        .into_values()
        .map(|points| {
            let mut left = f64::INFINITY;
            let mut right = f64::NEG_INFINITY;
            let mut top = f64::NEG_INFINITY;
            let mut bottom = f64::INFINITY;
            for point in &points {
                let (longitude, latitude) = coordinates(point).expect("projected location");
                left = left.min(longitude);
                right = right.max(longitude);
                top = top.max(latitude);
                bottom = bottom.min(latitude);
            }
            Cluster {
                ids: points.iter().map(|point| point.id).collect(),
                longitude: (left + right) / 2.,
                latitude: (top + bottom) / 2.,
                label: if points.len() == 1 {
                    points[0].name.clone()
                } else {
                    format!("{} locations. Select to zoom or browse.", points.len())
                },
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
enum DragTime {
    Event(Duration),
    Dispatch(web_time::Instant),
}
impl DragTime {
    fn new(timestamp: Option<Duration>, dispatched: web_time::Instant) -> Self {
        timestamp.map_or(Self::Dispatch(dispatched), Self::Event)
    }
    fn elapsed_since(self, earlier: Self) -> Option<Duration> {
        match (self, earlier) {
            (Self::Event(now), Self::Event(earlier)) => now.checked_sub(earlier),
            (Self::Dispatch(now), Self::Dispatch(earlier)) => now.checked_duration_since(earlier),
            _ => None,
        }
    }
}

struct Inertia {
    started: web_time::Instant,
    duration: f64,
    origin: (f64, f64),
    offset: (f64, f64),
    zoom: f64,
}

struct NormalMap {
    camera: Camera,
    selected: Vec<Uuid>,
    details_open: bool,
    page: usize,
    scroll: Point<Pixels>,
    fitted: bool,
}

struct Pinch {
    anchor: (f64, f64),
    clusters: Vec<Cluster>,
}

pub(super) struct ViewScreen {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    view: SavedView,
    columns: Vec<BoardColumn>,
    presentation: UiPresentation,
    report: Option<MapReport>,
    kanban: kanban::KanbanState,
    calendar: calendar::CalendarState,
    charts: charts::ChartsState,
    forms: forms::FormsState,
    table_search: Option<String>,
    table_save: Option<Task<()>>,
    table_header_sort: bool,
    table_matched_items: usize,
    embedded_map: bool,
    chart_map_fullscreen: bool,
    chart_input_blocked: bool,
    loading: bool,
    error: Option<String>,
    generation: u64,
    request: Option<Task<()>>,
    items_changed: bool,
    camera: Camera,
    viewport: Option<Bounds<Pixels>>,
    available_height: Option<Pixels>,
    content_bounds: Option<Bounds<Pixels>>,
    fitted: bool,
    dragging: Option<(Point<Pixels>, Camera)>,
    drag_samples: Vec<(DragTime, Point<Pixels>)>,
    drag_time: Option<DragTime>,
    drag_clock_invalid: bool,
    inertia: Option<Inertia>,
    inertia_generation: u64,
    pinch: Option<Pinch>,
    box_zoom: Option<(Point<Pixels>, Point<Pixels>, Camera, bool)>,
    last_tap: Option<web_time::Instant>,
    tap_count: u32,
    touch_moved: bool,
    touch_controls: Vec<Bounds<Pixels>>,
    focus: FocusHandle,
    selected: Vec<Uuid>,
    details_open: bool,
    page: usize,
    details_scroll: gpui_kit::ScrollHandle,
    basemap: Option<Rc<RefCell<offline::Basemap>>>,
    background_error: Option<String>,
    settings: Option<Entity<MapSettings>>,
    expanded: bool,
    normal_map: Option<NormalMap>,
    normal_height: Pixels,
    fullscreen_content: Option<Entity<FullscreenMap>>,
    fullscreen_focus: FocusHandle,
    policy_open: bool,
    preserve_camera_on_resize: bool,
    draft: Option<MapDraft>,
    draft_key: Option<String>,
    stored_draft: Option<String>,
    draft_loading: bool,
    draft_writing: bool,
    draft_error: Option<String>,
    draft_request: Option<Task<()>>,
}

impl ViewScreen {
    fn accept_visual_definition(
        &mut self,
        report: &boardcraft_client::VisualReport,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.accept_saved_definition(
            report.board_id,
            report.view_id,
            report.view_revision,
            &report.saved_view,
            report.matched_items,
            w,
            cx,
        )
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    pub(super) fn accept_saved_definition(
        &mut self,
        board: Uuid,
        view: Uuid,
        revision: i64,
        saved: &SavedView,
        matched_items: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if board != self.board
            || view != self.view.id
            || saved.id != view
            || saved.revision != revision
            || saved.kind != self.view.kind
            || saved.settings.is_none()
        {
            self.error = Some("View data is unavailable. Retry view to load it again.".into());
            return false;
        }
        let known = self
            .settings
            .as_ref()
            .map_or(self.view.revision, |settings| {
                self.view.revision.max(settings.read(cx).accepted.revision)
            });
        if saved.revision < known {
            return false;
        }
        if &self.view == saved {
            return true;
        }
        let previous = self.settings_snapshot();
        self.view = saved.clone();
        let current = self.settings_snapshot();
        if !self.is_table() && self.draft.is_none() && previous.search != current.search {
            self.publish_query(w, cx);
        }
        if matched_items > 50_000 && previous != current {
            if self.is_date_view() {
                self.calendar.report = None;
            } else {
                self.kanban.report = None;
            }
        }
        if let Some(settings) = &self.settings {
            let retained = self.draft.is_some();
            let saved = saved.clone();
            let columns = self.columns.clone();
            let pristine = settings.update(cx, |settings, cx| {
                let pristine = !retained && !settings.dirty;
                settings.accepted = saved.clone();
                if pristine {
                    let definition = saved.settings.as_ref().expect("visual settings validated");
                    settings.expected_revision = saved.revision;
                    settings.review = false;
                    settings.error = None;
                    settings.editors = settings::Editors::new(definition);
                    let selected = match saved.kind {
                        ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt => {
                            definition.date_column_id
                        }
                        ViewKind::Kanban => definition.status_column_id,
                        _ => definition.location_column_id,
                    };
                    settings.choices = MapSettings::location_choices(
                        columns.clone(),
                        selected,
                        selected,
                        saved.kind,
                    );
                    let choices = settings.choices.clone();
                    settings.location.update(cx, |state, cx| {
                        state.set_items(choices, w, cx);
                        state.set_selected_value(&selected, w, cx);
                    });
                    let end = definition.end_date_column_id;
                    let choices = MapSettings::layout_choices(
                        columns.clone(),
                        end,
                        end,
                        &[ColumnKind::Date],
                        "Use start date for one-day items",
                    );
                    settings.date_end.update(cx, |state, cx| {
                        state.set_items(choices, w, cx);
                        state.set_selected_value(&end, w, cx);
                    });
                    let status = definition.status_column_id;
                    let choices = MapSettings::layout_choices(
                        columns,
                        status,
                        status,
                        &[ColumnKind::Status],
                        "Board group color",
                    );
                    settings.color_status.update(cx, |state, cx| {
                        state.set_items(choices, w, cx);
                        state.set_selected_value(&status, w, cx);
                    });
                }
                cx.notify();
                pristine
            });
            if pristine {
                let settings = settings.downgrade();
                w.defer(cx, move |w, cx| {
                    let _ = settings.update(cx, |settings, cx| {
                        settings.sync_editors(w, cx);
                        settings.refresh_facets(w, cx);
                        cx.notify();
                    });
                });
            }
        }
        true
    }
    fn is_kanban(&self) -> bool {
        self.view.kind == ViewKind::Kanban
    }
    fn map_input_blocked(&self) -> bool {
        self.presentation.is_touch() && (self.settings.is_some() || self.chart_input_blocked)
    }
    fn is_charts(&self) -> bool {
        self.view.kind == ViewKind::Charts
    }
    pub(super) fn is_form(&self) -> bool {
        self.view.kind == ViewKind::Form
    }
    pub(super) fn is_table(&self) -> bool {
        self.view.kind == ViewKind::Table
    }
    fn is_date_view(&self) -> bool {
        matches!(
            self.view.kind,
            ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt
        )
    }
    fn is_interval(&self) -> bool {
        matches!(self.view.kind, ViewKind::Timeline | ViewKind::Gantt)
    }
    pub(super) fn kind(&self) -> ViewKind {
        self.view.kind
    }
    pub(super) fn view_id(&self) -> Uuid {
        self.view.id
    }
    fn effective_settings(&self) -> &ViewSettings {
        if self.is_charts() && self.charts.preview_suspended {
            return self
                .view
                .settings
                .as_ref()
                .expect("Charts settings initialized");
        }
        self.draft.as_ref().map_or_else(
            || {
                self.view
                    .settings
                    .as_ref()
                    .expect("Map settings initialized")
            },
            |draft| &draft.settings,
        )
    }
    pub(super) fn settings_snapshot(&self) -> ViewSettings {
        self.effective_settings().clone()
    }
    pub(super) fn current_search(&self) -> &str {
        if self.is_table()
            && let Some(search) = &self.table_search
        {
            return search;
        }
        if self.is_charts()
            && let Some(search) = &self.charts.query_search
        {
            return search;
        }
        &self.effective_settings().search
    }
    pub(super) fn configuration_note(&self) -> Option<String> {
        self.effective_settings().configuration_note.clone()
    }

    pub(super) fn restore_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_form() {
            self.restore_form(w, cx);
            return;
        }
        if self.is_kanban() {
            self.load_kanban_entry_drafts(w, cx);
        }
        if self.is_charts() {
            self.load_chart_drafts(w, cx);
        }
        let map = cx.weak_entity();
        w.defer(cx, move |w, cx| {
            let _ = map.update(cx, |map, cx| map.publish_query(w, cx));
        });
        let Some(key) = self.draft_key.clone() else {
            self.reload(w, cx);
            return;
        };
        self.draft_loading = true;
        let binding = self.binding.clone();
        self.draft_request=Some(cx.spawn_in(w,async move |map,cx| {
            let stored=binding.read_label_draft(key).await;
            let _=map.update_in(cx,|map,w,cx| {
                map.draft_loading=false;map.draft_request=None;
                match stored {
                    Ok(stored)=>{
                        map.stored_draft=stored.clone();
                        if let Some(raw)=stored {
                            match map.decode_draft(&raw) {
                                Ok(draft) if draft.revision>0&&draft.settings.search.encode_utf16().count()<=240=>{
                                    map.draft=Some(draft);
                                    map.publish_query(w,cx);
                                    map.persist_draft(w,cx);
                                }
                                Err(error)=>map.draft_error=Some(error.into()),
                                _=>map.draft_error=Some("The retained view draft could not be read. Keep this view open until you save or discard the draft.".into()),
                            }
                        }
                    }
                    Err(())=>map.draft_error=Some("Device storage is unavailable. Keep this view open until your settings are saved.".into()),
                }
                map.reload(w,cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn publish_query(&self, w: &mut Window, cx: &mut Context<Self>) {
        let query = self.current_search().to_owned();
        if self.is_table() {
            let owner = self.owner.clone();
            w.defer(cx, move |w, cx| {
                let _ = owner.update(cx, |table, cx| {
                    table
                        .search
                        .update(cx, |input, cx| input.set_value(query, w, cx));
                    cx.notify();
                });
            });
            return;
        }
        let _ = self.owner.update(cx, |table, cx| {
            table.result_search = query.clone();
            table.view_filters = ViewFilters::default();
            table
                .search
                .update(cx, |input, cx| input.set_value(query, w, cx));
            cx.notify();
        });
    }

    fn decode_draft(&self, raw: &str) -> Result<MapDraft, &'static str> {
        if let Ok(draft) = serde_json::from_str::<MapDraft>(raw) {
            return Ok(draft);
        }
        let old: OldMapDraft = serde_json::from_str(raw).map_err(|_| "The retained view draft could not be read. Keep this view open until you save or discard the draft.")?;
        let mut settings = ViewSettings::default();
        settings.search = old.filter;
        settings.location_column_id = old.location_column_id;
        settings.configuration_note = old.configuration_note;
        settings.group_ids = old.filters.group_ids;
        if old.filters.include_empty_status || !old.filters.status_values.is_empty() {
            let column = self
                .columns
                .iter()
                .filter(|c| c.kind == ColumnKind::Status)
                .min_by_key(|c| (c.position, c.id))
                .ok_or("Your retained view draft has Status filters, but no active Status column is available. Restore the Status column and reopen this view. The stored draft is kept.")?;
            let mut filter = ViewFilter::new(
                column.id.to_string(),
                if old.filters.include_empty_status {
                    ViewFilterOperator::IsEmpty
                } else {
                    ViewFilterOperator::Equals
                },
            );
            if !old.filters.include_empty_status {
                filter.values = old.filters.status_values;
            }
            settings.filters.push(filter);
        }
        Ok(MapDraft {
            revision: old.revision,
            settings,
        })
    }

    fn persist_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_table() && self.table_header_sort {
            return;
        }
        if self.draft_loading || self.draft_writing {
            return;
        }
        let Some(key) = self.draft_key.clone() else {
            return;
        };
        let wanted = self
            .draft
            .as_ref()
            .and_then(|draft| serde_json::to_string(draft).ok());
        if wanted == self.stored_draft {
            return;
        }
        let expected = self.stored_draft.clone();
        let binding = self.binding.clone();
        self.draft_writing = true;
        // Keep this screen alive until its latest queued draft has reached storage.
        let retained = cx.entity();
        cx.spawn_in(w,async move |_,cx| {
            let saved=binding.update_label_draft(key,expected,wanted.clone()).await;
            let _=retained.update_in(cx,|map,w,cx| {
                map.draft_writing=false;
                match saved {
                    Ok(true)=>{map.stored_draft=wanted;map.draft_error=None;map.persist_draft(w,cx);}
                    Ok(false)=>map.draft_error=Some("This view draft changed in another window. Keep this view open until you save your settings.".into()),
                    Err(())=>map.draft_error=Some("Device storage is unavailable. Keep this view open until your settings are saved.".into()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn preview_settings(&mut self, settings: ViewSettings, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_table() {
            self.table_header_sort = false;
        }
        if self.is_charts() {
            self.charts.preview_suspended = false;
        }
        let revision = self
            .draft
            .as_ref()
            .map_or(self.view.revision, |draft| draft.revision);
        self.draft = Some(MapDraft { revision, settings });
        self.publish_query(w, cx);
        self.persist_draft(w, cx);
        self.read(Duration::from_millis(200), w, cx);
    }

    fn discard_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.table_header_sort = false;
        if self.is_charts() {
            self.charts.preview_suspended = false;
        }
        self.draft = None;
        self.publish_query(w, cx);
        self.persist_draft(w, cx);
        self.reload(w, cx);
    }

    fn accept_saved(&mut self, saved: SavedView, w: &mut Window, cx: &mut Context<Self>) {
        self.table_header_sort = false;
        if self.is_charts() {
            self.charts.preview_suspended = false;
        }
        self.view = saved;
        self.draft = None;
        self.publish_query(w, cx);
        self.persist_draft(w, cx);
        self.reload(w, cx);
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    pub(super) fn new(
        owner: WeakEntity<Table>,
        binding: session::Session,
        board: Uuid,
        mut view: SavedView,
        columns: Vec<BoardColumn>,
        actor: Option<Uuid>,
        presentation: UiPresentation,
        cx: &mut Context<Self>,
    ) -> Self {
        register_map_fonts(cx);
        view.settings.get_or_insert_with(ViewSettings::default);
        let (basemap, background_error) = if view.kind != ViewKind::Map {
            (None, None)
        } else {
            match offline::Basemap::new() {
                Ok(map) => (Some(Rc::new(RefCell::new(map))), None),
                Err(error) => (None, Some(error)),
            }
        };
        let kind = if view.kind == ViewKind::Table {
            "table"
        } else if view.kind == ViewKind::Charts {
            "charts"
        } else if view.kind == ViewKind::Timeline {
            "timeline"
        } else if view.kind == ViewKind::Gantt {
            "gantt"
        } else if view.kind == ViewKind::Calendar {
            "calendar"
        } else if view.kind == ViewKind::Kanban {
            "kanban"
        } else {
            "map"
        };
        let draft_key = actor.map(|actor| format!("{kind}-view:{actor}:{board}:{}", view.id));
        let charts = charts::ChartsState::new(actor, board, view.id);
        let forms = forms::FormsState::new(actor, board, view.id, view.revision);
        Self {
            owner,
            binding,
            board,
            view,
            columns,
            presentation,
            report: None,
            kanban: kanban::KanbanState::new(actor, board),
            calendar: calendar::CalendarState::default(),
            charts,
            forms,
            table_search: None,
            table_save: None,
            table_header_sort: false,
            table_matched_items: 0,
            embedded_map: false,
            chart_map_fullscreen: false,
            chart_input_blocked: false,
            loading: true,
            error: None,
            generation: 0,
            request: None,
            items_changed: false,
            camera: Camera::default(),
            viewport: None,
            available_height: None,
            content_bounds: None,
            fitted: false,
            dragging: None,
            drag_samples: Vec::new(),
            drag_time: None,
            drag_clock_invalid: false,
            inertia: None,
            inertia_generation: 0,
            pinch: None,
            box_zoom: None,
            last_tap: None,
            tap_count: 0,
            touch_moved: false,
            touch_controls: Vec::new(),
            focus: cx.focus_handle().tab_stop(true),
            selected: Vec::new(),
            details_open: false,
            page: 0,
            details_scroll: gpui_kit::ScrollHandle::new(),
            basemap,
            background_error,
            settings: None,
            expanded: false,
            normal_map: None,
            normal_height: px(0.),
            fullscreen_content: None,
            fullscreen_focus: cx.focus_handle(),
            policy_open: false,
            preserve_camera_on_resize: false,
            draft: None,
            draft_key,
            stored_draft: None,
            draft_loading: false,
            draft_writing: false,
            draft_error: None,
            draft_request: None,
        }
    }

    pub(super) fn set_presentation(
        &mut self,
        presentation: UiPresentation,
        cx: &mut Context<Self>,
    ) {
        self.presentation = presentation;
        cx.notify();
    }

    pub(super) fn set_query(
        &mut self,
        query: String,
        _filters: ViewFilters,
        delay: Duration,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_search() == query {
            return;
        }
        if self.is_table() {
            self.table_search = Some(query);
            self.read(delay, w, cx);
            return;
        }
        if self.is_charts() {
            self.set_chart_query(query, delay, w, cx);
            return;
        }
        let mut settings = self.settings_snapshot();
        settings.search = query;
        let revision = self
            .draft
            .as_ref()
            .map_or(self.view.revision, |d| d.revision);
        self.draft = Some(MapDraft { revision, settings });
        self.persist_draft(w, cx);
        self.read(delay, w, cx);
    }

    pub(super) fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.read(Duration::ZERO, w, cx);
    }

    // Item events don't change the view catalogue or form definition. Let an
    // active report finish, then catch up once even if many edits arrived.
    pub(super) fn refresh_items(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_form() {
            return;
        }
        if self.request.is_some() {
            self.items_changed = true;
        } else {
            self.reload(w, cx);
        }
    }

    fn catch_up_items(&mut self, generation: u64, w: &mut Window, cx: &mut Context<Self>) {
        if generation == self.generation && std::mem::take(&mut self.items_changed) {
            self.refresh_items(w, cx);
        }
    }

    fn read(&mut self, delay: Duration, w: &mut Window, cx: &mut Context<Self>) {
        if self.embedded_map {
            return;
        }
        if self.is_table() {
            self.read_table(delay, w, cx);
            return;
        }
        if self.is_form() {
            self.read_form(w, cx);
            return;
        }
        if self.is_charts() {
            self.read_charts(delay, w, cx);
            return;
        }
        if self.is_date_view() {
            self.read_calendar(delay, w, cx);
            return;
        }
        if self.is_kanban() {
            self.read_kanban(delay, w, cx);
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.loading = self.report.is_none();
        self.error = None;
        self.request = None;
        let (binding, board, view) = (self.binding.clone(), self.board, self.view.id);
        let query = if let Some(draft) = &self.draft {
            MapQuery::preview(draft.settings.clone())
        } else {
            MapQuery::saved()
        };
        self.request = Some(cx.spawn_in(w, async move |map, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let report =
                session::map_report(&binding, board, view, &query, cx.background_executor()).await;
            let _ = map.update_in(cx, |map, w, cx| {
                map.accept_report(generation, report, w, cx);
                map.catch_up_items(generation, w, cx);
            });
        }));
        cx.notify();
    }

    fn accept_report(
        &mut self,
        generation: u64,
        report: Result<MapReport, EditError>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.generation != generation {
            return;
        }
        self.request = None;
        self.loading = false;
        match report {
            Ok(report) if report.board_id == self.board && report.view_id == self.view.id => {
                let selected_before = !self.selected_points().is_empty();
                self.report = Some(report);
                let selected_now = !self.selected_points().is_empty();
                if selected_before != selected_now {
                    self.details_open = selected_now;
                }
            }
            Ok(_) => {
                self.error = Some("Map data is unavailable. Retry charts to load it again.".into())
            }
            Err(error) => {
                self.error = Some(match &error {
                    EditError::ViewValidation(reason) => reason.message().into(),
                    _ => "Could not load the map. Your settings and previous locations are kept."
                        .into(),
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

    fn points(&self) -> &[MapPoint] {
        self.report
            .as_ref()
            .map_or(&[], |report| report.points.as_slice())
    }
    fn dimensions(&self) -> (f64, f64) {
        self.viewport.map_or((800., 500.), |bounds| {
            (f64::from(bounds.size.width), f64::from(bounds.size.height))
        })
    }
    fn canvas_height(&self, w: &Window) -> Pixels {
        if self.embedded_map && !self.expanded && !self.chart_map_fullscreen {
            if w.viewport_size().width <= px(600.) {
                px(330.)
            } else {
                px(380.)
            }
        } else if self.expanded || self.chart_map_fullscreen {
            (if self.presentation.is_touch() {
                self.available_height.unwrap_or_default()
            } else {
                w.viewport_size().height
            } * 0.64)
                .min(w.rem_size() * 50.)
                .max(w.rem_size() * 16.25)
        } else {
            (if self.presentation.is_touch() {
                self.available_height.unwrap_or_default()
            } else {
                w.viewport_size().height
            } * 0.66)
                .min(w.rem_size() * 53.125)
                .max(w.rem_size() * 16.25)
        }
    }
    fn fit_initial(&mut self, requested_height: Pixels, w: &mut Window, cx: &mut Context<Self>) {
        if self.fitted
            || self.points().is_empty()
            || self.viewport.is_none()
            || requested_height != self.canvas_height(w)
        {
            return;
        }
        self.fit_all(w, cx);
    }
    fn selected_points(&self) -> Vec<&MapPoint> {
        self.points()
            .iter()
            .filter(|point| self.selected.contains(&point.id))
            .collect()
    }
    fn rows(&self) -> Vec<&MapPoint> {
        let selected = self.selected_points();
        if selected.is_empty() {
            self.points().iter().collect()
        } else {
            selected
        }
    }
    fn last_page(&self) -> usize {
        self.rows().len().saturating_sub(1) / DETAIL_PAGE
    }
    fn fit_all(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_inertia();
        self.pinch = None;
        let (width, height) = self.dimensions();
        if let Some(camera) = fit_camera(
            &self.points().iter().collect::<Vec<_>>(),
            width,
            height,
            28.,
            15,
        ) {
            self.camera = camera;
            self.fitted = true;
        }
        cx.notify();
    }
    fn select(&mut self, ids: Vec<Uuid>, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_inertia();
        self.selected = ids;
        self.details_open = true;
        self.page = 0;
        self.details_scroll.set_offset(Default::default());
        self.pinch = None;
        if self.selected.len() > 1 && self.camera.zoom < 19. {
            let (width, height) = self.dimensions();
            let points: Vec<_> = self
                .points()
                .iter()
                .filter(|point| self.selected.contains(&point.id))
                .collect();
            if let Some(camera) = fit_camera(
                &points,
                width,
                height,
                36.,
                (self.camera.zoom.round() + 3.).min(19.) as u8,
            ) {
                self.camera = camera;
            }
        }
        cx.notify();
    }
    fn show_marker(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        self.stop_inertia();
        if let Some((longitude, latitude)) = self
            .points()
            .iter()
            .find(|point| point.id == id)
            .and_then(coordinates)
        {
            self.camera = Camera {
                longitude,
                latitude: latitude.clamp(-MAX_LATITUDE, MAX_LATITUDE),
                zoom: 17.,
            };
            self.select(vec![id], w, cx);
            self.focus.focus(w, cx);
        }
    }
    fn zoom(&mut self, amount: i8, cx: &mut Context<Self>) {
        self.stop_inertia();
        self.pinch = None;
        self.camera.zoom = (self.camera.zoom.round() + f64::from(amount)).clamp(1., 19.);
        cx.notify();
    }
    fn pan(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        self.stop_inertia();
        self.pinch = None;
        let (x, y) = offline::project(
            self.camera.longitude,
            self.camera.latitude,
            self.camera.zoom,
        );
        let (longitude, latitude) = unproject(x + dx, y + dy, self.camera.zoom);
        self.camera.longitude = longitude;
        self.camera.latitude = latitude;
        cx.notify();
    }
    fn stop_inertia(&mut self) {
        self.inertia_generation = self.inertia_generation.wrapping_add(1);
        self.inertia = None;
        self.drag_samples.clear();
        self.drag_time = None;
        self.drag_clock_invalid = false;
        self.box_zoom = None;
    }
    fn accept_drag_time(&mut self, now: DragTime) -> bool {
        if self.drag_clock_invalid {
            return false;
        }
        if self
            .drag_time
            .is_some_and(|last| now.elapsed_since(last).is_none())
        {
            self.drag_clock_invalid = true;
            self.drag_samples.clear();
            return false;
        }
        self.drag_time = Some(now);
        true
    }
    fn prune_drag_samples(&mut self, now: DragTime) {
        while self.drag_samples.len() > 1
            && now
                .elapsed_since(self.drag_samples[0].0)
                .is_some_and(|elapsed| elapsed > Duration::from_millis(50))
        {
            self.drag_samples.remove(0);
        }
    }
    fn record_drag_sample(
        &mut self,
        position: Point<Pixels>,
        timestamp: Option<Duration>,
        cx: &Context<Self>,
    ) {
        if !f64::from(position.x).is_finite() || !f64::from(position.y).is_finite() {
            self.drag_clock_invalid = true;
            self.drag_samples.clear();
            return;
        }
        let now = DragTime::new(timestamp, cx.background_executor().now());
        if !self.accept_drag_time(now) {
            return;
        }
        self.drag_samples.push((now, position));
        self.prune_drag_samples(now);
    }
    fn finish_drag(&mut self, timestamp: Option<Duration>, w: &mut Window, cx: &mut Context<Self>) {
        self.dragging = None;
        let now = cx.background_executor().now();
        let released = DragTime::new(timestamp, now);
        if !self.accept_drag_time(released) {
            return;
        }
        self.prune_drag_samples(released);
        let samples = std::mem::take(&mut self.drag_samples);
        if samples.len() < 2 {
            return;
        }
        let (first_time, first) = samples[0];
        let (last_time, last) = samples[samples.len() - 1];
        let Some(elapsed) = last_time.elapsed_since(first_time) else {
            return;
        };
        let milliseconds = elapsed.as_millis();
        if milliseconds == 0 {
            return;
        }
        let seconds = milliseconds as f64 / 1000.;
        let velocity = (
            f64::from(last.x - first.x) * 0.2 / seconds,
            f64::from(last.y - first.y) * 0.2 / seconds,
        );
        let duration = velocity.0.hypot(velocity.1) / (3400. * 0.2);
        let offset = (
            (-velocity.0 * duration / 2.).round(),
            (-velocity.1 * duration / 2.).round(),
        );
        if !duration.is_finite()
            || duration <= 0.
            || !offset.0.is_finite()
            || !offset.1.is_finite()
            || offset == (0., 0.)
        {
            return;
        }
        self.inertia_generation = self.inertia_generation.wrapping_add(1);
        self.inertia = Some(Inertia {
            started: now,
            duration,
            origin: offline::project(
                self.camera.longitude,
                self.camera.latitude,
                self.camera.zoom,
            ),
            offset,
            zoom: self.camera.zoom,
        });
        self.next_inertia_frame(w, cx);
    }
    fn next_inertia_frame(&self, w: &mut Window, cx: &Context<Self>) {
        let map = cx.weak_entity();
        let generation = self.inertia_generation;
        w.on_next_frame(move |w, cx| {
            let _ = map.update(cx, |map, cx| {
                if generation != map.inertia_generation {
                    return;
                }
                let Some(inertia) = &map.inertia else { return };
                let progress = (cx
                    .background_executor()
                    .now()
                    .duration_since(inertia.started)
                    .as_secs_f64()
                    / inertia.duration)
                    .min(1.);
                let eased = 1. - (1. - progress).powi(5);
                let (longitude, latitude) = unproject(
                    inertia.origin.0 + inertia.offset.0 * eased,
                    inertia.origin.1 + inertia.offset.1 * eased,
                    inertia.zoom,
                );
                map.camera = Camera {
                    longitude,
                    latitude,
                    zoom: inertia.zoom,
                };
                if progress >= 1. {
                    map.inertia = None;
                } else {
                    map.next_inertia_frame(w, cx);
                }
                cx.notify();
            });
        });
    }
    fn zoom_at(&mut self, position: Point<Pixels>, amount: i8, cx: &mut Context<Self>) {
        let Some(bounds) = self.viewport else {
            return;
        };
        self.stop_inertia();
        self.pinch = None;
        self.dragging = None;
        let zoom = (self.camera.zoom.round() + f64::from(amount)).clamp(1., 19.);
        let offset = (
            f64::from(position.x - bounds.center().x),
            f64::from(position.y - bounds.center().y),
        );
        let center = offline::project(
            self.camera.longitude,
            self.camera.latitude,
            self.camera.zoom,
        );
        let anchor = unproject(center.0 + offset.0, center.1 + offset.1, self.camera.zoom);
        let target = offline::project(anchor.0, anchor.1, zoom);
        let (longitude, latitude) = unproject(target.0 - offset.0, target.1 - offset.1, zoom);
        self.camera = Camera {
            longitude,
            latitude,
            zoom,
        };
        cx.notify();
    }
    fn finish_box(&mut self, cx: &mut Context<Self>) {
        let Some((start, end, camera, moved)) = self.box_zoom.take() else {
            return;
        };
        if !moved {
            return;
        }
        let Some(bounds) = self.viewport else {
            return;
        };
        let scale = (f64::from(bounds.size.width)
            / (f64::from(end.x - start.x).abs().max(0.000_001)))
        .min(f64::from(bounds.size.height) / (f64::from(end.y - start.y).abs().max(0.000_001)));
        let zoom = (camera.zoom + scale.log2()).floor().clamp(1., 19.);
        let (x, y) = offline::project(camera.longitude, camera.latitude, camera.zoom);
        let (longitude, latitude) = unproject(
            x + f64::from((start.x + end.x) / 2. - bounds.center().x),
            y + f64::from((start.y + end.y) / 2. - bounds.center().y),
            camera.zoom,
        );
        self.camera = Camera {
            longitude,
            latitude,
            zoom,
        };
        cx.notify();
    }
    fn end_tap(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.touch_moved {
            self.last_tap = None;
            self.tap_count = 0;
            return;
        }
        let now = cx.background_executor().now();
        self.tap_count = if self
            .last_tap
            .is_some_and(|last| now.duration_since(last) <= Duration::from_millis(200))
        {
            self.tap_count.saturating_add(1)
        } else {
            1
        };
        self.last_tap = Some(now);
        if self.tap_count == 2 {
            self.zoom_at(position, 1, cx);
        }
    }
    fn pinch(&mut self, event: &PinchEvent, w: &mut Window, cx: &mut Context<Self>) {
        let factor = 1. + f64::from(event.delta);
        let valid = event.delta.is_finite() && factor.is_finite() && factor > 0.;
        if event.phase == TouchPhase::Started {
            let Some(bounds) = self
                .viewport
                .filter(|bounds| bounds.contains(&event.position))
            else {
                return;
            };
            if !valid || w.default_prevented() {
                return;
            }
            let (x, y) = offline::project(
                self.camera.longitude,
                self.camera.latitude,
                self.camera.zoom,
            );
            self.stop_inertia();
            self.last_tap = None;
            self.tap_count = 0;
            self.pinch = Some(Pinch {
                anchor: unproject(
                    x + f64::from(event.position.x - bounds.center().x),
                    y + f64::from(event.position.y - bounds.center().y),
                    self.camera.zoom,
                ),
                clusters: clusters(self.points(), self.camera.zoom),
            });
            self.dragging = None;
        }
        let (Some(pinch), Some(bounds)) = (&self.pinch, self.viewport) else {
            return;
        };
        w.prevent_default();
        cx.stop_propagation();
        if valid && event.phase != TouchPhase::Cancelled {
            let zoom = self.camera.zoom + factor.log2();
            let world = 256. * 2_f64.powf(zoom);
            if zoom.is_finite() && world.is_finite() && world > 0. && world < f64::from(f32::MAX) {
                let (x, y) = offline::project(pinch.anchor.0, pinch.anchor.1, zoom);
                let (longitude, latitude) = unproject(
                    x - f64::from(event.position.x - bounds.center().x),
                    y - f64::from(event.position.y - bounds.center().y),
                    zoom,
                );
                if longitude.is_finite() && latitude.is_finite() {
                    self.camera = Camera {
                        longitude,
                        latitude,
                        zoom,
                    };
                }
            }
        }
        if matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.camera.zoom = self.camera.zoom.round().clamp(1., 19.);
            self.pinch = None;
            self.dragging = None;
        }
        cx.notify();
    }
    fn open_updates(&self, id: Uuid, title: String, cx: &mut Context<Self>) {
        let board = self.board;
        let _ = self.owner.update(cx, |_, cx| {
            cx.emit(OpenUpdates {
                board,
                item: id,
                title,
            })
        });
    }
    fn open_item(&self, id: Uuid, title: String, cx: &mut Context<Self>) {
        let board = self.board;
        let touch = self.presentation.is_touch();
        let _ = self.owner.update(cx, |_, cx| {
            if touch {
                cx.emit(OpenItem {
                    board,
                    item: id,
                    title,
                });
            } else {
                cx.emit(OpenLinkedItem {
                    board,
                    item: id,
                    title,
                });
            }
        });
    }
    fn activate_item_link(
        &self,
        id: Uuid,
        title: String,
        event: &gpui_kit::ClickEvent,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.modifiers();
        if modifiers.alt
            || matches!(event, gpui_kit::ClickEvent::Keyboard(event) if event.button != gpui_kit::KeyboardButton::Enter)
            || matches!(event, gpui_kit::ClickEvent::Mouse(event) if !matches!(event.up.button, MouseButton::Left | MouseButton::Middle))
            || matches!(event, gpui_kit::ClickEvent::Touch(event) if event.long_press)
        {
            return;
        }
        if modifiers.control
            || modifiers.platform
            || modifiers.shift
            || matches!(event, gpui_kit::ClickEvent::Mouse(event) if event.up.button == MouseButton::Middle)
        {
            let board = self.board;
            let _ = self.owner.update(cx, |_, cx| {
                cx.emit(OpenLinkedItemExternally { board, item: id });
            });
        } else {
            self.open_item(id, title, cx);
        }
    }
    fn retry_background(&mut self, cx: &mut Context<Self>) {
        match offline::Basemap::new() {
            Ok(map) => {
                self.basemap = Some(Rc::new(RefCell::new(map)));
                self.background_error = None;
            }
            Err(error) => self.background_error = Some(error),
        }
        cx.notify();
    }
    fn canvas(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let requested_height = self.canvas_height(w);
        let fullscreen = self.fullscreen_content.as_ref().map(Entity::entity_id);
        let owner = cx.weak_entity();
        let paint_owner = owner.clone();
        let controls_owner = owner.clone();
        let basemap = self.basemap.clone();
        let camera = self.camera;
        let (width, height) = self.dimensions();
        let (center_x, center_y) = offline::project(camera.longitude, camera.latitude, camera.zoom);
        let world = 256. * 2_f64.powf(camera.zoom);
        let focus_ring = cx.theme().ring;
        let colors = crate::theme::map_palette(cx);
        let mut surface = div()
            .id("board-map-canvas")
            .role(Role::Group)
            .aria_label("Location map. Use arrow keys to pan and plus or minus to zoom.")
            .test_support()
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(requested_height)
            .bg(cx.theme().muted)
            .when(self.box_zoom.is_some(), |surface| {
                surface.cursor(gpui_kit::CursorStyle::Crosshair)
            })
            .focus_visible(move |style| {
                style.shadow(vec![
                    gpui_kit::BoxShadow::new(px(0.), px(0.), focus_ring).spread_radius(px(2.)),
                ])
            })
            .on_prepaint(move |bounds, w, cx| {
                let _ = owner.update(cx, |map, cx| {
                    if map.fullscreen_content.as_ref().map(Entity::entity_id) != fullscreen {
                        return;
                    }
                    let resized = map.viewport.is_none_or(|old| old.size != bounds.size);
                    map.viewport = Some(bounds);
                    map.touch_controls.clear();
                    let fit = resized && map.fitted && !map.preserve_camera_on_resize;
                    if resized {
                        map.stop_inertia();
                        map.preserve_camera_on_resize = false;
                    }
                    if resized || (!map.fitted && !map.points().is_empty()) {
                        let owner = cx.weak_entity();
                        w.defer(cx, move |w, cx| {
                            let _ = owner.update(cx, |map, cx| {
                                if map.fullscreen_content.as_ref().map(Entity::entity_id)
                                    != fullscreen
                                    || map
                                        .viewport
                                        .is_none_or(|viewport| viewport.size != bounds.size)
                                {
                                    return;
                                }
                                if requested_height != map.canvas_height(w) {
                                    cx.notify();
                                    return;
                                }
                                if fit {
                                    map.fit_all(w, cx);
                                } else {
                                    map.fit_initial(requested_height, w, cx);
                                    if resized {
                                        cx.notify();
                                    }
                                }
                            });
                        });
                    }
                });
            })
            .on_pinch(cx.listener(|map, event: &PinchEvent, w, cx| {
                if !map.map_input_blocked() {
                    map.pinch(event, w, cx)
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|map, event: &MouseDownEvent, w, cx| {
                    if map.map_input_blocked() {
                        return;
                    }
                    map.focus.focus(w, cx);
                    map.stop_inertia();
                    map.pinch = None;
                    map.last_tap = None;
                    map.tap_count = 0;
                    if event.click_count == 2 {
                        map.zoom_at(
                            event.position,
                            if event.modifiers.shift { -1 } else { 1 },
                            cx,
                        );
                        w.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if event.modifiers.shift {
                        map.dragging = None;
                        map.box_zoom = Some((event.position, event.position, map.camera, false));
                        w.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    map.dragging = Some((event.position, map.camera));
                }),
            )
            .on_mouse_move(cx.listener(|map, event: &MouseMoveEvent, _, cx| {
                if let Some((_, end, _, moved)) = &mut map.box_zoom {
                    *end = event.position;
                    *moved = true;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if event.dragging()
                    && let Some((start, camera)) = map.dragging
                {
                    let (x, y) = offline::project(camera.longitude, camera.latitude, camera.zoom);
                    let (longitude, latitude) = unproject(
                        x - f64::from(event.position.x - start.x),
                        y - f64::from(event.position.y - start.y),
                        camera.zoom,
                    );
                    map.camera = Camera {
                        longitude,
                        latitude,
                        ..camera
                    };
                    map.record_drag_sample(event.position, None, cx);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|map, _, w, cx| {
                    if map.box_zoom.is_some() {
                        map.finish_box(cx);
                    } else if map.dragging.is_some() {
                        map.finish_drag(None, w, cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|map, _, w, cx| {
                    if map.box_zoom.is_some() {
                        map.finish_box(cx);
                    } else if map.dragging.is_some() {
                        map.finish_drag(None, w, cx);
                    }
                }),
            )
            .on_scroll(cx.listener(|map, event: &ScrollEvent, w, cx| {
                if map.map_input_blocked() {
                    return;
                }
                if event.source == ScrollSource::Touch && map.pinch.is_none() {
                    let delta = event.delta.pixel_delta(w.rem_size());
                    map.pan(-f64::from(delta.x), -f64::from(delta.y), cx);
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|map, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" && map.box_zoom.take().is_some() {
                    w.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform {
                    return;
                }
                let step = if modifiers.shift { 3 } else { 1 };
                let handled = match event.keystroke.key.as_str() {
                    "left" => {
                        map.pan(-80. * f64::from(step), 0., cx);
                        true
                    }
                    "right" => {
                        map.pan(80. * f64::from(step), 0., cx);
                        true
                    }
                    "up" => {
                        map.pan(0., -80. * f64::from(step), cx);
                        true
                    }
                    "down" => {
                        map.pan(0., 80. * f64::from(step), cx);
                        true
                    }
                    "+" | "=" => {
                        map.zoom(step, cx);
                        true
                    }
                    "-" | "_" => {
                        map.zoom(-step, cx);
                        true
                    }
                    _ => false,
                };
                if handled {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(
                canvas(
                    |bounds, w, _| w.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
                    move |bounds, hitbox, w, cx| {
                        let owner = paint_owner.clone();
                        w.on_mouse_event(move |event: &gpui_kit::TouchDragEvent, phase, w, cx| {
                            if !phase.bubble() {
                                return;
                            }
                            let _ = owner.update(cx, |map, cx| {
                                use gpui_kit::TouchPhase;
                                if event.phase == TouchPhase::Started {
                                    if map.map_input_blocked() {
                                        return;
                                    }
                                    map.stop_inertia();
                                    map.dragging = None;
                                    map.touch_moved = false;
                                    if w.default_prevented()
                                        || !hitbox.is_hovered(w)
                                        || map
                                            .touch_controls
                                            .iter()
                                            .any(|bounds| bounds.contains(&event.start_position))
                                    {
                                        map.last_tap = None;
                                        map.tap_count = 0;
                                        return;
                                    }
                                    map.dragging = Some((event.start_position, map.camera));
                                    map.drag_time = Some(DragTime::new(
                                        event.timestamp,
                                        cx.background_executor().now(),
                                    ));
                                    map.focus.focus(w, cx);
                                    w.prevent_default();
                                }
                                let Some((start, camera)) = map
                                    .dragging
                                    .filter(|(start, _)| *start == event.start_position)
                                else {
                                    return;
                                };
                                cx.stop_propagation();
                                if event.phase == TouchPhase::Moved {
                                    map.touch_moved |= (event.position.x - start.x).abs()
                                        + (event.position.y - start.y).abs()
                                        >= px(3.);
                                }
                                if map.touch_moved
                                    && matches!(event.phase, TouchPhase::Moved | TouchPhase::Ended)
                                {
                                    let (x, y) = offline::project(
                                        camera.longitude,
                                        camera.latitude,
                                        camera.zoom,
                                    );
                                    let (longitude, latitude) = unproject(
                                        x - f64::from(event.position.x - start.x),
                                        y - f64::from(event.position.y - start.y),
                                        camera.zoom,
                                    );
                                    map.camera = Camera {
                                        longitude,
                                        latitude,
                                        ..camera
                                    };
                                    if event.phase == TouchPhase::Moved {
                                        map.record_drag_sample(event.position, event.timestamp, cx);
                                    }
                                    cx.notify();
                                }
                                if event.phase == TouchPhase::Ended {
                                    map.end_tap(event.position, cx);
                                    map.finish_drag(event.timestamp, w, cx);
                                } else if event.phase == TouchPhase::Cancelled {
                                    map.dragging = None;
                                    map.drag_samples.clear();
                                    map.last_tap = None;
                                    map.tap_count = 0;
                                }
                            });
                        });
                        if let Some(basemap) = &basemap
                            && let Err(error) = basemap.borrow_mut().paint(
                                bounds,
                                camera.longitude,
                                camera.latitude,
                                camera.zoom,
                                w,
                                cx,
                            )
                        {
                            let owner = paint_owner.clone();
                            w.defer(cx, move |_, cx| {
                                let _ = owner.update(cx, |map, cx| {
                                    if map.background_error.as_ref() != Some(&error) {
                                        map.background_error = Some(error);
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        let clusters = self.pinch.as_ref().map_or_else(
            || clusters(self.points(), camera.zoom),
            |pinch| pinch.clusters.clone(),
        );
        for cluster in clusters {
            let (x, y) = offline::project(cluster.longitude, cluster.latitude, camera.zoom);
            let screen_x = (x - center_x + world / 2.).rem_euclid(world) - world / 2. + width / 2.;
            let screen_y = y - center_y + height / 2.;
            if !(-24. ..width + 24.).contains(&screen_x)
                || !(-24. ..height + 24.).contains(&screen_y)
            {
                continue;
            }
            let count = cluster.ids.len();
            let ids = cluster.ids;
            let selected = ids.iter().any(|id| self.selected.contains(id));
            // Pins and cluster disks use the product's physical map geometry.
            let diameter = px(if count > 1 { 36. } else { 24. });
            let color = if count > 1 {
                colors.cluster
            } else {
                colors.pin
            };
            let control = controls_owner.clone();
            surface = surface.child(
                Button::new(key(format!("map-pin-{}", ids[0])))
                    .child(if count > 1 {
                        div()
                            .text_size(px(12.))
                            .font_bold()
                            .child(count.to_string())
                            .into_any_element()
                    } else {
                        div()
                            .size(px(6.))
                            .flex_none()
                            .rounded(px(3.))
                            .bg(colors.pin_foreground)
                            .into_any_element()
                    })
                    .accessibility_label(cluster.label.clone())
                    .tooltip(cluster.label)
                    .small()
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(color)
                            .foreground(colors.pin_foreground)
                            .hover(color)
                            .active(color)
                            .shadow(true),
                    )
                    .bg(color)
                    .text_color(colors.pin_foreground)
                    .border_2()
                    .border_color(colors.pin_border)
                    .rounded(diameter / 2.)
                    .size(diameter)
                    .min_w(diameter)
                    .p_0()
                    .selected(selected)
                    .absolute()
                    .left(px(screen_x as f32) - diameter / 2.)
                    .top(px(screen_y as f32) - diameter / 2.)
                    .on_prepaint(move |bounds, _, cx| {
                        let _ = control.update(cx, |map, _| map.touch_controls.push(bounds));
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |map, _, w, cx| {
                        cx.stop_propagation();
                        map.select(ids.clone(), w, cx);
                    })),
            );
        }
        if let Some((start, end, _, true)) = self.box_zoom
            && let Some(bounds) = self.viewport
        {
            surface = surface.child(
                div()
                    .id("map-box-zoom")
                    .test_support()
                    .absolute()
                    .left(start.x.min(end.x) - bounds.left())
                    .top(start.y.min(end.y) - bounds.top())
                    .w((end.x - start.x).abs())
                    .h((end.y - start.y).abs())
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, w, _| {
                                w.paint_quad(gpui_kit::fill(bounds, colors.box_fill));
                                let width = (f64::from(bounds.size.width) - 2.).max(0.);
                                let height = (f64::from(bounds.size.height) - 2.).max(0.);
                                let perimeter = 2. * (width + height);
                                let mut offset = 0.;
                                loop {
                                    let (x, y) = if offset <= width {
                                        (offset, 0.)
                                    } else if offset <= width + height {
                                        (width, offset - width)
                                    } else if offset <= 2. * width + height {
                                        (2. * width + height - offset, height)
                                    } else {
                                        (0., perimeter - offset)
                                    };
                                    w.paint_quad(gpui_kit::quad(
                                        Bounds::new(
                                            bounds.origin
                                                + gpui_kit::point(px(x as f32), px(y as f32)),
                                            gpui_kit::size(px(2.), px(2.)),
                                        ),
                                        px(1.),
                                        colors.box_border,
                                        px(0.),
                                        gpui_kit::transparent_black(),
                                        gpui_kit::BorderStyle::Solid,
                                    ));
                                    offset += 4.;
                                    if offset >= perimeter {
                                        break;
                                    }
                                }
                            },
                        )
                        .absolute()
                        .inset_0()
                        .size_full(),
                    ),
            );
        }
        let zoom_controls = controls_owner.clone();
        let attribution = controls_owner;
        surface
            .child(
                div()
                    .absolute()
                    .top_2()
                    .left_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_prepaint(move |bounds, _, cx| {
                        let _ = zoom_controls.update(cx, |map, _| map.touch_controls.push(bounds));
                    })
                    .child(
                        Button::new("map-zoom-in")
                            .label("+")
                            .accessibility_label("Zoom in")
                            .tooltip("Zoom in")
                            .disabled(camera.zoom >= 19.)
                            .on_click(cx.listener(|map, event: &gpui_kit::ClickEvent, _, cx| {
                                map.zoom(if event.modifiers().shift { 3 } else { 1 }, cx)
                            })),
                    )
                    .child(
                        Button::new("map-zoom-out")
                            .label("−")
                            .accessibility_label("Zoom out")
                            .tooltip("Zoom out")
                            .disabled(camera.zoom <= 1.)
                            .on_click(cx.listener(|map, event: &gpui_kit::ClickEvent, _, cx| {
                                map.zoom(if event.modifiers().shift { -3 } else { -1 }, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .px_1()
                    .bg(cx.theme().background)
                    .text_xs()
                    .flex()
                    .items_center()
                    .gap_1()
                    .on_prepaint(move |bounds, _, cx| {
                        let _ = attribution.update(cx, |map, _| map.touch_controls.push(bounds));
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child("©")
                    .child(
                        Link::new("map-osm-attribution")
                            .href("https://www.openstreetmap.org/copyright")
                            .accessibility_label("OpenStreetMap contributors")
                            .open_with(|url, _, _, cx| cx.open_url(url))
                            .text_color(cx.theme().link)
                            .text_decoration_1()
                            .cursor_pointer()
                            .border_1()
                            .border_color(cx.theme().border.opacity(0.))
                            .focus_visible(|style| style.border_color(cx.theme().ring))
                            .child("OpenStreetMap contributors"),
                    )
                    .child("· Protomaps")
                    .when(width >= 440., |credit| credit.child("· Natural Earth")),
            )
            .into_any_element()
    }
    fn details(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.rows();
        let last_page = self.last_page();
        let page = self.page.min(last_page);
        let padding = rems(if w.viewport_size().width <= px(600.) {
            0.3125
        } else {
            0.4375
        });
        let mut details = div().flex().flex_col().gap_2().min_w_0().w_full().child(
            Button::new("map-location-details")
                .icon(if self.details_open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .label(format!("Location details ({})", rows.len()))
                .aria_expanded(self.details_open)
                .ghost()
                .h_auto()
                .px_0()
                .py(rems(0.375))
                .self_start()
                .on_click(cx.listener(|map, _, _, cx| {
                    map.details_open = !map.details_open;
                    cx.notify();
                })),
        );
        if !self.details_open {
            return details.into_any_element();
        }
        if last_page > 0 {
            details = details.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .child(
                        map_button("map-details-previous", "Previous")
                            .disabled(page == 0)
                            .on_click(cx.listener(|map, _, _, cx| {
                                map.page = map.page.min(map.last_page()).saturating_sub(1);
                                map.details_scroll.set_offset(Default::default());
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("map-details-page")
                            .test_support()
                            .aria_label(format!("Page {} of {}", page + 1, last_page + 1))
                            .child(format!("Page {} of {}", page + 1, last_page + 1)),
                    )
                    .child(
                        map_button("map-details-next", "Next")
                            .disabled(page == last_page)
                            .on_click(cx.listener(|map, _, _, cx| {
                                map.page = (map.page.min(map.last_page()) + 1).min(map.last_page());
                                map.details_scroll.set_offset(Default::default());
                                cx.notify();
                            })),
                    ),
            );
        }
        let font_size = w.rem_size() * 0.75;
        let style = w.text_style();
        let measure = |text: &str| {
            text.lines()
                .map(|line| {
                    w.text_system()
                        .shape_line(
                            line.to_owned().into(),
                            font_size,
                            &[style.to_run(line.len())],
                            None,
                        )
                        .width
                })
                .fold(px(0.), |width, line| width.max(line))
                + padding.to_pixels(w.rem_size()) * 2.
        };
        let mut widths = [measure("Item"), measure("Location"), measure("Coordinates")];
        for row in rows.iter().skip(page * DETAIL_PAGE).take(DETAIL_PAGE) {
            widths[0] = widths[0].max(measure(&row.name));
            widths[1] = widths[1].max(measure(&row.address));
            widths[2] = widths[2].max(measure(&format!("{}, {}", row.latitude, row.longitude)));
        }
        for width in &mut widths {
            *width = (*width).min(w.rem_size() * 13.75);
        }
        let cell = |id: String, role, text: String, column: usize| {
            div()
                .id(key(id))
                .role(role)
                .test_support()
                .flex_auto()
                .flex_basis(widths[column])
                .min_w_0()
                .max_w(rems(13.75))
                .p(padding)
                .whitespace_normal()
                .child(text)
        };
        let mut table = div()
            .id("map-details-table")
            .role(Role::Table)
            .test_support()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .text_xs()
            .child(
                div()
                    .id("map-details-header")
                    .role(Role::Row)
                    .flex()
                    .items_start()
                    .font_bold()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(cell(
                        "map-details-item-heading".into(),
                        Role::ColumnHeader,
                        "Item".into(),
                        0,
                    ))
                    .child(cell(
                        "map-details-location-heading".into(),
                        Role::ColumnHeader,
                        "Location".into(),
                        1,
                    ))
                    .child(cell(
                        "map-details-coordinates-heading".into(),
                        Role::ColumnHeader,
                        "Coordinates".into(),
                        2,
                    ))
                    .child(
                        div()
                            .id("map-details-map-heading")
                            .role(Role::ColumnHeader)
                            .w(rems(6.5))
                            .min_w(rems(5.625))
                            .flex_none()
                            .p(padding)
                            .child("Map"),
                    ),
            );
        for point in rows.into_iter().skip(page * DETAIL_PAGE).take(DETAIL_PAGE) {
            let (id, title) = (point.id, point.name.clone());
            table = table.child(
                div()
                    .id(key(format!("map-location-{id}")))
                    .role(Role::Row)
                    .test_support()
                    .flex()
                    .items_start()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .id(key(format!("map-item-{id}")))
                            .role(Role::Cell)
                            .test_support()
                            .flex_auto()
                            .flex_basis(widths[0])
                            .min_w_0()
                            .max_w(rems(13.75))
                            .p(padding)
                            .child(
                                Link::new(key(format!("map-item-link-{id}")))
                                    .href(format!(
                                        "{}/pulses/{id}",
                                        crate::workspace::BoardDestination::board(self.board)
                                            .web_path()
                                    ))
                                    .min_w_0()
                                    .w_full()
                                    .text_color(cx.theme().link)
                                    .hover(|style| style.text_decoration_1())
                                    .focus_visible(|style| style.text_decoration_1())
                                    .accessibility_label(title.clone())
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_xs()
                                            .text_left()
                                            .child(title.clone()),
                                    )
                                    .open_with({
                                        let owner = cx.weak_entity();
                                        let title = title.clone();
                                        move |_, event, _, cx| {
                                            cx.stop_propagation();
                                            let _ = owner.update(cx, |map, cx| {
                                                map.activate_item_link(id, title.clone(), event, cx)
                                            });
                                        }
                                    })
                                    .on_aux_click(cx.listener(move |map, event, _, cx| {
                                        cx.stop_propagation();
                                        map.activate_item_link(id, title.clone(), event, cx)
                                    })),
                            ),
                    )
                    .child(cell(
                        format!("map-address-{id}"),
                        Role::Cell,
                        point.address.clone(),
                        1,
                    ))
                    .child(cell(
                        format!("map-coordinates-{id}"),
                        Role::Cell,
                        format!("{}, {}", point.latitude, point.longitude),
                        2,
                    ))
                    .child(
                        div()
                            .id(key(format!("map-show-cell-{id}")))
                            .role(Role::Cell)
                            .w(rems(6.5))
                            .min_w(rems(5.625))
                            .flex_none()
                            .p(padding)
                            .child(
                                map_button(key(format!("map-show-{id}")), "Show marker")
                                    .accessibility_label(format!("Show marker for {}", point.name))
                                    .on_click(
                                        cx.listener(move |map, _, w, cx| {
                                            map.show_marker(id, w, cx)
                                        }),
                                    ),
                            ),
                    ),
            );
        }
        details
            .child(
                div()
                    .id("map-detail-scroll")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .max_h(rems(21.25))
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .track_scroll(&self.details_scroll)
                    .child(table),
            )
            .into_any_element()
    }
    fn open_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_section(Section::Layout, w, cx);
    }
    pub(super) fn open_section(
        &mut self,
        section: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_table() && self.table_header_sort {
            self.table_header_sort = false;
            self.persist_draft(w, cx);
        }
        if self.is_charts() && self.charts.preview_suspended && self.draft.is_some() {
            self.charts.preview_suspended = false;
            self.read(Duration::from_millis(200), w, cx);
        }
        if let Some(settings) = &self.settings {
            let snapshot = self.settings_snapshot();
            let touch = self.presentation.is_touch();
            settings.update(cx, |settings, cx| {
                settings.prepare_section(section, touch, &snapshot);
                cx.notify();
            });
            let settings = settings.downgrade();
            w.defer(cx, move |w, cx| {
                let _ = settings.update(cx, |settings, cx| {
                    settings.sync_editors(w, cx);
                    settings.refresh_facets(w, cx);
                });
            });
            cx.notify();
            return;
        }
        if self.settings.is_some() || self.draft_loading {
            return;
        }
        let owner = cx.entity();
        let writable = self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).read.is_editable());
        let initial = self.draft.clone().unwrap_or_else(|| MapDraft {
            revision: self.view.revision,
            settings: self.settings_snapshot(),
        });
        let dirty = self.draft.is_some();
        if dirty && writable && self.draft.is_none() {
            self.draft = Some(initial.clone());
            self.persist_draft(w, cx);
        }
        let settings = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            MapSettings::new(
                owner.downgrade(),
                self.view.clone(),
                initial,
                dirty,
                self.columns.clone(),
                writable,
                section,
                w,
                cx,
            )
        });
        self.settings = Some(settings.clone());
        let refresh = settings.downgrade();
        w.defer(cx, move |w, cx| {
            let _ = refresh.update(cx, |settings, cx| {
                settings.sync_editors(w, cx);
                settings.refresh_columns(w, cx);
                settings.refresh_facets(w, cx);
            });
        });
        if !self.presentation.is_touch() {
            cx.notify();
            return;
        }
        let focus = settings.read(cx).native_focus.clone();
        focus.focus(w, cx);
        cx.notify();
    }

    fn open_fullscreen(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.expanded {
            self.finish_fullscreen(cx);
            if !self.presentation.is_touch() {
                w.close_dialog(cx);
            } else {
                self.focus.focus(w, cx);
            }
            return;
        }
        self.stop_inertia();
        self.pinch = None;
        self.dragging = None;
        self.normal_map = Some(NormalMap {
            camera: self.camera,
            selected: self.selected.clone(),
            details_open: self.details_open,
            page: self.page,
            scroll: self.details_scroll.offset(),
            fitted: self.fitted,
        });
        self.expanded = true;
        self.camera = Camera::default();
        self.selected.clear();
        self.details_open = false;
        self.page = 0;
        self.details_scroll.set_offset(Default::default());
        self.fitted = false;
        self.viewport = None;
        self.preserve_camera_on_resize = false;
        let owner = cx.entity();
        let content = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            FullscreenMap {
                owner: owner.downgrade(),
            }
        });
        self.fullscreen_content = Some(content.clone());
        if self.presentation.is_touch() {
            self.fullscreen_focus.focus(w, cx);
            cx.notify();
            return;
        }
        let owner = owner.downgrade();
        let title = self.view.name.clone();
        w.open_dialog(cx, move |dialog, w, cx| {
            let owner = owner.clone();
            dialog
                .font_family(map_font(cx))
                .title(title.clone())
                .width((w.viewport_size().width - px(48.)).max(px(0.)))
                .h((w.viewport_size().height - px(48.)).max(px(0.)))
                .margin_top(px(24.))
                .p_6()
                .child(content.clone())
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |map, cx| map.finish_fullscreen(cx));
                })
        });
        cx.notify();
    }

    pub(super) fn prepare_navigation_back(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(map) = self.active_chart_map(cx) {
            return map.update(cx, |map, cx| map.prepare_navigation_back(cx));
        }
        if self.presentation.is_touch() && self.expanded && self.settings.is_none() {
            self.finish_fullscreen(cx);
            true
        } else {
            false
        }
    }

    pub(super) fn dismiss_overlay(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_form() && self.dismiss_form_date_picker(w, cx) {
            return true;
        }
        if self.is_charts() && self.settings.is_none() && self.dismiss_charts_overlay(w, cx) {
            return true;
        }
        if self.calendar.month_popup {
            if self.presentation.is_touch() {
                return self.dismiss_calendar_month_picker(w, cx);
            }
            self.calendar.month_popup = false;
            cx.notify();
            return true;
        }
        if !self.presentation.is_touch() {
            return false;
        }
        if let Some(settings) = &self.settings {
            let settings = settings.read(cx);
            if settings.saving {
                return true;
            }
            let focus = settings.return_focus.clone();
            if self.finish_settings(w, cx)
                && let Some(focus) = focus
            {
                focus.focus(w, cx);
            }
            return true;
        }
        if self.expanded {
            self.finish_fullscreen(cx);
            self.focus.focus(w, cx);
            return true;
        }
        false
    }

    fn finish_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.settings.take().is_none() {
            return false;
        }
        if self.draft.is_some() {
            self.persist_draft(w, cx);
            self.reload(w, cx);
        }
        cx.notify();
        true
    }

    fn finish_fullscreen(&mut self, cx: &mut Context<Self>) {
        if !self.expanded {
            return;
        }
        self.stop_inertia();
        self.pinch = None;
        self.dragging = None;
        self.expanded = false;
        self.fullscreen_content = None;
        if let Some(normal) = self.normal_map.take() {
            self.camera = normal.camera;
            self.selected = normal.selected;
            self.details_open = normal.details_open;
            self.page = normal.page;
            self.details_scroll.set_offset(normal.scroll);
            self.fitted = normal.fitted;
        }
        self.viewport = None;
        self.preserve_camera_on_resize = true;
        cx.notify();
    }

    fn settings_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        self.settings_trigger_blocked(false, cx)
    }
    fn settings_trigger_blocked(&self, blocked: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .children(
                Section::ALL
                    .into_iter()
                    .filter(|section| {
                        if self.is_charts() {
                            return matches!(section, Section::Person | Section::Filters);
                        }
                        if self.is_table() {
                            return *section != Section::Layout;
                        }
                        self.presentation.is_touch()
                            || self.is_kanban()
                            || self.is_date_view()
                            || matches!(
                                section,
                                Section::Person | Section::Filters | Section::Layout
                            )
                    })
                    .map(|section| self.section_trigger(section, blocked, cx)),
            )
            .into_any_element()
    }
    fn section_trigger(
        &self,
        section: Section,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        fn has_me(filters: &[ViewFilter], group: Option<&ViewFilterGroup>) -> bool {
            filters.iter().any(|f| f.current_user)
                || group.is_some_and(|g| {
                    has_me(&g.filters, None) || g.groups.iter().any(|g| has_me(&[], Some(g)))
                })
        }
        let settings = self.effective_settings();
        let count = settings::filter_count(settings);
        let active = match section {
            Section::Person => has_me(&settings.filters, settings.filter_group.as_ref()),
            Section::Filters => count > 0,
            _ => false,
        };
        let button = Button::new(format!("map-toolbar-{}", section.key()))
            .label(if section == Section::Filters && count > 0 {
                format!("Filter / {count}")
            } else if (self.is_kanban() || self.is_date_view() || self.is_table())
                && !self.presentation.is_touch()
                && section == Section::Columns
            {
                "Hide".into()
            } else {
                section.label().into()
            })
            .ghost()
            .small()
            .selected(active)
            .when(!self.presentation.is_touch(), |button| {
                button.icon(match section {
                    Section::Person => IconName::User,
                    Section::Filters => IconName::ListFilter,
                    _ => IconName::Settings2,
                })
            })
            .disabled(blocked || self.expanded || self.draft_loading || self.table_save.is_some());
        if self.presentation.is_touch() {
            return button
                .on_click(cx.listener(move |map, _, w, cx| map.open_section(section, w, cx)))
                .into_any_element();
        }
        let owner = cx.weak_entity();
        let saving = self
            .settings
            .as_ref()
            .is_some_and(|settings| settings.read(cx).saving);
        let opened = self
            .settings
            .as_ref()
            .is_some_and(|s| s.read(cx).section == section);
        Popover::new(format!("map-{}-popover", section.key()))
            .appearance(false)
            .open(opened)
            .overlay_closable(!saving)
            .trigger(button)
            .on_open_change(move |open, w, cx| {
                let Some(owner) = owner.upgrade() else {
                    return;
                };
                if *open {
                    owner.update(cx, |map, cx| map.open_section(section, w, cx));
                } else if let Some(settings) = owner.read(cx).settings.clone() {
                    if settings.read(cx).section != section {
                        return;
                    }
                    if settings.read(cx).saving {
                        owner.update(cx, |_, cx| cx.notify());
                    } else {
                        settings.update(cx, |settings, cx| settings.close(w, cx));
                    }
                }
            })
            .when_some(
                self.settings.clone().filter(|_| opened),
                |popover, settings| {
                    popover.content(move |_, w, cx| {
                        let close = settings.clone();
                        let saving = settings.read(cx).saving;
                        div()
                            .id("map-settings-content")
                            .role(Role::Dialog)
                            .aria_label("View settings")
                            .test_support()
                            .bg(cx.theme().popover)
                            .text_color(cx.theme().popover_foreground)
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded_lg()
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .w(rems(
                                if matches!(section, Section::Columns | Section::Groups) {
                                    29.375
                                } else {
                                    50.
                                },
                            ))
                            .max_w(w.viewport_size().width - w.rem_size())
                            .max_h(
                                (w.viewport_size().height - w.rem_size() * 8.)
                                    .max(w.rem_size() * 8.),
                            )
                            .overflow_y_scroll()
                            .relative()
                            .child(
                                Button::new("close")
                                    .icon(IconName::Close)
                                    .accessibility_label("Close View settings")
                                    .ghost()
                                    .disabled(saving)
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .on_click(move |_, w, cx| {
                                        close.update(cx, |settings, cx| settings.close(w, cx))
                                    }),
                            )
                            .child(settings.clone())
                    })
                },
            )
            .into_any_element()
    }
}

impl ViewScreen {
    fn render_content(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.is_form() {
            return self.render_form(w, cx);
        }
        if self.embedded_map {
            return self.render_map_viewport(w, cx);
        }
        if self.is_charts() {
            return self.render_charts(w, cx);
        }
        if self.is_date_view() {
            return self.render_calendar(w, cx);
        }
        if self.is_kanban() {
            return self.render_kanban(w, cx);
        }
        let colors = crate::theme::map_palette(cx);
        let saved_issues = saved_map_setup_issues(self.view.settings.as_ref());
        let updated = if self.loading {
            "Loading charts…".to_owned()
        } else {
            self.report
                .as_ref()
                .filter(|report| !report.evaluated_at.is_empty())
                .map_or_else(String::new, |report| {
                    let mut presentation = boardcraft_client::UserPresentation::default();
                    if let Some((_, _, format)) = self.binding.local_clock() {
                        presentation.time_format = format;
                    }
                    format!(
                        "Updated {} · {}",
                        super::hour_caption(&report.evaluated_at, &presentation),
                        report.time_zone
                    )
                })
        };
        let widget_menu = {
            let owner = cx.weak_entity();
            Button::new("map-widget-menu")
                .icon(IconName::Ellipsis)
                .accessibility_label(format!("Widget menu for {}", self.view.name))
                .ghost()
                .small()
                .w(rems(1.75))
                .h(rems(1.625))
                .dropdown_menu(move |menu, _, _| {
                    let owner = owner.clone();
                    menu.item(PopupMenuItem::new("Full screen").on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |map, cx| map.open_fullscreen(w, cx));
                    }))
                })
                .into_any_element()
        };
        let measured = cx.weak_entity();
        let normal = !self.expanded;
        let mut body = div()
            .id("board-map-view")
            .test_support()
            .on_prepaint(move |bounds, _, cx| {
                let _ = measured.update(cx, |map, _| {
                    if normal && !map.expanded {
                        map.normal_height = bounds.size.height;
                    }
                });
            })
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .line_height(gpui_kit::relative(1.2))
            .gap_0()
            .when(!self.expanded, |body| body.pb(rems(2.5)))
            .when(
                !self.expanded
                    && !self.presentation.is_touch()
                    && (self.draft.is_some()
                        || !self.current_search().trim().is_empty()
                        || settings::filter_count(self.effective_settings()) > 0),
                |body| {
                    let matched = self.report.as_ref().map_or_else(
                        || "Loading charts…".to_owned(),
                        |report| format!("{} matching items", report.matched_items),
                    );
                    body.child(
                        div()
                            .id("map-view-match-summary")
                            .role(Role::Status)
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .child(matched)
                            .when(self.draft.is_some(), |summary| {
                                summary
                                    .child("Unsaved view settings")
                                    .child(
                                        Button::new("map-review-draft")
                                            .label("Review & save")
                                            .ghost()
                                            .on_click(cx.listener(|map, _, w, cx| {
                                                map.open_section(Section::Filters, w, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("map-reset-draft")
                                            .label("Reset")
                                            .ghost()
                                            .on_click(cx.listener(|map, _, w, cx| {
                                                map.discard_draft(w, cx)
                                            })),
                                    )
                            }),
                    )
                },
            )
            .when(!self.expanded && !saved_issues.is_empty(), |body| {
                body.child(
                    div()
                        .id("map-saved-view-issues")
                        .role(Role::Status)
                        .test_support()
                        .px_3()
                        .py_2()
                        .mb(rems(0.625))
                        .border_l(px(3.))
                        .border_color(colors.notice_border)
                        .bg(colors.notice_background)
                        .text_color(cx.theme().muted_foreground)
                        .text_size(rems(0.8125))
                        .children(saved_issues.iter().rev().enumerate().map(|(index, issue)| {
                            div()
                                .id(key(format!("map-saved-view-issue-{index}")))
                                .test_support()
                                .py(rems(0.125))
                                .aria_label(issue.clone())
                                .child(issue.clone())
                        })),
                )
            })
            .when(!self.expanded, |body| {
                body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .mb(rems(0.875))
                        .child(
                            div()
                                .id("map-loading-status")
                                .role(Role::Status)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .test_support()
                                .aria_label(updated.clone())
                                .child(updated),
                        )
                        .child(
                            Button::new("map-settings")
                                .label("Map settings")
                                .ghost()
                                .border_0()
                                .h_auto()
                                .line_height(gpui_kit::relative(1.2))
                                .px(rems(0.375))
                                .py(rems(0.0625))
                                .disabled(self.expanded || self.draft_loading)
                                .on_click(cx.listener(|map, _, w, cx| map.open_settings(w, cx))),
                        ),
                )
            });
        let mut card = div()
            .id("map-widget-card")
            .test_support()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .when(!self.expanded, |card| {
                card.border_1()
                    .border_color(cx.theme().border)
                    .rounded_lg()
                    .bg(cx.theme().background)
                    .pt_4()
                    .px(rems(1.125))
                    .pb(rems(0.625))
                    .min_h(rems(28.75))
            })
            .when(!self.expanded, |card| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .when(!self.expanded, |row| row.mb(rems(0.375)))
                        .when(self.expanded, |row| row.justify_end())
                        .when(!self.expanded, |row| {
                            row.child(
                                div()
                                    .text_size(rems(1.0625))
                                    .font_medium()
                                    .child(self.view.name.clone()),
                            )
                        })
                        .child(widget_menu),
                )
            });
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("map-read-error")
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
                    .child(
                        Button::new("map-retry")
                            .label("Retry charts")
                            .disabled(self.loading)
                            .on_click(cx.listener(|map, _, w, cx| map.reload(w, cx))),
                    ),
            );
        }
        if let Some(error) = &self.draft_error {
            body = body.child(
                div()
                    .id("map-draft-error")
                    .role(Role::Status)
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if !self.expanded
            && let Some(note) = self.configuration_note().filter(|note| !note.is_empty())
        {
            body = body.child(
                div()
                    .id("map-view-configuration-note")
                    .role(Role::Status)
                    .test_support()
                    .px_3()
                    .py_2()
                    .mb(rems(0.625))
                    .border_l(px(3.))
                    .border_color(colors.notice_border)
                    .bg(colors.notice_background)
                    .text_color(cx.theme().muted_foreground)
                    .text_size(rems(0.8125))
                    .child(div().py(rems(0.125)).child(note)),
            );
        }
        if let Some(report) = &self.report
            && !report.issues.is_empty()
        {
            let writable = self
                .owner
                .upgrade()
                .is_some_and(|owner| owner.read(cx).read.is_editable());
            card = card.child(
                div()
                    .id("map-widget-issues")
                    .role(Role::Status)
                    .test_support()
                    .flex()
                    .flex_col()
                    .items_start()
                    .px_3()
                    .py_2()
                    // The card contributes 8px of the 10px gap
                    // below the issue.
                    .mb(rems(0.125))
                    .rounded(rems(0.25))
                    .bg(colors.notice_background)
                    .text_xs()
                    .children(report.issues.iter().enumerate().map(|(index, issue)| {
                        div()
                            .id(key(format!("map-issue-{index}")))
                            .test_support()
                            .py(rems(0.1875))
                            .child(issue.clone())
                    }))
                    .when(writable && !self.expanded, |issues| {
                        issues.child(
                            map_button("map-open-settings", "Open settings")
                                .link()
                                .text_color(cx.theme().foreground)
                                .px_0()
                                .py(rems(0.1875))
                                .on_click(cx.listener(|map, _, w, cx| map.open_settings(w, cx))),
                        )
                    }),
            );
        }
        if self.report.is_some() {
            card = card.child(self.render_map_viewport(w, cx));
        }
        if let Some(report) = &self.report {
            let matching = format!("{} matching items", report.matched_items);
            let plotted = format!("{} locations plotted", report.points.len());
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .mt(rems(0.125))
                    .mb_1()
                    .text_size(rems(0.6875))
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .id("map-matching-items")
                            .test_support()
                            .aria_label(matching.clone())
                            .child(matching),
                    )
                    .child(
                        div()
                            .id("map-plotted-locations")
                            .test_support()
                            .aria_label(plotted.clone())
                            .child(plotted),
                    ),
            );
        }
        if self.report.is_none() && (self.expanded || (!self.loading && self.error.is_none())) {
            let message = if self.loading {
                "Loading chart…"
            } else {
                "Chart data is unavailable."
            };
            card = card.child(
                div()
                    .id("map-widget-unavailable")
                    .test_support()
                    .role(Role::Status)
                    .text_xs()
                    .py_3()
                    .aria_label(message)
                    .child(message),
            );
        }
        body = body.child(card);
        if self.report.is_some() && !self.expanded {
            body = body.child(
                Button::new("map-calculation-policy-toggle")
                    .accessibility_label("How these charts calculate results")
                    .child(div().text_xs().child("How these charts calculate results"))
                    .ghost()
                    .h_auto()
                    .p_0()
                    .mt(rems(1.125))
                    .self_start()
                    .aria_expanded(self.policy_open)
                    .on_click(cx.listener(|map, _, _, cx| {
                        map.policy_open = !map.policy_open;
                        cx.notify();
                    })),
            );
            if self.policy_open {
                body = body.child(
                    div()
                        .id("map-calculation-policy")
                        .test_support()
                        .text_xs()
                        .max_w(rems(53.125))
                        .line_height(gpui_kit::relative(1.5))
                        .aria_label(CALCULATION_POLICY)
                        .child(CALCULATION_POLICY),
                );
            }
        }
        body.into_any_element()
    }
}

impl ViewScreen {
    fn native_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = self.settings.clone()?;
        let bounds = self.content_bounds?;
        let (busy, focus) = {
            let settings = settings.read(cx);
            (settings.saving, settings.native_focus.clone())
        };
        let closed = settings.downgrade();
        let close = settings.downgrade();
        let header = gpui_kit::component::dialog::DialogHeader::new()
            .flex_row()
            .flex_none()
            .items_center()
            .justify_between()
            .min_h(rems(3.))
            .pl_4()
            .pr_3()
            .pb_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .gap_2()
            .child(
                gpui_kit::component::dialog::DialogTitle::new()
                    .text_lg()
                    .child("Filters"),
            )
            .child(
                Button::new("close")
                    .icon(IconName::Close)
                    .accessibility_label("Close Filters")
                    .ghost()
                    .size(rems(2.75))
                    .disabled(busy)
                    .on_click(move |_, w, cx| {
                        let _ = close.update(cx, |settings, cx| settings.close(w, cx));
                    }),
            );
        let panel = div()
            .id("map-native-settings-sheet")
            .test_support()
            .flex()
            .flex_col()
            .overflow_hidden()
            .absolute()
            .inset(px(8.))
            .pt_3()
            .rounded(rems(1.25))
            .bg(cx.theme().background)
            .shadow_lg()
            .child(header)
            .child(
                gpui_kit::component::dialog::DialogContent::new()
                    .min_h_0()
                    .overflow_hidden()
                    .child(settings.clone()),
            )
            .child(MapSettings::native_footer(&settings, cx));
        Some(
            gpui_kit::base::Dialog::new(cx)
                .open(true)
                .layer(1, true)
                .focus_handle(focus)
                .accessibility_label("Filters")
                .close_on_escape(true)
                .on_cancel(move |_, _, _| !busy)
                .close_on_backdrop_press(false)
                .on_ok(|_, _, _| false)
                .on_open_change(move |shown, _, w, cx| {
                    if !shown {
                        let _ = closed.update(cx, |settings, cx| settings.close(w, cx));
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
}
impl ViewScreen {
    fn native_fullscreen(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.expanded {
            return None;
        }
        let content = self.fullscreen_content.clone()?;
        let bounds = self.content_bounds?;
        let close = cx.weak_entity();
        let dismissed = cx.weak_entity();
        let header = gpui_kit::component::dialog::DialogHeader::new()
            .flex_row()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .px(rems(1.375))
            .py_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .font_semibold()
                    .text_lg()
                    .child(self.view.name.clone()),
            )
            .child(
                Button::new("map-fullscreen-close")
                    .icon(IconName::Close)
                    .accessibility_label(format!("Close {}", self.view.name))
                    .ghost()
                    .size(rems(2.))
                    .on_click(move |_, w, cx| {
                        let _ = close.update(cx, |map, cx| {
                            map.finish_fullscreen(cx);
                            map.focus.focus(w, cx);
                        });
                    }),
            );
        let panel = div()
            .id("map-native-fullscreen-sheet")
            .test_support()
            .flex()
            .flex_col()
            .overflow_hidden()
            .absolute()
            .inset(px(8.))
            .rounded(rems(0.75))
            .bg(cx.theme().background)
            .shadow_lg()
            .child(header)
            .child(
                div()
                    .id("map-fullscreen-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    .child(content),
            );
        Some(
            gpui_kit::base::Dialog::new(cx)
                .open(true)
                .focus_handle(self.fullscreen_focus.clone())
                .accessibility_label(self.view.name.clone())
                .layer(0, self.settings.is_none())
                .close_on_escape(self.settings.is_none())
                .close_on_backdrop_press(false)
                .on_ok(|_, _, _| false)
                .on_open_change(move |shown, _, w, cx| {
                    if !shown {
                        let _ = dismissed.update(cx, |map, cx| {
                            map.finish_fullscreen(cx);
                            map.focus.focus(w, cx);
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
}
impl Render for ViewScreen {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native_foreground =
            self.presentation.is_touch() && (w.has_active_sheet(cx) || w.has_active_dialog(cx));
        let content = if self.expanded {
            div().h(self.normal_height).into_any_element()
        } else {
            self.render_content(w, cx)
        };
        div()
            .w_full()
            .min_w_0()
            .child(content)
            .when(self.presentation.is_touch() && !native_foreground, |view| {
                view.children(self.native_fullscreen(cx))
                    .children(self.native_charts(cx))
                    .children(self.native_settings(cx))
                    .children(self.native_calendar_month_picker(cx))
            })
            .into_any_element()
    }
}

struct FullscreenMap {
    owner: WeakEntity<ViewScreen>,
}
impl Render for FullscreenMap {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let identity = cx.entity().entity_id();
        self.owner
            .update(cx, |map, cx| {
                if map.expanded
                    && map
                        .fullscreen_content
                        .as_ref()
                        .is_some_and(|content| content.entity_id() == identity)
                {
                    map.render_content(w, cx)
                } else {
                    div().into_any_element()
                }
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

#[derive(Clone)]
struct LocationChoice {
    id: Option<Uuid>,
    title: SharedString,
    available: bool,
}
impl SelectItem for LocationChoice {
    type Value = Option<Uuid>;
    fn title(&self) -> SharedString {
        self.title.clone()
    }
    fn value(&self) -> &Option<Uuid> {
        &self.id
    }
}

struct MapSettings {
    widget_filter: bool,
    owner: WeakEntity<ViewScreen>,
    accepted: SavedView,
    location: Entity<SelectState<Vec<LocationChoice>>>,
    date_end: Entity<SelectState<Vec<LocationChoice>>>,
    color_status: Entity<SelectState<Vec<LocationChoice>>>,
    choices: Vec<LocationChoice>,
    writable: bool,
    saving: bool,
    error: Option<String>,
    request: Option<Task<()>>,
    expected_revision: i64,
    dirty: bool,
    review: bool,
    _choice_events: Subscription,
    _date_events: [Subscription; 2],
    columns_request: Option<Task<()>>,
    columns_generation: u64,
    columns_loading: bool,
    columns_error: Option<String>,
    section: Section,
    editors: settings::Editors,
    native_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
}

impl MapSettings {
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn new(
        owner: WeakEntity<ViewScreen>,
        accepted: SavedView,
        initial: MapDraft,
        dirty: bool,
        columns: Vec<BoardColumn>,
        writable: bool,
        section: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kanban = accepted.kind == ViewKind::Kanban;
        let calendar = matches!(
            accepted.kind,
            ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt
        );
        let selected_column = if kanban {
            initial.settings.status_column_id
        } else if calendar {
            initial.settings.date_column_id
        } else {
            initial.settings.location_column_id
        };
        let choices = Self::location_choices(
            columns.clone(),
            selected_column,
            accepted.settings.as_ref().and_then(|s| {
                if kanban {
                    s.status_column_id
                } else if calendar {
                    s.date_column_id
                } else {
                    s.location_column_id
                }
            }),
            accepted.kind,
        );
        let index = choices
            .iter()
            .position(|choice| choice.id == selected_column)
            .map(IndexPath::new);
        let location = cx.new(|cx| SelectState::new(choices.clone(), index, w, cx));
        let choice_events = cx.subscribe_in(&location, w, |settings, _, event, w, cx| {
            if settings.saving || !settings.writable {
                return;
            }
            if let SelectEvent::Confirm(Some(location)) = event {
                settings.dirty = true;
                let _ = settings.owner.update(cx, |map, cx| {
                    let mut next = map.settings_snapshot();
                    if map.is_kanban() {
                        next.status_column_id = *location;
                        next.group_by_column_id = *location;
                        next.collapsed_group_ids.clear();
                    } else if map.is_date_view() {
                        next.date_column_id = *location;
                        next.end_date_column_id = None;
                    } else {
                        next.location_column_id = *location;
                    }
                    map.preview_settings(next, w, cx)
                });
                if matches!(
                    settings.accepted.kind,
                    ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt
                ) {
                    settings
                        .date_end
                        .update(cx, |end, cx| end.set_selected_value(&None, w, cx));
                }
                settings.sync_editors(w, cx);
                cx.notify();
            }
        });
        let end_choices = Self::layout_choices(
            columns.clone(),
            initial.settings.end_date_column_id,
            accepted
                .settings
                .as_ref()
                .and_then(|s| s.end_date_column_id),
            &[ColumnKind::Date],
            "Use start date for one-day items",
        );
        let end_index = end_choices
            .iter()
            .position(|choice| choice.id == initial.settings.end_date_column_id)
            .map(IndexPath::new);
        let date_end = cx.new(|cx| SelectState::new(end_choices, end_index, w, cx));
        let status_choices = Self::layout_choices(
            columns,
            initial.settings.status_column_id,
            accepted.settings.as_ref().and_then(|s| s.status_column_id),
            &[ColumnKind::Status],
            "Board group color",
        );
        let status_index = status_choices
            .iter()
            .position(|choice| choice.id == initial.settings.status_column_id)
            .map(IndexPath::new);
        let color_status = cx.new(|cx| SelectState::new(status_choices, status_index, w, cx));
        let end_events = cx.subscribe_in(&date_end, w, |settings, _, event, w, cx| {
            if settings.saving || !settings.writable {
                return;
            }
            if let SelectEvent::Confirm(Some(column)) = event {
                settings.dirty = true;
                let _ = settings.owner.update(cx, |screen, cx| {
                    let mut next = screen.settings_snapshot();
                    next.end_date_column_id = *column;
                    screen.preview_settings(next, w, cx);
                });
                cx.notify();
            }
        });
        let color_events = cx.subscribe_in(&color_status, w, |settings, _, event, w, cx| {
            if settings.saving || !settings.writable {
                return;
            }
            if let SelectEvent::Confirm(Some(column)) = event {
                settings.dirty = true;
                let _ = settings.owner.update(cx, |screen, cx| {
                    let mut next = screen.settings_snapshot();
                    next.status_column_id = *column;
                    screen.preview_settings(next, w, cx);
                });
                cx.notify();
            }
        });
        Self {
            widget_filter: false,
            owner,
            accepted,
            location,
            date_end,
            color_status,
            choices,
            writable,
            saving: false,
            error: None,
            request: None,
            expected_revision: initial.revision,
            dirty,
            review: false,
            _choice_events: choice_events,
            _date_events: [end_events, color_events],
            columns_request: None,
            columns_generation: 0,
            columns_loading: false,
            columns_error: None,
            section,
            editors: settings::Editors::new(&initial.settings),
            native_focus: cx.focus_handle(),
            return_focus: w.focused(cx),
        }
    }

    fn location_choices(
        columns: Vec<BoardColumn>,
        selected: Option<Uuid>,
        accepted: Option<Uuid>,
        kind: ViewKind,
    ) -> Vec<LocationChoice> {
        let (kinds, title): (&[ColumnKind], &str) = match kind {
            ViewKind::Kanban => (&[ColumnKind::Status], "Choose a status column"),
            ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt => (
                &[ColumnKind::Date, ColumnKind::Timeline],
                "Choose a date or timeline column",
            ),
            _ => (&[ColumnKind::Location], "Choose a Location column"),
        };
        Self::layout_choices(columns, selected, accepted, kinds, title)
    }
    fn layout_choices(
        mut columns: Vec<BoardColumn>,
        selected: Option<Uuid>,
        accepted: Option<Uuid>,
        kinds: &[ColumnKind],
        title: &str,
    ) -> Vec<LocationChoice> {
        columns.sort_by_key(|column| (column.position, column.id));
        let mut choices = vec![LocationChoice {
            id: None,
            title: title.to_owned().into(),
            available: false,
        }];
        choices.extend(
            columns
                .into_iter()
                .filter(|column| kinds.contains(&column.kind))
                .map(|column| LocationChoice {
                    id: Some(column.id),
                    title: if column.kind == ColumnKind::Timeline {
                        format!("{} (start and end)", column.title).into()
                    } else {
                        column.title.into()
                    },
                    available: true,
                }),
        );
        for (id, title) in [
            (selected, "Unavailable Location column"),
            (accepted, "Unavailable saved Location column"),
        ] {
            if let Some(id) = id
                && choices.iter().all(|choice| choice.id != Some(id))
            {
                choices.push(LocationChoice {
                    id: Some(id),
                    title: if kinds == [ColumnKind::Status] {
                        "Unavailable Status column".into()
                    } else if kinds.contains(&ColumnKind::Date) {
                        "Unavailable Date column".into()
                    } else {
                        title.into()
                    },
                    available: false,
                });
            }
        }
        choices
    }

    fn location_available(&self, location: Option<Uuid>) -> bool {
        location.is_some()
            && self
                .choices
                .iter()
                .any(|choice| choice.id == location && choice.available)
    }

    fn refresh_columns(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let (binding, board) = {
            let map = owner.read(cx);
            (map.binding.clone(), map.board)
        };
        self.columns_request = None;
        self.columns_generation = self.columns_generation.wrapping_add(1);
        let generation = self.columns_generation;
        self.columns_loading = true;
        self.columns_error = None;
        self.columns_request=Some(cx.spawn_in(w,async move |settings,cx| {
            let columns=session::read_columns(&binding,board,cx.background_executor()).await;
            let _=settings.update_in(cx,|settings,w,cx| {
                if settings.columns_generation!=generation{return;}
                settings.columns_request=None;settings.columns_loading=false;
                match columns {
                    Ok(snapshot)=>{
                        let mut columns=snapshot.columns;
                        columns.sort_by_key(|column|(column.position,column.id));
                        let selected=settings.location.read(cx).selected_value().copied().flatten();
                        let kind = settings.accepted.kind;
                        settings.choices=Self::location_choices(columns.clone(),selected,settings.accepted.settings.as_ref().and_then(|s|match kind { ViewKind::Kanban=>s.status_column_id,ViewKind::Calendar|ViewKind::Timeline|ViewKind::Gantt=>s.date_column_id,_=>s.location_column_id }),kind);
                        let choices=settings.choices.clone();
                        settings.location.update(cx,|location,cx|{location.set_items(choices,w,cx);location.set_selected_value(&selected,w,cx);});
                        let end=settings.date_end.read(cx).selected_value().copied().flatten();
                        let choices=Self::layout_choices(columns.clone(),end,settings.accepted.settings.as_ref().and_then(|s|s.end_date_column_id),&[ColumnKind::Date],"Use start date for one-day items");
                        settings.date_end.update(cx,|state,cx|{state.set_items(choices,w,cx);state.set_selected_value(&end,w,cx);});
                        let status=settings.color_status.read(cx).selected_value().copied().flatten();
                        let choices=Self::layout_choices(columns.clone(),status,settings.accepted.settings.as_ref().and_then(|s|s.status_column_id),&[ColumnKind::Status],"Board group color");
                        settings.color_status.update(cx,|state,cx|{state.set_items(choices,w,cx);state.set_selected_value(&status,w,cx);});
                        let _=settings.owner.update(cx,|map,cx|{map.columns=columns;cx.notify();});
                        settings.invalidate_status_labels();
                        settings.sync_editors(w,cx);settings.refresh_status_labels(w,cx);settings.refresh_facets(w,cx);
                    }
                    Err(_)=>settings.columns_error=Some("Could not refresh board columns. Your settings are kept. Retry to load the latest columns.".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn close(&self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.saving {
            let touch = self
                .owner
                .upgrade()
                .is_some_and(|map| map.read(cx).presentation.is_touch());
            let closed = self
                .owner
                .update(cx, |map, cx| map.finish_settings(w, cx))
                .unwrap_or(false);
            if closed
                && touch
                && let Some(focus) = &self.return_focus
            {
                focus.focus(w, cx);
            }
        }
    }
    fn reload_saved(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.refresh_columns(w, cx);
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let (binding, board, id) = {
            let map = owner.read(cx);
            (map.binding.clone(), map.board, map.view.id)
        };
        self.saving = true;
        let _ = self.owner.update(cx, |_, cx| cx.notify());
        self.request = Some(cx.spawn_in(w, async move |settings, cx| {
            let latest = session::read_view_catalog(&binding, board, cx.background_executor())
                .await
                .and_then(|catalog| {
                    catalog
                        .views
                        .into_iter()
                        .find(|view| view.id == id)
                        .ok_or(EditError::Missing)
                });
            let _ = settings.update_in(cx, |settings, w, cx| {
                settings.request = None;
                settings.saving = false;
                match latest {
                    Ok(saved) => {
                        settings.accepted = saved.clone();
                        settings.writable = settings
                            .owner
                            .upgrade()
                            .and_then(|map| map.read(cx).owner.upgrade())
                            .is_some_and(|table| table.read(cx).read.is_editable());
                        let _ = settings.owner.update(cx, |map, cx| {
                            map.view = saved;
                            map.reload(w, cx);
                        });
                    }
                    Err(_) if settings.error.is_none() => {
                        settings.error = Some(
                            "Could not reload the saved view settings. Your settings are kept."
                                .into(),
                        )
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.save_definition(false, w, cx)
    }
    fn save_definition(&mut self, as_new: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving
            || !self.writable
            || (!as_new && (!self.dirty || self.expected_revision != self.accepted.revision))
            || (self.section == Section::Sort && self.editors.pending_sort)
        {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let map = owner.read(cx);
        let (binding, board) = (map.binding.clone(), map.board);
        let kind = map.kind();
        let draft = SaveMapView::new(
            if as_new {
                *self.editors.new_view.get_or_insert_with(Uuid::new_v4)
            } else {
                self.accepted.id
            },
            if as_new {
                "Sorted view".into()
            } else {
                self.accepted.name.clone()
            },
            if as_new { 0 } else { self.expected_revision },
            map.settings_snapshot(),
        );
        self.saving = true;
        let _ = self.owner.update(cx, |_, cx| cx.notify());
        self.error = None;
        self.request=Some(cx.spawn_in(w,async move |settings,cx|{
            let saved=if kind != ViewKind::Map {
                let input=boardcraft_client::SaveVisualView::new(draft.id,draft.name,draft.expected_revision,kind,draft.settings);
                session::save_visual_view(&binding,board,&input,cx.background_executor()).await
            } else { session::save_map_view(&binding,board,&draft,cx.background_executor()).await };
            let _=settings.update_in(cx,|settings,w,cx|{
                settings.saving=false;settings.request=None;
                match saved {
                    Ok(saved)=>{
                        let _=settings.owner.update(cx,|map,cx|{
                            let id=saved.id;map.accept_saved(saved,w,cx);
                            if as_new{let _=map.owner.update(cx,|_,cx|cx.emit(OpenView(id)));}
                        });
                        settings.close(w,cx);
                    }
                    Err(error)=>{
                        settings.error=Some(match error{EditError::ViewValidation(reason)=>reason.message(),EditError::Conflict=>"This view changed. Your settings are kept. Reload saved settings before retrying.",EditError::PermissionDenied=>"Only this view’s author or an administrator can save its settings. Your draft is kept.",_=>"Could not save view settings. Your settings are kept. Try again."}.into());
                        settings.reload_saved(w,cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn discard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let _ = self.owner.update(cx, |map, cx| map.discard_draft(w, cx));
        self.close(w, cx);
    }

    fn review_configuration(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving || !self.writable {
            return;
        }
        self.dirty = true;
        let _ = self.owner.update(cx, |map, cx| {
            let mut next = map.settings_snapshot();
            next.configuration_note = None;
            map.preview_settings(next, w, cx)
        });
        self.sync_editors(w, cx);
        cx.notify();
    }

    fn use_latest_revision(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.expected_revision = self.accepted.revision;
        self.review = false;
        self.error = None;
        let _ = self.owner.update(cx, |map, cx| {
            if let Some(draft) = &mut map.draft {
                draft.revision = self.expected_revision;
            }
            map.persist_draft(w, cx);
        });
        cx.notify();
    }

    fn native_footer(settings: &Entity<Self>, cx: &App) -> AnyElement {
        let saving = settings.read(cx).saving;
        let discard = settings.downgrade();
        let apply = discard.clone();
        let colors = crate::theme::map_palette(cx);
        div()
            .id("map-settings-footer")
            .test_support()
            .grid()
            .grid_cols(2)
            .gap_2()
            .w_full()
            .flex_none()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .rounded_bl(rems(1.25))
            .rounded_br(rems(1.25))
            .child(
                settings_button("map-settings-discard", "Discard draft", true)
                    .ghost()
                    .px_1()
                    .min_h(rems(2.75))
                    .disabled(saving)
                    .on_click(move |_, w, cx| {
                        let _ = discard.update(cx, |settings, cx| settings.discard(w, cx));
                    }),
            )
            .when(
                matches!(
                    settings.read(cx).section,
                    Section::Person | Section::Filters
                ),
                |footer| {
                    let weak = settings.downgrade();
                    let advanced = settings.read(cx).editors.advanced;
                    footer.child(
                        Button::new("map-switch-filters")
                            .ghost()
                            .accessibility_label(if advanced {
                                "Switch to quick filters"
                            } else {
                                "Switch to advanced filters"
                            })
                            .child(
                                div()
                                    .id("map-switch-filters-label")
                                    .test_support()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_center()
                                    .text_size(rems(0.8125))
                                    .child(if advanced {
                                        "Switch to quick filters"
                                    } else {
                                        "Switch to advanced filters"
                                    }),
                            )
                            .h_auto()
                            .py(rems(0.4375))
                            .px_1()
                            .disabled(saving)
                            .min_h(rems(2.75))
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |settings, cx| {
                                    settings.editors.advanced = !settings.editors.advanced;
                                    cx.notify();
                                });
                            }),
                    )
                },
            )
            .child(
                Button::new("map-settings-apply")
                    .label("Apply")
                    .large()
                    .col_span(2)
                    .w_full()
                    .min_h(rems(2.75))
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(colors.settings_action)
                            .foreground(colors.settings_action_foreground)
                            .hover(colors.settings_action.darken(0.08))
                            .active(colors.settings_action.darken(0.15)),
                    )
                    .bg(colors.settings_action)
                    .disabled(saving)
                    .on_click(move |_, w, cx| {
                        let _ = apply.update(cx, |settings, cx| settings.close(w, cx));
                    }),
            )
            .into_any_element()
    }
}

impl Render for MapSettings {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.widget_filter {
            return self.render_editor(w, cx);
        }
        let location = self.location.read(cx).selected_value().copied().flatten();
        let kanban = self.accepted.kind == ViewKind::Kanban;
        let calendar = matches!(
            self.accepted.kind,
            ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt
        );
        let (matched, touch, storage_error, configuration_note) =
            self.owner
                .upgrade()
                .map_or((0, false, None, None), |owner| {
                    let map = owner.read(cx);
                    (
                        if map.is_table() {
                            map.table_matched_items
                        } else if map.is_charts() {
                            self.facet_match_count().unwrap_or(0)
                        } else if map.is_date_view() {
                            map.calendar
                                .report
                                .as_ref()
                                .map_or(0, |report| report.matched_items)
                        } else if map.is_kanban() {
                            map.kanban
                                .report
                                .as_ref()
                                .map_or(0, |report| report.matched_items)
                        } else {
                            map.report.as_ref().map_or(0, |report| report.matched_items)
                        },
                        map.presentation.is_touch(),
                        map.draft_error.clone(),
                        map.configuration_note(),
                    )
                });
        let conflict = self.expected_revision != self.accepted.revision;
        let clear = settings_button("map-settings-clear", "Clear all", touch)
            .ghost()
            .disabled(self.saving || !self.writable || self.clear_disabled(cx))
            .on_click(cx.listener(|settings, _, w, cx| settings.clear_section(w, cx)));
        let save = settings_button(
            "map-settings-save",
            if self.saving {
                "Saving…"
            } else {
                "Save to this view"
            },
            touch,
        )
        .disabled(
            self.saving
                || !self.writable
                || !self.dirty
                || conflict
                || (self.section == Section::Sort && self.editors.pending_sort),
        )
        .on_click(cx.listener(|settings, _, w, cx| settings.save(w, cx)));
        let title = div()
            .font_bold()
            .child(self.section.title(self.editors.advanced));
        let count = div()
            .id("map-settings-count")
            .role(Role::Status)
            .test_support()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .aria_label(format!("Showing {matched} items"))
            .child(format!("Showing {matched} items"));
        let mut heading = div()
            .id("map-settings-heading")
            .test_support()
            .flex()
            .gap_2()
            .px_6()
            .pt_5()
            .pb_3();
        if touch {
            heading = heading
                .flex_col()
                .px_4()
                .py_4()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(title.flex_1())
                        .child(clear),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(count.flex_1())
                        .child(save),
                );
        } else {
            heading = heading
                .items_center()
                .child(title)
                .child(count.flex_1())
                .child(clear)
                .child(save);
        }
        if self.section == Section::Sort && self.writable {
            heading = heading.child(
                settings_button("map-save-as-new", "Save as new view", touch)
                    .disabled(
                        self.saving
                            || self.editors.pending_sort
                            || self.owner.upgrade().is_none_or(|map| {
                                map.read(cx).effective_settings().sorts.is_empty()
                            }),
                    )
                    .on_click(
                        cx.listener(|settings, _, w, cx| settings.save_definition(true, w, cx)),
                    ),
            );
        }
        let mut body = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .text_sm()
            .line_height(gpui_kit::relative(1.2))
            .capture_key_down(cx.listener(|settings, event: &KeyDownEvent, w, cx| {
                if settings.saving && event.keystroke.key == "escape" {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(heading);
        let mut fields = div()
            .id("map-settings-fields")
            .test_support()
            .flex()
            .flex_col()
            .min_w_0()
            .gap_3()
            .px_6()
            .pb_6()
            .when(touch, |fields| fields.px_4().pb_4());
        if let Some(note) = configuration_note.as_ref().filter(|note| !note.is_empty()) {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .mx(rems(1.25))
                    .my_2()
                    .px_3()
                    .py_2()
                    .border_l(px(3.))
                    .border_color(crate::theme::map_palette(cx).notice_border)
                    .bg(crate::theme::map_palette(cx).notice_background)
                    .text_color(cx.theme().muted_foreground)
                    .text_size(rems(0.8125))
                    .child(
                        div()
                            .id("map-configuration-note")
                            .role(Role::Status)
                            .test_support()
                            .text_size(rems(0.8125))
                            .py(rems(0.125))
                            .child(note.clone()),
                    )
                    .child(
                        Checkbox::new("map-configuration-reviewed")
                            .accessibility_label("I have reviewed the imported settings")
                            .pl_1()
                            .py(rems(0.125))
                            .gap(rems(0.625))
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .line_height(gpui_kit::relative(1.2))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("I have reviewed the imported settings"),
                            )
                            .checked(false)
                            .disabled(self.saving || !self.writable)
                            .on_click(cx.listener(|settings, _, w, cx| {
                                settings.review_configuration(w, cx)
                            })),
                    ),
            );
        }
        let saved_issues = if kanban
            || self.accepted.kind == ViewKind::Table
            || self.accepted.kind == ViewKind::Charts
            || matches!(
                self.accepted.kind,
                ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt
            ) {
            Vec::new()
        } else {
            saved_map_setup_issues(self.accepted.settings.as_ref())
        };
        if !saved_issues.is_empty() {
            let colors = crate::theme::map_palette(cx);
            body = body.child(
                div()
                    .id("map-settings-saved-issues")
                    .role(Role::Status)
                    .test_support()
                    .mx(rems(1.25))
                    .my_2()
                    .px_3()
                    .py_2()
                    .border_l(px(3.))
                    .border_color(colors.notice_border)
                    .bg(colors.notice_background)
                    .text_color(cx.theme().muted_foreground)
                    .text_size(rems(0.8125))
                    .children(saved_issues.into_iter().enumerate().map(|(index, issue)| {
                        div()
                            .id(key(format!("map-settings-saved-issue-{index}")))
                            .test_support()
                            .py(rems(0.125))
                            .aria_label(issue.clone())
                            .child(issue)
                    })),
            );
        }
        if conflict {
            fields=fields.child(div().id("map-settings-conflict").role(Role::Status).text_sm()
                .child(format!("This view changed after your draft started. Your draft uses revision {}; the latest saved revision is {}.",self.expected_revision,self.accepted.revision)))
                .child(
                    Button::new("map-settings-review")
                        .label(if self.review {
                            "Hide latest settings"
                        } else {
                            "Review latest saved settings"
                        })
                        .disabled(self.saving)
                        .on_click(cx.listener(|settings, _, _, cx| {
                            settings.review = !settings.review;
                            cx.notify();
                        })),
                );
            if self.review {
                fields = fields
                    .child(div().font_semibold().child("Latest saved settings"))
                    .child(
                        self.render_summary(
                            self.accepted
                                .settings
                                .as_ref()
                                .unwrap_or(&ViewSettings::default()),
                            cx,
                        ),
                    )
                    .child(div().font_semibold().child("Your retained draft"))
                    .child(
                        self.render_summary(
                            &self
                                .owner
                                .upgrade()
                                .map_or_else(ViewSettings::default, |map| {
                                    map.read(cx).settings_snapshot()
                                }),
                            cx,
                        ),
                    )
                    .child(
                        Button::new("map-settings-use-latest")
                            .label("Use latest revision and keep my draft")
                            .disabled(self.saving || !self.writable)
                            .on_click(cx.listener(|settings, _, w, cx| {
                                settings.use_latest_revision(w, cx)
                            })),
                    )
                    .child(div().text_sm().child(
                        "Saving will replace the view settings with the draft shown below.",
                    ));
            }
        }
        if self.section == Section::Layout {
            if calendar {
                let timeline = self.owner.upgrade().is_some_and(|owner| {
                    owner.read(cx).columns.iter().any(|column| {
                        Some(column.id) == location && column.kind == ColumnKind::Timeline
                    })
                });
                fields=fields.child(div().flex().flex_col().gap_2().child(if self.accepted.kind==ViewKind::Calendar {"Calendar dates"}else{"Start date or timeline"})
                    .child(Select::new(&self.location).id("view-date-column").accessibility_label("View date column").w_full().when(touch,|select|select.min_h(rems(2.75))).disabled(self.saving||!self.writable))
                    .when(!timeline,|fields|fields.child("End date (optional)").child(Select::new(&self.date_end).id("view-end-date-column").accessibility_label("View end date column").w_full().when(touch,|select|select.min_h(rems(2.75))).disabled(self.saving||!self.writable)))
                    .child("Color by status (optional)").child(Select::new(&self.color_status).id("view-color-status-column").accessibility_label("View color status column").w_full().when(touch,|select|select.min_h(rems(2.75))).disabled(self.saving||!self.writable))
                    .child(div().text_sm().child("Items without dates appear in Unscheduled. Select an item to open its details and edit its dates."))
                    .when(self.accepted.kind==ViewKind::Gantt,|fields|fields.child(div().text_sm().child("Bars show each saved date range. Dependencies and automatic scheduling are not configured in this view."))));
            } else {
                fields=fields.child(div().flex().flex_col().gap(rems(0.375)).py(rems(0.375))
                .child(div().child(if kanban { "Kanban columns" } else { "Locations" }))
                .child(Select::new(&self.location).id("map-location-column").accessibility_label(if kanban { "Kanban status column" } else { "Map location column" }).w_full().when(touch,|select|select.min_h(rems(2.75))).disabled(self.saving||!self.writable))
                .when(!kanban, |fields| fields.child(div().text_sm().child("Uses stored coordinates and OpenStreetMap. Items without a location are not plotted."))));
                if location.is_some() && !self.location_available(location) {
                    fields=fields.child(div().id("map-location-unavailable").role(Role::Status).text_sm().child(if kanban { "The selected Status column is unavailable. Choose another Status column. Your draft is kept." } else { "The selected Location column is unavailable. Choose another Location column. Your draft is kept." }));
                }
            }
        } else {
            fields = fields.child(self.render_editor(w, cx));
        }
        if self.columns_loading {
            fields = fields.child(
                div()
                    .id("map-columns-loading")
                    .role(Role::Status)
                    .text_sm()
                    .child(if calendar {
                        "Refreshing Date columns…"
                    } else if kanban {
                        "Refreshing Status columns…"
                    } else if self.accepted.kind == ViewKind::Map {
                        "Refreshing Location columns…"
                    } else {
                        "Refreshing board columns…"
                    }),
            );
        }
        if let Some(error) = &self.columns_error {
            fields = fields
                .child(
                    div()
                        .id("map-columns-error")
                        .role(Role::Status)
                        .text_sm()
                        .child(error.clone()),
                )
                .child(
                    Button::new("map-columns-retry")
                        .label(if calendar {
                            "Retry Date columns"
                        } else if kanban {
                            "Retry Status columns"
                        } else if self.accepted.kind == ViewKind::Map {
                            "Retry Location columns"
                        } else {
                            "Retry board columns"
                        })
                        .on_click(
                            cx.listener(|settings, _, w, cx| settings.refresh_columns(w, cx)),
                        ),
                );
        }
        if !self.writable {
            fields = fields.child(
                div()
                    .text_sm()
                    .child("This account can read saved view settings."),
            );
        }
        if let Some(error) = storage_error {
            fields = fields.child(
                div()
                    .id("map-settings-storage-error")
                    .role(Role::Status)
                    .text_color(cx.theme().danger)
                    .child(error),
            );
        }
        if let Some(error) = &self.error {
            fields = fields
                .child(
                    div()
                        .id("map-settings-error")
                        .role(Role::Status)
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                )
                .child(
                    Button::new("map-settings-reload")
                        .label("Reload saved settings")
                        .disabled(self.saving)
                        .on_click(cx.listener(|settings, _, w, cx| settings.reload_saved(w, cx))),
                );
        }
        let body = body.child(fields).when(!touch, |body| {
            body.child(
                div()
                    .flex()
                    .justify_between()
                    .gap_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .px_5()
                    .py_3()
                    .child(
                        settings_button("map-settings-discard", "Discard draft", false)
                            .px_1()
                            .disabled(self.saving)
                            .on_click(cx.listener(|settings, _, w, cx| settings.discard(w, cx))),
                    )
                    .when(
                        matches!(self.section, Section::Person | Section::Filters),
                        |footer| footer.child(self.switch_filters(cx)),
                    ),
            )
        });
        if touch {
            div()
                .w_full()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .flex_col()
                .child(self.section_strip(cx))
                .child(
                    div()
                        .id("map-settings-body-scroll")
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(body),
                )
                .into_any_element()
        } else {
            // The popover owns scrolling; retain this child's natural height so
            // expanded revision summaries contribute their full scroll extent.
            body.flex_shrink_0().into_any_element()
        }
    }
}

impl Table {
    #[cfg(windows)]
    pub(crate) fn visual_view_loading(&self, cx: &App) -> bool {
        self.map_view.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            !view.is_table() && (view.loading || view.draft_loading || view.request.is_some())
        })
    }

    pub(super) fn render_map(
        &self,
        map: Entity<ViewScreen>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (left, right) = crate::board_chrome::board_content_insets(self.presentation);
        let native_foreground = self.presentation.is_touch()
            && (self.views_open || w.has_active_sheet(cx) || w.has_active_dialog(cx));
        let dock = self.dock_visible
            && !map.read(cx).is_form()
            && !native_foreground
            && !(self.presentation.is_touch()
                && (map.read(cx).chart_editor_input_focused(w, cx)
                    || map.read(cx).calendar_month_control_focused(w, cx)))
            && !self.views_open
            && self.editor.is_none()
            && self.automation_panel.is_none()
            && map.read(cx).settings.is_none();
        let expanded = {
            let screen = map.read(cx);
            screen.expanded
                || screen
                    .active_chart_map(cx)
                    .is_some_and(|embedded| embedded.read(cx).expanded)
        };
        let chart_overlay = map.read(cx).has_chart_overlay();
        let visual = map.read(cx).kind() != ViewKind::Map;
        let calendar_modal = self.presentation.is_touch()
            && (chart_overlay
                || (map.read(cx).is_charts() && map.read(cx).settings.is_some())
                || (map.read(cx).is_date_view()
                    && (map.read(cx).settings.is_some() || map.read(cx).calendar.month_popup)));
        let measured_map = map.downgrade();
        let safe_bottom = self.safe_bottom;
        let touch = self.presentation.is_touch();
        let mut content = div().w_full().min_w_0().flex().flex_col().gap_3();
        if !self.presentation.is_touch() && !map.read(cx).is_form() {
            let settings = map.update(cx, |map, cx| map.settings_trigger(cx));
            let options = cx.weak_entity();
            let tools = cx.weak_entity();
            let manageable = self.read.is_manageable();
            let can_import = self.item_import_source().is_some();
            let busy = self.busy();
            let new_item_owner = map.downgrade();
            let screen = map.read(cx);
            let new_item_enabled = self.read.is_editable()
                && !busy
                && (screen.is_date_view()
                    || (screen.is_kanban()
                        && self.read.is_editable()
                        && !busy
                        && !screen.loading
                        && screen.draft.is_none()
                        && screen.kanban.report.as_ref().is_some_and(|report| {
                            report.issues.is_empty() && !report.lanes.is_empty()
                        })));
            content = content.child(
                BoardToolbar::new()
                    .presentation(self.presentation)
                    .new_item(
                        Button::new("new-item")
                            .disabled(!new_item_enabled)
                            .on_click(move |_, w, cx| {
                                let _ = new_item_owner.update(cx, |screen, cx| {
                                    screen.focus_first_kanban_entry(w, cx)
                                });
                            }),
                    )
                    .new_item_options(
                        BoardToolbar::new_item_options_trigger("new-item-options")
                            .disabled(busy)
                            .dropdown_menu(move |menu, _, _| {
                                let group = options.clone();
                                let import = options.clone();
                                menu.item(
                                    PopupMenuItem::new("New group of items")
                                        .disabled(!manageable)
                                        .on_click(move |_, w, cx| {
                                            let _ = group.update(cx, |table, cx| {
                                                table.open_add_group(w, cx)
                                            });
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new("Import items")
                                        .disabled(!can_import)
                                        .on_click(move |_, _, cx| {
                                            let _ =
                                                import.update(cx, |_, cx| cx.emit(OpenItemImport));
                                        }),
                                )
                            }),
                    )
                    .search(&self.search, "board-search-input")
                    .settings(settings)
                    .tools(
                        BoardToolbar::tools_trigger("board-tools-menu")
                            .disabled(busy)
                            .dropdown_menu(move |menu, _, _| {
                                let automate = tools.clone();
                                let reload = tools.clone();
                                let archive = tools.clone();
                                menu.item(PopupMenuItem::new("Automations").on_click(
                                    move |_, w, cx| {
                                        let _ = automate
                                            .update(cx, |table, cx| table.open_automation(w, cx));
                                    },
                                ))
                                .item(PopupMenuItem::new("Reload board").on_click(
                                    move |_, w, cx| {
                                        let _ = reload.update(cx, |table, cx| table.reload(w, cx));
                                    },
                                ))
                                .item(
                                    PopupMenuItem::new("Archived & deleted content").on_click(
                                        move |_, w, cx| {
                                            let _ = archive.update(cx, |table, cx| {
                                                table.open_archived_content(w, cx)
                                            });
                                        },
                                    ),
                                )
                            }),
                    ),
            );
        }
        if self.search_invalid {
            content = content.child(
                div()
                    .id("map-search-error")
                    .role(Role::Status)
                    .text_color(cx.theme().danger)
                    .child("Search is limited to 240 characters."),
            );
        }
        content = content.child(map).child(status(self.message));
        div()
            .id("main-table-viewport")
            .font_family(map_font(cx))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .on_prepaint(move |bounds, _, cx| {
                if touch {
                    let height = (bounds.size.height - safe_bottom).max(px(0.));
                    let _ = measured_map.update(cx, |map, cx| {
                        if map.chart_input_blocked != native_foreground {
                            map.chart_input_blocked = native_foreground;
                            if native_foreground {
                                map.stop_inertia();
                                map.dragging = None;
                                map.pinch = None;
                            }
                            cx.notify();
                        }
                        let available =
                            Bounds::new(bounds.origin, gpui_kit::size(bounds.size.width, height));
                        if map.available_height != Some(height)
                            || map.content_bounds != Some(available)
                        {
                            map.available_height = Some(height);
                            map.content_bounds = Some(available);
                            cx.notify();
                        }
                        let active_context = map.chart_active_context();
                        let blocked = map.settings.is_some() || native_foreground;
                        let embedded_maps: Vec<_> = map
                            .charts
                            .maps
                            .iter()
                            .map(|(key, entity)| (key.clone(), entity.clone()))
                            .collect();
                        for (key, embedded) in embedded_maps {
                            embedded.update(cx, |embedded, cx| {
                                let input_blocked = blocked || !key.starts_with(active_context);
                                if embedded.chart_input_blocked != input_blocked {
                                    embedded.chart_input_blocked = input_blocked;
                                    if input_blocked {
                                        embedded.stop_inertia();
                                        embedded.dragging = None;
                                        embedded.pinch = None;
                                    }
                                    cx.notify();
                                }
                                if embedded.available_height != Some(height)
                                    || embedded.content_bounds != Some(available)
                                {
                                    embedded.available_height = Some(height);
                                    embedded.content_bounds = Some(available);
                                    cx.notify();
                                }
                            });
                        }
                    });
                }
            })
            .child(
                div()
                    .id("content-scroll")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .when(calendar_modal, |scroll| scroll.overflow_y_hidden())
                    .when(visual, |scroll| scroll.restrict_scroll_to_axis())
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .pl(rems(left))
                            .pr(rems(right))
                            .pb(if dock { rems(7.) } else { rems(1.5) })
                            .child(content),
                    ),
            )
            .children(dock.then(|| {
                let overlay = div()
                    .id("map-find-dock-overlay")
                    .test_support()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(self.safe_bottom)
                    .child(self.find_dock(w, cx));
                if touch && (expanded || chart_overlay) {
                    gpui_kit::deferred(overlay)
                        .with_priority(20)
                        .into_any_element()
                } else {
                    overlay.into_any_element()
                }
            }))
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::{MapPoint, MapReport, clusters, fit_camera};
    use crate::{UiPresentation, groups::Table};
    use boardcraft_client::SavedView;
    use gpui_kit::{
        AppContext, Entity, TestAppContext, point, px,
        test::{TestEventExt, TestQueryExt, TestWindowExt},
    };
    use serde_json::json;
    use uuid::Uuid;

    fn point_value(id: u128, latitude: &str, longitude: &str) -> MapPoint {
        serde_json::from_value(json!({"id":Uuid::from_u128(id),"name":format!("Customer {id}"),"address":"Brisbane","latitude":latitude,"longitude":longitude})).unwrap()
    }
    fn view() -> SavedView {
        serde_json::from_value(json!({"id":Uuid::from_u128(901),"name":"CRM Map","filter":"","shared":true,"owner":Uuid::from_u128(1),"filters":{},"kind":"map","settings":{},"revision":1})).unwrap()
    }
    fn report(points: Vec<MapPoint>) -> MapReport {
        serde_json::from_value(json!({"board_id":Uuid::from_u128(201),"view_id":Uuid::from_u128(901),"view_revision":1,"matched_items":points.len(),"points":points,"issues":[],"evaluated_at":"09:45","time_zone":"Australia/Brisbane"})).unwrap()
    }
    fn mount(
        table: &Entity<Table>,
        saved: SavedView,
        w: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) {
        table.update(cx, |table, cx| {
            table.mount_saved_view(&saved, None, None, w, cx)
        });
        let map = table.read(cx).map_view.clone().unwrap();
        map.update(cx, |map, cx| {
            map.request = None;
            map.draft_request = None;
            map.draft_loading = false;
            map.loading = false;
            map.error = None;
            map.report = Some(report(vec![point_value(1, "-27.470500", "153.026000")]));
            map.fit_all(w, cx);
            map.fitted = true;
        });
    }

    fn mount_locations(
        table: &Entity<Table>,
        w: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) -> SavedView {
        let mut snapshot = crate::groups::columns::tests::snapshot(160);
        snapshot.columns[0].kind = boardcraft_client::ColumnKind::Location;
        snapshot.columns[0].title = "Office location".into();
        snapshot.columns[1].kind = boardcraft_client::ColumnKind::Location;
        snapshot.columns[1].title = "Venue location".into();
        let mut saved = view();
        saved.settings.as_mut().unwrap().location_column_id = Some(snapshot.columns[0].id);
        table.update(cx, |table, _| table.columns.accepted = Some(snapshot));
        mount(table, saved.clone(), w, cx);
        saved
    }

    fn choose_venue(w: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
        w.click("map-settings", cx);
        w.click("map-location-column", cx);
        w.press("down", cx);
        w.press("enter", cx);
    }

    #[gpui_kit::test]
    async fn map_catalogue_select_adopts_peer_definition_without_remounting_personal_draft(
        cx: &mut TestAppContext,
    ) {
        use std::{cell::RefCell, rc::Rc};
        let board = Uuid::from_u128(201);
        let executor = cx.background_executor.clone();
        for (retained, changed_kind) in [(false, false), (true, false), (false, true)] {
            let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
            let mut old = view();
            old.board_id = board;
            old.settings.as_mut().unwrap().location_column_id = Some(Uuid::from_u128(500));
            let mut latest = old.clone();
            latest.name = "Peer renamed Map".into();
            latest.position = 3;
            latest.revision = 2;
            latest.settings.as_mut().unwrap().location_column_id = Some(Uuid::from_u128(501));
            latest.settings.as_mut().unwrap().search = "Peer saved search".into();
            if changed_kind {
                latest.kind = boardcraft_client::ViewKind::Charts;
                latest.settings = Some(boardcraft_client::ViewSettings::default());
            }
            let binding = cx
                .update_window(handle, |_, w, cx| {
                    table.update(cx, |table, cx| {
                        assert!(table.saved_views.is_none());
                        let binding = crate::session::Session::with_snapshot_and_views_for_tests(
                            table.read.clone(),
                            vec![latest.clone()],
                        );
                        table.binding = binding.clone();
                        let mut columns = crate::groups::columns::tests::snapshot(160);
                        for column in &mut columns.columns {
                            column.kind = boardcraft_client::ColumnKind::Location;
                        }
                        table.columns.accepted = Some(columns);
                        table.mount_saved_view(&old, None, None, w, cx);
                        binding
                    })
                })
                .unwrap();
            cx.run_until_parked();
            let catalog = crate::session::read_view_catalog(&binding, board, &executor)
                .await
                .unwrap();
            let before_revision = catalog.selection_revision;
            let screen = cx
                .update_window(handle, |_, w, cx| {
                    table.update(cx, |table, cx| {
                        table.accept_view_catalog(catalog, old.id, w, cx)
                    });
                    w.render_frame(cx);
                    let screen = table.read(cx).map_view.clone().unwrap();
                    assert_eq!(screen.read(cx).view, old);
                    if retained {
                        w.click("board-search-input", cx);
                        w.press("secondary-a", cx);
                        w.input("Personal retained search", cx);
                    }
                    screen
                })
                .unwrap();
            cx.background_executor
                .advance_clock(std::time::Duration::from_millis(300));
            cx.run_until_parked();
            let navigation = Rc::new(RefCell::new(Vec::new()));
            let _events = cx.update(|cx| {
                let navigation = navigation.clone();
                cx.subscribe(&table, move |_, event: &crate::groups::OpenView, _| {
                    navigation.borrow_mut().push(event.0);
                })
            });
            cx.update_window(handle, |_, w, cx| {
                table.update(cx, |table, cx| table.open_views(w, cx));
                w.render_frame(cx);
                assert!(w.find(format!("open-view-{}", old.id)).visible());
                w.click(format!("open-view-{}", old.id), cx);
            })
            .unwrap();
            cx.run_until_parked();
            let accepted = crate::session::read_view_catalog(&binding, board, &executor)
                .await
                .unwrap();
            assert_eq!(accepted.selected_view_id, old.id);
            assert!(accepted.selection_revision > before_revision);
            assert_eq!(
                navigation.borrow().as_slice(),
                if changed_kind { vec![old.id] } else { vec![] }.as_slice(),
                "only a changed view kind emits navigation"
            );
            cx.update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                assert_eq!(table.read(cx).map_view.as_ref(), Some(&screen));
                if changed_kind {
                    assert_eq!(
                        screen.read(cx).view,
                        old,
                        "a different kind must not be adopted by Map"
                    );
                    return;
                }
                assert_eq!(screen.read(cx).view, latest);
                if retained {
                    let draft = screen.read(cx).draft.as_ref().unwrap();
                    assert_eq!(draft.revision, old.revision);
                    assert_eq!(draft.settings.search, "Personal retained search");
                    assert_eq!(
                        draft.settings.location_column_id,
                        Some(Uuid::from_u128(500))
                    );
                    assert_eq!(
                        w.find("board-search-input").value(),
                        Some("Personal retained search")
                    );
                } else {
                    assert!(screen.read(cx).draft.is_none());
                    assert_eq!(
                        screen.read(cx).settings_snapshot(),
                        latest.settings.clone().unwrap()
                    );
                    assert_eq!(
                        w.find("board-search-input").value(),
                        Some("Peer saved search")
                    );
                }
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    async fn map_old_device_draft_converts_once_and_missing_status_keeps_the_raw_draft(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut storage = None;
        let mut draft_key = None;
        let saved = view();
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, _| {
                table.columns.accepted = Some(crate::groups::columns::tests::snapshot(160))
            });
            mount(&table, saved.clone(), w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            storage = Some(map.read(cx).binding.clone());
            draft_key = map.read(cx).draft_key.clone();
        })
        .unwrap();
        let storage = storage.unwrap();
        let draft_key = draft_key.unwrap();
        let old=serde_json::json!({"revision":7,"location_column_id":Uuid::from_u128(501),"filter":"Old query","filters":{"status_values":["won"],"include_empty_status":true,"group_ids":["g-b"]},"configuration_note":"Review imported settings"}).to_string();
        assert_eq!(
            storage
                .update_label_draft(draft_key.clone(), None, Some(old.clone()))
                .await,
            Ok(true)
        );
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.mount_saved_view(&saved, None, None, w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let draft = map.read(cx).draft.as_ref().unwrap();
            assert_eq!(draft.revision, 7);
            assert_eq!(draft.settings.search, "Old query");
            assert_eq!(
                draft.settings.location_column_id,
                Some(Uuid::from_u128(501))
            );
            assert_eq!(draft.settings.group_ids, ["g-b"]);
            assert_eq!(
                draft.settings.configuration_note.as_deref(),
                Some("Review imported settings")
            );
            assert_eq!(draft.settings.filters.len(), 1);
            assert_eq!(
                draft.settings.filters[0].column_id,
                Uuid::from_u128(500).to_string()
            );
            assert_eq!(
                draft.settings.filters[0].operator,
                boardcraft_client::ViewFilterOperator::IsEmpty
            );
            assert!(draft.settings.filters[0].values.is_empty());
            w.render_frame(cx);
            assert_eq!(w.find("board-search-input").value(), Some("Old query"));
        })
        .unwrap();
        let canonical = storage
            .read_label_draft(draft_key.clone())
            .await
            .unwrap()
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&canonical).unwrap();
        assert!(value.get("settings").is_some());
        assert!(value.get("filter").is_none());
        assert_eq!(
            storage
                .update_label_draft(draft_key.clone(), Some(canonical), Some(old.clone()))
                .await,
            Ok(true)
        );
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, _| {
                let columns = table.columns.accepted.as_mut().unwrap();
                let inactive = columns.columns.remove(0);
                columns.hidden_columns.push(inactive);
            });
            table.update(cx, |table, cx| {
                table.mount_saved_view(&saved, None, None, w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, _, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).draft.is_none());
            assert!(
                map.read(cx)
                    .draft_error
                    .as_ref()
                    .is_some_and(|message| message.contains("no active Status column"))
            );
        })
        .unwrap();
        assert_eq!(
            storage.read_label_draft(draft_key).await.unwrap(),
            Some(old)
        );
    }

    #[gpui_kit::test]
    fn map_six_settings_sections_keep_one_complete_draft_and_sorted_copy_retry(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(handle, gpui_kit::size(px(900.), px(1100.)));
        cx.update_window(handle, |_, w, cx| {
            let saved = mount_locations(&table, w, cx);
            let mut columns = table.read(cx).columns.accepted.clone().unwrap();
            let mut status = columns.columns[0].clone();
            status.id = Uuid::from_u128(502);
            status.position = 2;
            status.title = "Pipeline".into();
            status.kind = boardcraft_client::ColumnKind::Status;
            status.labels.clear();
            let mut people = status.clone();
            people.id = Uuid::from_u128(503);
            people.position = 3;
            people.title = "Owner".into();
            people.kind = boardcraft_client::ColumnKind::People;
            people.labels.clear();
            columns.columns.extend([status, people]);
            table.update(cx, |table, cx| {
                table.columns.accepted = Some(columns);
                table.status.accept(
                    boardcraft_client::StatusTable {
                        column_id: Uuid::from_u128(502),
                        title: "Pipeline".into(),
                        cells: vec![],
                        choices: vec![boardcraft_client::StatusChoice {
                            key: "won".into(),
                            label: "Won".into(),
                            color: "#0073ea".into(),
                            state: 0,
                        }],
                    },
                    cx,
                );
            });
            mount(&table, saved, w, cx);
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.render_frame(cx);
            w.click("map-settings", cx);
            w.click("map-section-sort", cx);
            assert_eq!(w.find("map-settings-save").disabled(), Some(true));
            w.click("map-pending-sort-direction", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).draft.is_none());
            w.render_frame(cx);
            assert_eq!(
                w.find("map-pending-sort-direction").value(),
                Some("Descending")
            );
            assert_eq!(w.find("map-pending-sort-direction").expanded(), Some(false));
            let control = w.find("map-pending-sort-column").bounds();
            let trigger = w.within("map-pending-sort-column").find("input").bounds();
            assert!(
                control.center().x >= trigger.left()
                    && control.center().x <= trigger.right()
                    && control.center().y >= trigger.top()
                    && control.center().y <= trigger.bottom(),
                "pending column target {control:?} misses visible trigger {trigger:?}"
            );
            assert_ne!(w.find("map-pending-sort-column").disabled(), Some(true));
            w.click("map-pending-sort-column", cx);
            assert_eq!(w.find("map-pending-sort-column").expanded(), Some(true));
            w.press("home", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let draft = map.read(cx).settings_snapshot();
            assert_eq!(draft.sorts[0].column_id, "$name");
            assert_eq!(
                draft.sorts[0].direction,
                boardcraft_client::ViewSortDirection::Desc
            );
            w.click("map-new-sort", cx);
            assert_eq!(w.find("map-settings-save").disabled(), Some(true));
            w.click("map-section-columns", cx);
            assert_ne!(w.find("map-settings-save").disabled(), Some(true));
            assert_eq!(w.find("map-show-column-$name").disabled(), Some(true));
            w.click(format!("map-show-column-{}", Uuid::from_u128(500)), cx);
            w.click("map-width-and-order", cx);
            w.render_frame(cx);
            let width_control = w.find("map-width-$name").bounds();
            let width_editor = w.find_by_label("Width of Item").bounds();
            assert!(
                width_control.center().x >= width_editor.left()
                    && width_control.center().x <= width_editor.right()
                    && width_control.center().y >= width_editor.top()
                    && width_control.center().y <= width_editor.bottom(),
                "width target {width_control:?} misses numeric editor {width_editor:?}"
            );
            w.click("map-width-$name", cx);
            w.press("ctrl-a", cx);
            w.input("48", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx)
                    .settings_snapshot()
                    .column_widths
                    .iter()
                    .find(|width| width.column_id == "$name")
                    .map(|width| width.width),
                Some(48),
                "the numeric edit must commit before the next settings command"
            );
            w.click(format!("map-column-{}-left", Uuid::from_u128(501)), cx);
            w.click("map-section-groups", cx);
            w.click("map-group-by", cx);
            w.press("down", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let draft = map.read(cx).settings_snapshot();
            assert_eq!(draft.group_by_column_id, Some(Uuid::from_u128(502)));
            assert!(draft.collapsed_group_ids.is_empty());
            assert!(
                draft
                    .hidden_column_ids
                    .contains(&Uuid::from_u128(500).to_string())
            );
            assert_eq!(draft.column_order[0], "$name");
            assert_eq!(draft.column_order[1], Uuid::from_u128(501).to_string());
            assert_eq!(
                draft
                    .column_widths
                    .iter()
                    .find(|c| c.column_id == "$name")
                    .unwrap()
                    .width,
                48
            );
            w.click("map-show-empty-groups", cx);
            w.click("map-group-g-a", cx);
            w.click("map-section-filters", cx);
            w.click(format!("map-quick-text-{}", Uuid::from_u128(500)), cx);
            w.input("Brisbane", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(
                map.read(cx)
                    .settings_snapshot()
                    .filters
                    .iter()
                    .any(
                        |filter| filter.column_id == Uuid::from_u128(500).to_string()
                            && filter.values == ["Brisbane"]
                    )
            );
            assert!(
                w.try_find(format!("map-quick-{}-Brisbane", Uuid::from_u128(500)))
                    .is_none(),
                "Contains text is not an unavailable equality facet choice"
            );
            w.click("map-switch-filters", cx);
            w.click("map-root-filters-add-filter", cx);
            assert_eq!(
                map.read(cx).settings_snapshot().filters[1].column_id,
                "$name"
            );
            let bounds = w.find_by_label("Filter 2 column").bounds();
            w.pointer_down(bounds.center(), gpui_kit::MouseButton::Left, cx);
            w.pointer_up(bounds.center(), gpui_kit::MouseButton::Left, cx);
            w.press("down", cx);
            w.press("down", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx).settings_snapshot().filters[1].column_id,
                Uuid::from_u128(502).to_string()
            );
            let bounds = w.find_by_label("Filter 2 values").bounds();
            w.pointer_down(bounds.center(), gpui_kit::MouseButton::Left, cx);
            w.pointer_up(bounds.center(), gpui_kit::MouseButton::Left, cx);
            let bounds = w.find_by_label("Won").bounds();
            w.pointer_down(bounds.center(), gpui_kit::MouseButton::Left, cx);
            w.pointer_up(bounds.center(), gpui_kit::MouseButton::Left, cx);
            w.press("escape", cx);
            w.click("map-new-expression", cx);
            w.click("map-section-person", cx);
            w.click(format!("map-quick-{}-me", Uuid::from_u128(503)), cx);
            w.click("map-section-settings", cx);
            w.click("map-location-column", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let draft = map.read(cx).settings_snapshot();
            assert_eq!(draft.location_column_id, Some(Uuid::from_u128(501)));
            assert_eq!(draft.sorts.len(), 1);
            assert!(draft.show_empty_groups);
            assert_eq!(draft.group_ids, ["g-b"]);
            assert!(draft.filter_group.is_some());
            assert!(
                draft
                    .filters
                    .iter()
                    .any(|f| f.column_id == Uuid::from_u128(503).to_string() && f.current_user)
            );
            assert_eq!(map.read(cx).points().len(), 1);
            w.click("map-settings-apply", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click("map-settings", cx);
            w.click("map-section-sort", cx);
            assert!(w.try_find("map-pending-sort-remove").is_none());
            w.click("map-save-as-new", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let mut identity = None;
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            identity = settings.read(cx).editors.new_view;
            assert!(identity.is_some());
            assert!(settings.read(cx).error.is_some());
            assert!(map.read(cx).draft.is_some());
            w.click("map-save-as-new", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, _, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert_eq!(settings.read(cx).editors.new_view, identity);
            assert_eq!(map.read(cx).view.id, Uuid::from_u128(901));
            assert_eq!(
                map.read(cx)
                    .settings_snapshot()
                    .column_widths
                    .iter()
                    .find(|c| c.column_id == "$name")
                    .unwrap()
                    .width,
                48
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_location_preview_survives_close_and_failed_save_until_discard(cx: &mut TestAppContext) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            mount_locations(&table, w, cx);
            w.render_frame(cx);
            w.click("map-settings", cx);
            assert_eq!(
                w.find("map-settings-save").label(),
                Some("Save to this view")
            );
            assert_eq!(w.find("map-settings-save").disabled(), Some(true));
            assert_eq!(w.find("map-settings-clear").disabled(), Some(true));
            w.click("map-location-column", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        // Kit commits Select through defer_in; let its normal event finish.
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx)
                    .settings
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .location
                    .read(cx)
                    .selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                Some(Uuid::from_u128(501))
            );
            assert_eq!(
                map.read(cx)
                    .view
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
            w.press("escape", cx);
            assert!(map.read(cx).settings.is_none());
            w.click("map-settings", cx);
            assert_eq!(
                map.read(cx)
                    .settings
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .location
                    .read(cx)
                    .selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            w.click("map-settings-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert!(settings.read(cx).error.is_some());
            assert_eq!(
                settings.read(cx).location.read(cx).selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            w.click("map-location-column", cx);
            w.press("up", cx);
            w.press("up", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert_eq!(
                settings.read(cx).location.read(cx).selected_value(),
                Some(&None)
            );
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                None
            );
            w.render_frame(cx);
            assert_ne!(w.find("map-settings-save").disabled(), Some(true));
            w.click("map-settings-save", cx);
            assert!(settings.read(cx).saving);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert_eq!(
                settings.read(cx).error.as_deref(),
                Some("Could not save view settings. Your settings are kept. Try again.")
            );
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                None
            );
            assert_eq!(
                map.read(cx)
                    .view
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
            w.click("map-settings-discard", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, _, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).draft.is_none());
            assert!(map.read(cx).settings.is_none());
            assert_eq!(
                map.read(cx)
                    .view
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_settings_allow_saving_an_unavailable_draft_and_restore_its_location_choices(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            mount_locations(&table, w, cx);
            w.render_frame(cx);
            choose_venue(w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                Some(Uuid::from_u128(501))
            );
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let mut settings_identity = None;
        cx.update_window(handle, |_, w, cx| {
            let mut columns = table.read(cx).columns.accepted.clone().unwrap();
            columns.columns[0].title = "Renamed office".into();
            let mut created = columns.columns[0].clone();
            created.id = Uuid::from_u128(502);
            created.title = "New location".into();
            created.position = 1;
            let mut inactive = created.clone();
            inactive.id = Uuid::from_u128(503);
            inactive.title = "Inactive location".into();
            columns.hidden_columns.append(&mut columns.columns);
            columns.hidden_columns.push(inactive);
            columns.columns.push(created);
            let binding = crate::session::Session::with_column_snapshot_for_tests(
                table.read(cx).read.clone(),
                columns,
            );
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, _| map.binding = binding);
            w.render_frame(cx);
            w.click("map-settings", cx);
            settings_identity = map.read(cx).settings.clone();
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert_eq!(settings_identity.as_ref(), Some(&settings));
            let settings = settings.read(cx);
            assert!(
                settings
                    .choices
                    .iter()
                    .any(|choice| choice.id == Some(Uuid::from_u128(500)) && !choice.available)
            );
            assert!(
                settings
                    .choices
                    .iter()
                    .any(|choice| choice.id == Some(Uuid::from_u128(502))
                        && choice.title == "New location"
                        && choice.available)
            );
            assert!(
                settings
                    .choices
                    .iter()
                    .any(|choice| choice.id == Some(Uuid::from_u128(501)) && !choice.available)
            );
            assert_eq!(
                settings.location.read(cx).selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                Some(Uuid::from_u128(501))
            );
            assert_eq!(
                settings
                    .accepted
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
            assert!(
                !settings
                    .choices
                    .iter()
                    .any(|choice| choice.id == Some(Uuid::from_u128(503)))
            );
            w.render_frame(cx);
            assert_eq!(
                w.find("map-location-column").value(),
                Some("Unavailable Location column")
            );
            assert_ne!(w.find("map-settings-save").disabled(), Some(true));
            w.click("map-settings-save", cx);
            assert!(map.read(cx).settings.as_ref().unwrap().read(cx).saving);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert_eq!(
                settings.read(cx).error.as_deref(),
                Some("Could not save view settings. Your settings are kept. Try again.")
            );
            assert_eq!(
                settings.read(cx).location.read(cx).selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                Some(Uuid::from_u128(501))
            );
            assert_eq!(
                map.read(cx)
                    .view
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let mut columns = table.read(cx).columns.accepted.clone().unwrap();
            columns.columns[0].title = "Restored office".into();
            columns.columns[1].title = "Restored venue".into();
            let binding = crate::session::Session::with_column_snapshot_for_tests(
                table.read(cx).read.clone(),
                columns,
            );
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, _| map.binding = binding);
            w.render_frame(cx);
            w.click("map-settings", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            let settings = settings.read(cx);
            assert!(settings.location_available(Some(Uuid::from_u128(500))));
            assert!(settings.location_available(Some(Uuid::from_u128(501))));
            assert_eq!(
                settings.location.read(cx).selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            assert_eq!(
                settings
                    .accepted
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                Some(Uuid::from_u128(501))
            );
            w.render_frame(cx);
            assert_eq!(
                w.find("map-location-column").value(),
                Some("Restored venue")
            );
            assert_ne!(w.find("map-settings-save").disabled(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_settings_keep_an_inactive_saved_location_until_it_is_restored(cx: &mut TestAppContext) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            let saved = mount_locations(&table, w, cx);
            let mut columns = table.read(cx).columns.accepted.clone().unwrap();
            let inactive = columns.columns.remove(0);
            columns.hidden_columns.push(inactive);
            table.update(cx, |table, _| {
                table.columns.accepted = Some(columns.clone())
            });
            mount(&table, saved, w, cx);
            let binding = crate::session::Session::with_column_snapshot_for_tests(
                table.read(cx).read.clone(),
                columns,
            );
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, _| map.binding = binding);
            w.render_frame(cx);
            w.click("map-settings", cx);
            let settings = map.read(cx).settings.clone().unwrap();
            assert!(
                !settings
                    .read(cx)
                    .location_available(Some(Uuid::from_u128(500)))
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert_eq!(
                settings
                    .read(cx)
                    .accepted
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
            assert_eq!(
                settings.read(cx).location.read(cx).selected_value(),
                Some(&Some(Uuid::from_u128(500)))
            );
            assert!(map.read(cx).draft.is_none());
            w.render_frame(cx);
            assert_eq!(
                w.find("map-location-column").value(),
                Some("Unavailable Location column")
            );
            assert_eq!(w.find("map-settings-save").disabled(), Some(true));
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let mut columns = table.read(cx).columns.accepted.clone().unwrap();
            let mut restored = columns.hidden_columns.remove(0);
            restored.title = "Restored office".into();
            columns.columns.push(restored);
            let binding = crate::session::Session::with_column_snapshot_for_tests(
                table.read(cx).read.clone(),
                columns,
            );
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, _| map.binding = binding);
            w.render_frame(cx);
            w.click("map-settings", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert!(
                settings
                    .read(cx)
                    .location_available(Some(Uuid::from_u128(500)))
            );
            assert_eq!(
                settings
                    .read(cx)
                    .accepted
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
            assert_eq!(
                settings.read(cx).location.read(cx).selected_value(),
                Some(&Some(Uuid::from_u128(500)))
            );
            assert!(map.read(cx).draft.is_none());
            w.render_frame(cx);
            assert_eq!(
                w.find("map-location-column").value(),
                Some("Restored office")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn editable_shared_map_previews_a_personal_draft_without_changing_its_scope(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            let mut saved = mount_locations(&table, w, cx);
            saved.owner = Uuid::from_u128(700);
            mount(&table, saved, w, cx);
            w.render_frame(cx);
            choose_venue(w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert!(settings.read(cx).writable);
            assert!(settings.read(cx).accepted.shared);
            assert!(map.read(cx).view.shared);
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                Some(Uuid::from_u128(501))
            );
            assert_ne!(w.find("map-settings-save").disabled(), Some(true));
            w.click("map-settings-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, _, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            assert!(settings.read(cx).accepted.shared);
            assert!(map.read(cx).view.shared);
            assert!(map.read(cx).draft.is_some());
            assert!(settings.read(cx).error.is_some());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_location_draft_reopens_on_the_same_account_and_view(cx: &mut TestAppContext) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut saved = None;
        cx.update_window(handle, |_, w, cx| {
            let mut imported = mount_locations(&table, w, cx);
            imported.settings.as_mut().unwrap().configuration_note =
                Some("Review imported location settings".into());
            mount(&table, imported.clone(), w, cx);
            saved = Some(imported);
            w.render_frame(cx);
            choose_venue(w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx)
                    .settings
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .location
                    .read(cx)
                    .selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            assert!(map.read(cx).draft.is_some());
            assert_eq!(
                map.read(cx).configuration_note().as_deref(),
                Some("Review imported location settings")
            );
            w.render_frame(cx);
            assert_eq!(w.find("map-configuration-reviewed").checked(), Some(false));
            w.click("map-configuration-reviewed", cx);
            assert!(map.read(cx).configuration_note().is_none());
            assert!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .configuration_note
                    .is_none()
            );
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.mount_saved_view(saved.as_ref().unwrap(), None, None, w, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                Some(Uuid::from_u128(501))
            );
            assert_eq!(map.read(cx).draft.as_ref().unwrap().revision, 1);
            assert!(map.read(cx).configuration_note().is_none());
            w.render_frame(cx);
            w.click("map-settings", cx);
            assert_eq!(
                map.read(cx)
                    .settings
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .location
                    .read(cx)
                    .selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            assert!(w.try_find("map-configuration-reviewed").is_none());
            w.click("map-settings-discard", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).draft.is_none());
            assert_eq!(
                map.read(cx).configuration_note().as_deref(),
                Some("Review imported location settings")
            );
            w.render_frame(cx);
            w.click("map-settings", cx);
            assert_eq!(w.find("map-configuration-reviewed").checked(), Some(false));
        })
        .unwrap();
    }

    #[test]
    fn map_camera_projection_roundtrips_longitude_for_fit_and_pan() {
        for zoom in [0., 1., 6., 6.25, 12.75, 15., 19.] {
            for (longitude, latitude) in [
                (153.026, -27.47),
                (-73.985, 40.748),
                (0., 0.),
                (-179.9, 84.9),
                (179.9, -84.9),
            ] {
                let (x, y) = super::offline::project(longitude, latitude, zoom);
                let (actual_longitude, actual_latitude) = super::unproject(x, y, zoom);
                assert!((actual_longitude - longitude).abs() < 0.000_001);
                assert!((actual_latitude - latitude).abs() < 0.000_001);
            }
        }
        let customer = point_value(1, "-27.470500", "153.026000");
        let camera = fit_camera(&[&customer], 800., 500., 28., 15).unwrap();
        assert!((camera.longitude - 153.026).abs() < 0.000_001);
        assert!((camera.latitude + 27.4705).abs() < 0.000_001);
    }

    #[test]
    fn map_clusters_keep_colocated_identities_and_fit_clamps_only_display_latitude() {
        let points = vec![
            point_value(1, "-27.47", "153.026"),
            point_value(2, "-27.47", "153.026"),
        ];
        let buckets = clusters(&points, 19.);
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].ids, [Uuid::from_u128(1), Uuid::from_u128(2)]);
        let polar = point_value(3, "90.0000", "180.0000");
        let camera = fit_camera(&[&polar], 800., 500., 28., 15).unwrap();
        assert!(camera.latitude <= super::MAX_LATITUDE);
        assert_eq!(camera.zoom, 15.);
        assert_eq!(polar.latitude, "90.0000");
    }

    #[gpui_kit::test]
    fn map_pinch_claims_fractional_phases_tracks_the_anchor_and_freezes_clusters(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{InputEvent as _, PinchEvent, TouchPhase};
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, cx| {
                map.accept_report(
                    map.generation,
                    Ok(report(vec![
                        point_value(1, "-27.470500", "153.025500"),
                        point_value(2, "-27.470500", "153.026500"),
                    ])),
                    w,
                    cx,
                )
            });
            for _ in 0..5 {
                w.click("map-zoom-out", cx);
            }
            w.render_frame(cx);
            assert_eq!(map.read(cx).camera.zoom, 10.);
            assert!(
                w.try_find(format!("map-pin-{}", Uuid::from_u128(2)))
                    .is_none()
            );
            // Center the cluster exactly on the camera, so pixel-rounded pin bounds
            // do not amplify a subpixel picking error through the 256x scale change.
            let anchor = w.find("board-map-canvas").bounds().center();
            let result = w.dispatch_event(
                PinchEvent {
                    position: anchor,
                    delta: 0.25,
                    phase: TouchPhase::Started,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            assert!(result.default_prevented);
            assert!(map.read(cx).pinch.is_some());
            assert!(map.read(cx).camera.zoom > 10. && map.read(cx).camera.zoom < 11.);
            w.render_frame(cx);
            let pin = w
                .find(format!("map-pin-{}", Uuid::from_u128(1)))
                .bounds()
                .center();
            assert!((pin.x - anchor.x).abs() < px(1.) && (pin.y - anchor.y).abs() < px(1.));
            let centroid = anchor + point(px(40.), px(-25.));
            w.dispatch_event(
                PinchEvent {
                    position: centroid,
                    delta: 255.,
                    phase: TouchPhase::Moved,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.render_frame(cx);
            assert!(map.read(cx).camera.zoom.fract() > 0.);
            assert_eq!(
                clusters(map.read(cx).points(), map.read(cx).camera.zoom).len(),
                2
            );
            assert!(
                w.try_find(format!("map-pin-{}", Uuid::from_u128(2)))
                    .is_none(),
                "membership must stay clustered until pinch ends"
            );
            let pin = w
                .find(format!("map-pin-{}", Uuid::from_u128(1)))
                .bounds()
                .center();
            assert!(
                (pin.x - centroid.x).abs() < px(1.) && (pin.y - centroid.y).abs() < px(1.),
                "pin {pin:?}, centroid {centroid:?}, camera {:?}",
                map.read(cx).camera
            );
            w.dispatch_event(
                PinchEvent {
                    position: centroid,
                    delta: 0.5,
                    phase: TouchPhase::Ended,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.render_frame(cx);
            assert_eq!(map.read(cx).camera.zoom, 19.);
            assert!(map.read(cx).pinch.is_none());
            assert!(
                w.try_find(format!("map-pin-{}", Uuid::from_u128(2)))
                    .is_some()
            );
            let center = w.find("board-map-canvas").bounds().center();
            let before = map.read(cx).camera;
            w.dispatch_event(
                PinchEvent {
                    position: center,
                    delta: 1.,
                    phase: TouchPhase::Started,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            assert!(
                map.read(cx).camera.zoom > 19.,
                "pinching can temporarily exceed the zoom limit"
            );
            let bounced = map.read(cx).camera;
            w.dispatch_event(
                PinchEvent {
                    position: center,
                    delta: 0.,
                    phase: TouchPhase::Ended,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(map.read(cx).camera.zoom, 19.);
            assert_eq!(map.read(cx).camera.longitude, bounced.longitude);
            assert_eq!(map.read(cx).camera.latitude, bounced.latitude);
            let before_cancel = map.read(cx).camera;
            w.dispatch_event(
                PinchEvent {
                    position: center,
                    delta: -0.25,
                    phase: TouchPhase::Started,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                PinchEvent {
                    position: center + point(px(10.), px(15.)),
                    delta: -0.2,
                    phase: TouchPhase::Moved,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            assert_ne!(map.read(cx).camera, before_cancel);
            let cancelled = map.read(cx).camera;
            w.dispatch_event(
                PinchEvent {
                    position: center,
                    delta: f32::NAN,
                    phase: TouchPhase::Cancelled,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            let snapped = map.read(cx).camera;
            assert_eq!(snapped.longitude, cancelled.longitude);
            assert_eq!(snapped.latitude, cancelled.latitude);
            assert_eq!(snapped.zoom, cancelled.zoom.round().clamp(1., 19.));
            assert!(map.read(cx).pinch.is_none());
            for delta in [f32::NAN, f32::INFINITY, -1.] {
                w.dispatch_event(
                    PinchEvent {
                        position: center,
                        delta,
                        phase: TouchPhase::Started,
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
                assert!(map.read(cx).pinch.is_none());
                assert_eq!(map.read(cx).camera, snapped);
            }
            assert_eq!(before.zoom, 19.);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_dock_overlays_safe_area_and_preview_discard_save_keep_the_camera(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(820.)));
        cx.update_window(handle, |_, w, cx| {
            mount_locations(&table, w, cx);
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.set_safe_bottom(px(34.), cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let mut camera = None;
        let mut viewport = None;
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click("map-zoom-out", cx);
            w.click("map-zoom-out", cx);
            let bounds = w.find("board-map-canvas").bounds();
            let start = point(
                bounds.left() + bounds.size.width * 0.8,
                bounds.top() + bounds.size.height * 0.7,
            );
            w.drag(start, start + point(px(25.), px(20.)), cx);
            let map = table.read(cx).map_view.clone().unwrap();
            camera = Some(map.read(cx).camera);
            viewport = Some(bounds);
            let overlay = w.find("map-find-dock-overlay").bounds();
            assert_eq!(
                overlay.bottom(),
                w.find("content-scroll").bounds().bottom() - px(34.)
            );
            table.update(cx, |table, cx| table.set_dock_visible(false, cx));
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(w.find("board-map-canvas").bounds(), viewport.unwrap());
            assert_eq!(map.read(cx).camera, camera.unwrap());
            table.update(cx, |table, cx| table.set_dock_visible(true, cx));
            w.render_frame(cx);
            choose_venue(w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).draft.is_some());
            assert_eq!(
                w.find("board-map-canvas").bounds().size,
                viewport.unwrap().size
            );
            assert_eq!(map.read(cx).camera, camera.unwrap());
            assert!(w.try_find("map-view-match-summary").is_none());
            w.click("map-settings-discard", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                w.find("board-map-canvas").bounds().size,
                viewport.unwrap().size
            );
            assert_eq!(map.read(cx).camera, camera.unwrap());
            map.update(cx, |map, cx| {
                let saved = map.view.clone();
                map.accept_saved(saved, w, cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(map.read(cx).camera, camera.unwrap());
        })
        .unwrap();
        cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(980.)));
        cx.update_window(handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert_ne!(
                w.find("board-map-canvas").bounds().size,
                viewport.unwrap().size
            );
            assert_eq!(
                map.read(cx).camera.zoom,
                15.,
                "the map refits when its bounds change"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_inertia_reaches_the_projected_endpoint_and_stops_for_controls(cx: &mut TestAppContext) {
        use super::{Camera, offline};
        use gpui_kit::{Pixels, Point, TouchPhase, Window};
        use std::time::Duration;
        fn touch(
            phase: TouchPhase,
            position: Point<Pixels>,
            w: &mut Window,
            cx: &mut gpui_kit::App,
        ) {
            timed_touch(phase, position, None, w, cx);
        }
        fn timed_touch(
            phase: TouchPhase,
            position: Point<Pixels>,
            timestamp: Option<Duration>,
            w: &mut Window,
            cx: &mut gpui_kit::App,
        ) {
            w.dispatch_event(
                gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                    id: gpui_kit::TouchId(92),
                    phase,
                    position,
                    predicted_position: None,
                    force: None,
                    timestamp,
                }),
                cx,
            );
            w.render_frame(cx);
        }
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut start = Point::default();
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            w.render_frame(cx);
            let bounds = w.find("board-map-canvas").bounds();
            start = point(
                bounds.left() + bounds.size.width * 0.7,
                bounds.top() + bounds.size.height * 0.7,
            );
            touch(TouchPhase::Started, start, w, cx);
        })
        .unwrap();
        for distance in [20., 60.] {
            cx.background_executor
                .advance_clock(Duration::from_millis(20));
            cx.update_window(handle, |_, w, cx| {
                touch(
                    TouchPhase::Moved,
                    start + point(px(distance), px(0.)),
                    w,
                    cx,
                )
            })
            .unwrap();
        }
        let mut released = Camera::default();
        cx.update_window(handle, |_, w, cx| {
            touch(TouchPhase::Ended, start + point(px(60.), px(0.)), w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            released = map.read(cx).camera;
            assert!(map.read(cx).inertia.is_some());
        })
        .unwrap();
        cx.background_executor
            .advance_clock(Duration::from_millis(100));
        cx.update_window(handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(
                map.read(cx).camera.longitude < released.longitude,
                "the map continues in the finger's direction after release"
            );
            assert!(map.read(cx).inertia.is_some());
        })
        .unwrap();
        cx.background_executor.advance_clock(Duration::from_secs(1));
        cx.update_window(handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            let camera = map.read(cx).camera;
            let origin = offline::project(released.longitude, released.latitude, released.zoom);
            let endpoint = offline::project(camera.longitude, camera.latitude, camera.zoom);
            assert!(
                (endpoint.0 - (origin.0 - 118.)).abs() < 0.001,
                "the 40px/20ms release travels another 118px"
            );
            assert!((endpoint.1 - origin.1).abs() < 0.001);
            assert_eq!(camera.zoom, released.zoom);
            assert!(map.read(cx).inertia.is_none());
            touch(TouchPhase::Started, start, w, cx);
        })
        .unwrap();
        for distance in [20., 60.] {
            cx.background_executor
                .advance_clock(Duration::from_millis(20));
            cx.update_window(handle, |_, w, cx| {
                touch(
                    TouchPhase::Moved,
                    start + point(px(distance), px(0.)),
                    w,
                    cx,
                )
            })
            .unwrap();
        }
        let mut interrupted = Camera::default();
        cx.update_window(handle, |_, w, cx| {
            touch(TouchPhase::Ended, start + point(px(60.), px(0.)), w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).inertia.is_some());
            let button = w.find("map-zoom-in").bounds().center();
            touch(TouchPhase::Started, button, w, cx);
            touch(TouchPhase::Ended, button, w, cx);
            interrupted = map.read(cx).camera;
            assert_eq!(interrupted.zoom, released.zoom + 1.);
            assert!(map.read(cx).inertia.is_none());
            assert!(map.read(cx).dragging.is_none());
        })
        .unwrap();
        cx.background_executor.advance_clock(Duration::from_secs(1));
        cx.update_window(handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx).camera,
                interrupted,
                "the stale animation cannot overwrite the zoom command"
            );
            touch(TouchPhase::Started, start, w, cx);
        })
        .unwrap();
        for distance in [20., 60.] {
            cx.background_executor
                .advance_clock(Duration::from_millis(20));
            cx.update_window(handle, |_, w, cx| {
                touch(
                    TouchPhase::Moved,
                    start + point(px(distance), px(0.)),
                    w,
                    cx,
                )
            })
            .unwrap();
        }
        cx.update_window(handle, |_, w, cx| {
            touch(TouchPhase::Cancelled, start + point(px(60.), px(0.)), w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            interrupted = map.read(cx).camera;
            assert!(map.read(cx).inertia.is_none());
        })
        .unwrap();
        cx.background_executor.advance_clock(Duration::from_secs(1));
        cx.update_window(handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(map.read(cx).camera, interrupted);
            touch(TouchPhase::Started, start, w, cx);
            touch(TouchPhase::Ended, start, w, cx);
            assert!(
                map.read(cx).inertia.is_none(),
                "a stationary tap does not launch momentum"
            );
        })
        .unwrap();
        for microseconds in [0, 400] {
            cx.update_window(handle, |_, w, cx| {
                touch(TouchPhase::Started, start, w, cx);
                touch(TouchPhase::Moved, start + point(px(20.), px(0.)), w, cx);
            })
            .unwrap();
            cx.background_executor
                .advance_clock(Duration::from_micros(microseconds));
            cx.update_window(handle, |_, w, cx| {
                touch(TouchPhase::Moved, start + point(px(60.), px(0.)), w, cx);
                touch(TouchPhase::Ended, start + point(px(60.), px(0.)), w, cx);
                let map = table.read(cx).map_view.clone().unwrap();
                assert!(
                    map.read(cx).inertia.is_none(),
                    "batched contacts within one millisecond do not launch a fling"
                );
                interrupted = map.read(cx).camera;
            })
            .unwrap();
            cx.background_executor.advance_clock(Duration::from_secs(1));
            cx.update_window(handle, |_, w, cx| {
                w.simulate_next_frame(cx);
                w.render_frame(cx);
                let map = table.read(cx).map_view.clone().unwrap();
                assert_eq!(map.read(cx).camera, interrupted);
            })
            .unwrap();
        }
        // Motion samples can queue while drawing. Their physical20ms interval
        // must survive delivery500ms late and only1ms apart on the UI thread.
        cx.background_executor
            .advance_clock(Duration::from_millis(500));
        cx.update_window(handle, |_, w, cx| {
            timed_touch(TouchPhase::Started, start, Some(Duration::ZERO), w, cx);
            timed_touch(
                TouchPhase::Moved,
                start + point(px(20.), px(0.)),
                Some(Duration::from_millis(20)),
                w,
                cx,
            );
            cx.background_executor()
                .advance_clock(Duration::from_millis(1));
            timed_touch(
                TouchPhase::Moved,
                start + point(px(60.), px(0.)),
                Some(Duration::from_millis(40)),
                w,
                cx,
            );
            cx.background_executor()
                .advance_clock(Duration::from_millis(1));
            timed_touch(
                TouchPhase::Ended,
                start + point(px(60.), px(0.)),
                Some(Duration::from_millis(50)),
                w,
                cx,
            );
            let map = table.read(cx).map_view.clone().unwrap();
            released = map.read(cx).camera;
            assert!(
                map.read(cx).inertia.is_some(),
                "delayed delivery must keep real physical flick momentum"
            );
        })
        .unwrap();
        cx.background_executor.advance_clock(Duration::from_secs(1));
        cx.update_window(handle, |_,w,cx| {
            w.simulate_next_frame(cx);w.render_frame(cx);
            let map=table.read(cx).map_view.clone().unwrap();
            let camera=map.read(cx).camera;
            let origin=offline::project(released.longitude,released.latitude,released.zoom);
            let endpoint=offline::project(camera.longitude,camera.latitude,camera.zoom);
            assert!((endpoint.0-(origin.0-118.)).abs()<0.001,"delivery compression must not turn the same40px/20ms physical velocity into globe-spinning momentum");
            assert!(map.read(cx).inertia.is_none());
        }).unwrap();
        // Missing or regressing clocks, or a physical pause before release,
        // keep the actual pan and do not invent momentum from dispatch timing.
        for times in [
            [Some(0), Some(20), None, Some(50)],
            [Some(0), Some(20), Some(40), None],
            [None, Some(20), Some(40), Some(50)],
            [Some(0), Some(40), Some(20), Some(50)],
            [Some(0), Some(20), Some(40), Some(30)],
            [Some(0), Some(20), Some(40), Some(250)],
        ] {
            cx.update_window(handle, |_, w, cx| {
                let map = table.read(cx).map_view.clone().unwrap();
                let before = map.read(cx).camera;
                for (phase, distance, time) in [
                    (TouchPhase::Started, 0., times[0]),
                    (TouchPhase::Moved, 20., times[1]),
                    (TouchPhase::Moved, 60., times[2]),
                    (TouchPhase::Ended, 60., times[3]),
                ] {
                    timed_touch(
                        phase,
                        start + point(px(distance), px(0.)),
                        time.map(Duration::from_millis),
                        w,
                        cx,
                    );
                }
                interrupted = map.read(cx).camera;
                let before = offline::project(before.longitude, before.latitude, before.zoom);
                let after = offline::project(
                    interrupted.longitude,
                    interrupted.latitude,
                    interrupted.zoom,
                );
                assert!(
                    (after.0 - (before.0 - 60.)).abs() < 0.001,
                    "an unusable clock must preserve the pan"
                );
                assert!(
                    map.read(cx).inertia.is_none(),
                    "unusable or stale physical release must not fling: {times:?}"
                );
            })
            .unwrap();
            cx.background_executor.advance_clock(Duration::from_secs(1));
            cx.update_window(handle, |_, w, cx| {
                w.simulate_next_frame(cx);
                w.render_frame(cx);
                let map = table.read(cx).map_view.clone().unwrap();
                assert_eq!(map.read(cx).camera, interrupted);
            })
            .unwrap();
        }
        for cancel in [true, false] {
            cx.update_window(handle, |_, w, cx| {
                timed_touch(TouchPhase::Started, start, Some(Duration::ZERO), w, cx);
                timed_touch(
                    TouchPhase::Moved,
                    start + point(px(20.), px(0.)),
                    Some(Duration::from_millis(20)),
                    w,
                    cx,
                );
                timed_touch(
                    TouchPhase::Moved,
                    start + point(px(60.), px(0.)),
                    Some(Duration::from_millis(40)),
                    w,
                    cx,
                );
                let map = table.read(cx).map_view.clone().unwrap();
                if cancel {
                    timed_touch(
                        TouchPhase::Cancelled,
                        start + point(px(60.), px(0.)),
                        Some(Duration::from_millis(50)),
                        w,
                        cx,
                    );
                } else {
                    timed_touch(
                        TouchPhase::Ended,
                        start + point(px(60.), px(0.)),
                        Some(Duration::from_millis(50)),
                        w,
                        cx,
                    );
                    assert!(map.read(cx).inertia.is_some());
                    let zoom = map.read(cx).camera.zoom;
                    let button = w.find("map-zoom-in").bounds().center();
                    timed_touch(
                        TouchPhase::Started,
                        button,
                        Some(Duration::from_millis(60)),
                        w,
                        cx,
                    );
                    timed_touch(
                        TouchPhase::Ended,
                        button,
                        Some(Duration::from_millis(70)),
                        w,
                        cx,
                    );
                    assert_eq!(map.read(cx).camera.zoom, zoom + 1.);
                }
                interrupted = map.read(cx).camera;
                assert!(map.read(cx).inertia.is_none());
            })
            .unwrap();
            cx.background_executor.advance_clock(Duration::from_secs(1));
            cx.update_window(handle, |_, w, cx| {
                w.simulate_next_frame(cx);
                w.render_frame(cx);
                let map = table.read(cx).map_view.clone().unwrap();
                assert_eq!(
                    map.read(cx).camera,
                    interrupted,
                    "cancel/control must interrupt physical-time momentum"
                );
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn map_pointer_shift_box_and_double_tap_zoom_the_camera(cx: &mut TestAppContext) {
        use gpui_kit::{InputEvent, Modifiers, MouseDownEvent, MouseMoveEvent};
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            let bounds = w.find("board-map-canvas").bounds();
            let position =
                bounds.center() + point(bounds.size.width * 0.25, bounds.size.height * 0.2);
            let anchor = |camera: super::Camera| {
                let center =
                    super::offline::project(camera.longitude, camera.latitude, camera.zoom);
                super::unproject(
                    center.0 + f64::from(position.x - bounds.center().x),
                    center.1 + f64::from(position.y - bounds.center().y),
                    camera.zoom,
                )
            };
            let before = map.read(cx).camera;
            w.dispatch_event(
                MouseDownEvent {
                    button: gpui_kit::MouseButton::Left,
                    position,
                    click_count: 2,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.pointer_up(position, gpui_kit::MouseButton::Left, cx);
            assert_eq!(map.read(cx).camera.zoom, before.zoom + 1.);
            let after = anchor(map.read(cx).camera);
            let expected = anchor(before);
            assert!(
                (after.0 - expected.0).abs() < 0.0000001
                    && (after.1 - expected.1).abs() < 0.0000001
            );
            w.dispatch_event(
                MouseDownEvent {
                    button: gpui_kit::MouseButton::Left,
                    position,
                    click_count: 2,
                    modifiers: Modifiers {
                        shift: true,
                        ..Default::default()
                    },
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.pointer_up(position, gpui_kit::MouseButton::Left, cx);
            assert_eq!(map.read(cx).camera.zoom, before.zoom);
            w.press("shift-=", cx);
            assert_eq!(map.read(cx).camera.zoom, before.zoom + 3.);
            let camera = map.read(cx).camera;
            w.press("shift-left", cx);
            let a = super::offline::project(camera.longitude, camera.latitude, camera.zoom);
            let b = super::offline::project(
                map.read(cx).camera.longitude,
                map.read(cx).camera.latitude,
                camera.zoom,
            );
            assert!((a.0 - b.0 - 240.).abs() < 0.0000001);
            w.press("shift--", cx);
            assert_eq!(map.read(cx).camera.zoom, before.zoom);
            let start = bounds.origin + point(bounds.size.width * 0.2, bounds.size.height * 0.25);
            let end = bounds.origin + point(bounds.size.width * 0.7, bounds.size.height * 0.75);
            let box_start = |w: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                w.dispatch_event(
                    MouseDownEvent {
                        button: gpui_kit::MouseButton::Left,
                        position: start,
                        modifiers: Modifiers {
                            shift: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
                w.dispatch_event(
                    MouseMoveEvent {
                        position: end,
                        pressed_button: Some(gpui_kit::MouseButton::Left),
                        modifiers: Modifiers {
                            shift: true,
                            ..Default::default()
                        },
                    }
                    .to_platform_input(),
                    cx,
                );
            };
            let camera = map.read(cx).camera;
            box_start(w, cx);
            w.render_frame(cx);
            assert!(w.find("map-box-zoom").visible());
            assert_eq!(map.read(cx).camera, camera);
            w.press("escape", cx);
            w.pointer_up(end, gpui_kit::MouseButton::Left, cx);
            assert!(map.read(cx).box_zoom.is_none());
            assert_eq!(map.read(cx).camera, camera);
            box_start(w, cx);
            w.pointer_up(end, gpui_kit::MouseButton::Left, cx);
            assert!(map.read(cx).camera.zoom > camera.zoom);
            assert!(map.read(cx).box_zoom.is_none());
            let zoom = map.read(cx).camera.zoom;
            let tap = |w: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                for phase in [gpui_kit::TouchPhase::Started, gpui_kit::TouchPhase::Ended] {
                    w.dispatch_event(
                        gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                            id: gpui_kit::TouchId(94),
                            phase,
                            position,
                            predicted_position: None,
                            force: None,
                            timestamp: None,
                        }),
                        cx,
                    );
                }
            };
            w.render_frame(cx);
            tap(w, cx);
            assert_eq!(map.read(cx).camera.zoom, zoom);
            cx.background_executor()
                .advance_clock(std::time::Duration::from_millis(100));
            tap(w, cx);
            assert_eq!(map.read(cx).camera.zoom, zoom + 1.);
            tap(w, cx);
            assert_eq!(
                map.read(cx).camera.zoom,
                zoom + 1.,
                "a third tap does not trigger another double tap"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_initial_fit_uses_current_layout_across_pixel_rounding_and_report_order(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut rounded_more_than_half = false;
        let mut measured_heights = Vec::new();
        for (early, scale, height) in [
            (true, 0.75, 809.),
            (false, 0.75, 813.),
            (true, 1.25, 805.),
            (false, 0.75, 807.),
        ] {
            cx.simulate_window_scale_factor_change(handle, scale);
            cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(height)));
            cx.update_window(handle, |_,w,cx| {
                table.update(cx,|table,cx| {
                    table.set_presentation(UiPresentation::Mobile,cx);
                    table.mount_saved_view(&view(),None,None,w,cx);
                });
                let map=table.read(cx).map_view.clone().unwrap();
                map.update(cx,|map,cx| {
                    map.request=None;map.draft_request=None;map.draft_loading=false;
                    if early {
                        map.accept_report(map.generation,Ok(report(vec![point_value(1,"-27","152"),point_value(2,"-28","153"),point_value(3,"-28","152")])),w,cx);
                    }
                });
                w.render_frame(cx);
                assert!(!map.read(cx).fitted,"a canvas rendered before its parent height was measured must not fit the stale260px request");
            }).unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                let map = table.read(cx).map_view.clone().unwrap();
                if !early {
                    map.update(cx, |map, cx| {
                        map.accept_report(
                            map.generation,
                            Ok(report(vec![
                                point_value(1, "-27", "152"),
                                point_value(2, "-28", "153"),
                                point_value(3, "-28", "152"),
                            ])),
                            w,
                            cx,
                        )
                    });
                    w.render_frame(cx);
                }
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_,w,cx| {
                w.draw(cx).clear(cx);
                let map=table.read(cx).map_view.clone().unwrap();
                let map=map.read(cx);
                let viewport=map.viewport.unwrap();
                measured_heights.push((w.scale_factor(), viewport.size.height, map.canvas_height(w)));
                rounded_more_than_half |= (viewport.size.height-map.canvas_height(w)).abs()>px(0.5);
                assert!(map.fitted,"stored locations must fit automatically after current layout, whether the report arrived before or after it");
                assert!(map.camera.zoom>2.);
                for id in 1..=3 {
                    assert!(w.find(format!("map-pin-{}",Uuid::from_u128(id))).visible());
                }
            }).unwrap();
        }
        assert!(
            rounded_more_than_half,
            "the real layout fixture must exercise the former half-pixel admission failure: {measured_heights:?}"
        );
    }

    #[gpui_kit::test]
    fn map_first_report_loading_never_presents_an_empty_result(cx: &mut TestAppContext) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            let mut saved = view();
            saved.settings.as_mut().unwrap().configuration_note =
                Some("Review imported map settings.".into());
            table.update(cx, |table, cx| {
                table.mount_saved_view(&saved, None, None, w, cx)
            });
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, _| {
                map.request = None;
                map.draft_request = None;
                map.draft_loading = false;
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("map-loading-status").label(),
                Some("Loading charts…")
            );
            assert!(w.try_find("map-empty").is_none());
            assert!(w.try_find("map-location-count").is_none());
            assert!(w.try_find("map-location-details").is_none());
            assert!(w.try_find("map-matching-items").is_none());
            assert!(w.try_find("board-map-canvas").is_none());
            assert!(w.try_find("map-fit-all").is_none());
            assert!(w.find("map-view-configuration-note").visible());
            assert_eq!(
                w.find("map-saved-view-issue-0").label(),
                Some("Choose a Location column to configure this map.")
            );
            assert_eq!(
                w.find("map-saved-view-issue-1").label(),
                Some("Review imported map settings.")
            );
            assert!(
                w.find("map-saved-view-issues").bounds().bottom()
                    < w.find("map-loading-status").bounds().top()
            );
            map.update(cx, |map, cx| {
                map.accept_report(
                    map.generation,
                    Err(boardcraft_client::EditError::Transport),
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert!(w.find("map-view-configuration-note").visible());
            assert!(w.try_find("board-map-canvas").is_none());
            assert!(w.try_find("map-fit-all").is_none());
            map.update(cx, |map, cx| {
                map.error = None;
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("map-widget-unavailable").label(),
                Some("Chart data is unavailable.")
            );
            map.update(cx, |map, cx| {
                map.accept_report(map.generation, Ok(report(vec![])), w, cx)
            });
            w.render_frame(cx);
            assert!(w.try_find("map-empty").is_some());
            assert_eq!(
                w.find("map-matching-items").label(),
                Some("0 matching items")
            );
            w.click("map-settings", cx);
            w.click("map-configuration-reviewed", cx);
            w.render_frame(cx);
            assert!(map.read(cx).configuration_note().is_none());
            assert!(w.try_find("map-configuration-reviewed").is_none());
            assert_eq!(
                w.find("map-settings-saved-issue-0").label(),
                Some("Review imported map settings.")
            );
            assert_eq!(
                w.find("map-settings-saved-issue-1").label(),
                Some("Choose a Location column to configure this map.")
            );
            assert!(
                w.try_find("map-saved-view-issues").is_some(),
                "review only changes the personal preview, leaving accepted warnings until save"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_report_recovery_respects_permissions_and_fullscreen(cx: &mut TestAppContext) {
        for writable in [false, true] {
            let (handle, table) =
                crate::groups::tests::visit_titles(cx, writable, ["Ink", "Sketch"]);
            cx.update_window(handle, |_, w, cx| {
                mount(&table, view(), w, cx);
                let map = table.read(cx).map_view.clone().unwrap();
                map.update(cx, |map, cx| {
                    map.report
                        .as_mut()
                        .unwrap()
                        .issues
                        .push("Choose a Location column in Settings to configure this map.".into());
                    cx.notify();
                });
                w.render_frame(cx);
                assert!(w.find("map-widget-issues").visible());
                assert_eq!(w.try_find("map-open-settings").is_some(), writable);
                if writable {
                    w.click("map-open-settings", cx);
                    assert!(map.read(cx).settings.is_some());
                }
            })
            .unwrap();
            cx.run_until_parked();
            if writable {
                cx.update_window(handle, |_, w, cx| {
                    w.render_frame(cx);
                    assert!(w.find("map-settings-content").visible());
                    w.press("escape", cx);
                })
                .unwrap();
                cx.run_until_parked();
            }
            cx.update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                let map = table.read(cx).map_view.clone().unwrap();
                assert!(map.read(cx).settings.is_none());
                w.click("map-widget-menu", cx);
                w.press("down", cx);
                w.press("enter", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                assert!(w.try_find("map-widget-issues").is_some());
                assert!(w.try_find("map-open-settings").is_none());
                w.press("escape", cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn map_filter_preview_retains_selection_and_requested_detail_page(cx: &mut TestAppContext) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            w.click(format!("map-pin-{}", Uuid::from_u128(1)), cx);
            assert_eq!(map.read(cx).selected, [Uuid::from_u128(1)]);
            map.update(cx, |map, cx| {
                map.accept_report(
                    map.generation,
                    Ok(report(vec![point_value(2, "-28", "152")])),
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(map.read(cx).selected, [Uuid::from_u128(1)]);
            assert!(w.try_find("map-selection").is_none());
            assert_eq!(w.find("map-location-details").expanded(), Some(false));
            assert_eq!(
                w.find("map-location-details").label(),
                Some("Location details (1)")
            );
            map.update(cx, |map, cx| {
                map.accept_report(
                    map.generation,
                    Ok(report(vec![
                        point_value(1, "-27.47", "153.026"),
                        point_value(2, "-28", "152"),
                    ])),
                    w,
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(w.find("map-selection").label(), Some("Customer 1"));
            assert_eq!(w.find("map-location-details").expanded(), Some(true));
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-10000.))),
                cx,
            );
            w.click("map-show-all", cx);
            let points: Vec<_> = (1..=301)
                .map(|id| point_value(id, "-27.47", "153.026"))
                .collect();
            map.update(cx, |map, cx| {
                map.accept_report(map.generation, Ok(report(points.clone())), w, cx)
            });
            w.render_frame(cx);
            w.click("map-location-details", cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-10000.))),
                cx,
            );
            w.click("map-details-next", cx);
            w.click("map-details-next", cx);
            assert_eq!(w.find("map-details-page").label(), Some("Page 3 of 4"));
            map.update(cx, |map, cx| {
                map.accept_report(map.generation, Ok(report(points[..101].to_vec())), w, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find("map-details-page").label(), Some("Page 2 of 2"));
            assert_eq!(
                map.read(cx).page,
                2,
                "preview clamps displayed page without overwriting the requested page"
            );
            map.update(cx, |map, cx| {
                map.accept_report(map.generation, Ok(report(points.clone())), w, cx)
            });
            w.render_frame(cx);
            assert_eq!(w.find("map-details-page").label(), Some("Page 3 of 4"));
            map.update(cx, |map, cx| {
                map.accept_report(map.generation, Ok(report(points[..101].to_vec())), w, cx)
            });
            w.render_frame(cx);
            w.click("map-details-previous", cx);
            assert_eq!(w.find("map-details-page").label(), Some("Page 1 of 2"));
            assert_eq!(
                map.read(cx).page,
                0,
                "Previous starts from the currently displayed page"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_item_links_keep_plain_navigation_and_preserve_modified_activation(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{
            Modifiers, MouseButton, PlatformInput, TouchEvent, TouchId, TouchPhase,
            test::ClickOptions,
        };
        use std::{cell::RefCell, rc::Rc};
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let external = Rc::new(RefCell::new(Vec::new()));
        let plain = opened.clone();
        let aux = external.clone();
        let _plain = cx.update(|cx| {
            cx.subscribe(
                &table,
                move |_, event: &crate::groups::OpenLinkedItem, _| {
                    plain.borrow_mut().push((event.board, event.item));
                },
            )
        });
        let _external = cx.update(|cx| {
            cx.subscribe(
                &table,
                move |_, event: &crate::groups::OpenLinkedItemExternally, _| {
                    aux.borrow_mut().push((event.board, event.item));
                },
            )
        });
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-10000.))),
                cx,
            );
            w.click("map-location-details", cx);
            let id = format!("map-item-{}", Uuid::from_u128(1));
            w.click(id.clone(), cx);
            w.press("space", cx);
            w.press("enter", cx);
            w.click_with_modifiers(
                id.clone(),
                Modifiers {
                    alt: true,
                    ..Default::default()
                },
                cx,
            );
            w.right_click(id.clone(), cx);
            for modifiers in [
                Modifiers {
                    control: true,
                    ..Default::default()
                },
                Modifiers {
                    platform: true,
                    ..Default::default()
                },
                Modifiers {
                    shift: true,
                    ..Default::default()
                },
            ] {
                w.click_with_modifiers(id.clone(), modifiers, cx);
            }
            w.click_with_options(
                id.clone(),
                ClickOptions::new().with_button(MouseButton::Middle),
                cx,
            );
            let position = w.find(id).bounds().center();
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                w.dispatch_event(
                    PlatformInput::Touch(TouchEvent {
                        id: TouchId(477),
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
        let item = (Uuid::from_u128(201), Uuid::from_u128(1));
        assert_eq!(
            opened.borrow().as_slice(),
            &[item; 3],
            "only plain left, Enter and a touch tap navigate in place"
        );
        assert_eq!(
            external.borrow().as_slice(),
            &[item; 4],
            "Ctrl, Meta, Shift and middle clicks request a new context"
        );
    }

    #[gpui_kit::test]
    fn map_zoom_keyboard_and_show_marker_use_the_shared_screen(cx: &mut TestAppContext) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            let initial = map.read(cx).camera.zoom;
            w.click("map-zoom-in", cx);
            assert_eq!(map.read(cx).camera.zoom, initial + 1.);
            let bounds = w.find("board-map-canvas").bounds();
            let position = point(
                bounds.left() + bounds.size.width * 0.7,
                bounds.top() + bounds.size.height * 0.7,
            );
            w.pointer_down(position, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(position, gpui_kit::MouseButton::Left, cx);
            let longitude = map.read(cx).camera.longitude;
            w.press("right", cx);
            assert!(map.read(cx).camera.longitude > longitude);
            let longitude = map.read(cx).camera.longitude;
            let zoom = map.read(cx).camera.zoom;
            w.press("ctrl-right", cx);
            w.press("alt-=", cx);
            assert_eq!(map.read(cx).camera.longitude, longitude);
            assert_eq!(map.read(cx).camera.zoom, zoom);
            // Raw finger input must preserve both axes; the scroll recognizer
            // normally locks pans to one axis before a map can consume them.
            let camera = map.read(cx).camera;
            let touch = |phase, position, w: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                let result = w.dispatch_event(
                    gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                        id: gpui_kit::TouchId(91),
                        phase,
                        position,
                        predicted_position: None,
                        force: None,
                        timestamp: None,
                    }),
                    cx,
                );
                w.render_frame(cx);
                result
            };
            touch(gpui_kit::TouchPhase::Started, position, w, cx);
            assert!(map.read(cx).dragging.is_some());
            let moved = position + point(px(35.), px(25.));
            touch(gpui_kit::TouchPhase::Moved, moved, w, cx);
            assert_ne!(map.read(cx).camera.longitude, camera.longitude);
            assert_ne!(map.read(cx).camera.latitude, camera.latitude);
            touch(gpui_kit::TouchPhase::Ended, moved, w, cx);
            assert!(map.read(cx).dragging.is_none());
            // Canvas claiming must leave the actual zoom button tappable.
            let zoom = map.read(cx).camera.zoom;
            let button = w.find("map-zoom-in").bounds().center();
            touch(gpui_kit::TouchPhase::Started, button, w, cx);
            assert!(map.read(cx).dragging.is_none());
            touch(gpui_kit::TouchPhase::Ended, button, w, cx);
            assert_eq!(map.read(cx).camera.zoom, zoom + 1.);
            w.click("map-location-details", cx);
            let zoom = map.read(cx).camera.zoom;
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-1000.))),
                cx,
            );
            assert_eq!(
                map.read(cx).camera.zoom,
                zoom,
                "pointer wheel scroll must not zoom the map"
            );
            w.click(format!("map-show-{}", Uuid::from_u128(1)), cx);
            assert_eq!(map.read(cx).camera.zoom, 17.);
            assert_eq!(map.read(cx).selected, [Uuid::from_u128(1)]);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-1000.))),
                cx,
            );
            w.click("map-show-all", cx);
            assert!(map.read(cx).selected.is_empty());
            assert_eq!(w.find("map-location-details").expanded(), Some(false));
            assert_eq!(
                w.find("map-location-details").label(),
                Some(format!("Location details ({})", map.read(cx).points().len()).as_str())
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_policy_and_widget_fullscreen_preserve_the_camera_and_selection(cx: &mut TestAppContext) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            w.render_frame(cx);
            assert_eq!(
                w.find("map-loading-status").label(),
                Some("Updated 09:45 · Australia/Brisbane")
            );
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, _| {
                map.binding = map.binding.clone().with_local_clock(|| {
                    Some((13, 0, boardcraft_client::UserTimeFormat::TwelveHour))
                })
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("map-loading-status").label(),
                Some("Updated 09:45 AM · Australia/Brisbane")
            );
            assert_eq!(
                w.find("map-matching-items").label(),
                Some("1 matching items")
            );
            assert_eq!(
                w.find("map-plotted-locations").label(),
                Some("1 locations plotted")
            );
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-1000.))),
                cx,
            );
            w.click("map-calculation-policy-toggle", cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).policy_open);
            assert!(w.find("map-calculation-policy").label().unwrap().contains(
                "Maps require at most 10,000 stored locations and never geocode addresses."
            ));
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(10000.))),
                cx,
            );
            w.click("map-fit-all", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let bounds = w.find(format!("map-pin-{}", Uuid::from_u128(1))).bounds();
            assert_eq!(bounds.size.width, px(24.));
            assert_eq!(bounds.size.height, px(24.));
            w.click(format!("map-pin-{}", Uuid::from_u128(1)), cx);
            w.click("map-zoom-in", cx);
            w.click("map-widget-menu", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).expanded);
            assert_eq!(map.read(cx).camera.zoom, 15.);
            assert!(map.read(cx).selected.is_empty());
            assert!(!map.read(cx).details_open);
            assert!(map.read(cx).policy_open);
            w.click("close", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(!map.read(cx).expanded);
            assert_eq!(map.read(cx).camera.zoom, 16.);
            assert_eq!(map.read(cx).selected, [Uuid::from_u128(1)]);
            assert!(map.read(cx).details_open);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(10000.))),
                cx,
            );
            w.click("map-widget-menu", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).expanded);
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(!map.read(cx).expanded);
            assert_eq!(map.read(cx).camera.zoom, 16.);
            assert_eq!(map.read(cx).selected, [Uuid::from_u128(1)]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_fullscreen_exit_frames_keep_the_normal_pointer_zoom(cx: &mut TestAppContext) {
        use gpui_kit::test::ClickOptions;
        use std::time::Duration;
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(false));
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, cx| {
                map.report = Some(report(vec![
                    point_value(1, "-27.47", "153.026"),
                    point_value(2, "51.5", "-0.12"),
                    point_value(3, "40.71", "-74.0"),
                    point_value(4, "1.35", "103.82"),
                ]));
                map.fit_all(w, cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let mut normal = None;
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let bounds = w.find("board-map-canvas").bounds();
            let map = table.read(cx).map_view.clone().unwrap();
            let fitted = map.read(cx).camera;
            w.click_with_options(
                "board-map-canvas",
                ClickOptions::new()
                    .with_count(2)
                    .with_offset(point(bounds.size.width * 0.65, bounds.size.height * 0.4)),
                cx,
            );
            let camera = map.read(cx).camera;
            assert_eq!(camera.zoom, fitted.zoom + 1.);
            assert_ne!(camera.longitude, fitted.longitude);
            normal = Some(camera);
            w.click("map-widget-menu", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        // Let the dialog enter fully, so closing retains its child for exit.
        cx.background_executor
            .advance_clock(Duration::from_millis(500));
        cx.update_window(handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).expanded);
            assert!(map.read(cx).camera.zoom < normal.unwrap().zoom);
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        for milliseconds in [0, 16, 75, 500] {
            cx.background_executor
                .advance_clock(Duration::from_millis(milliseconds));
            cx.update_window(handle, |_, w, cx| {
                w.simulate_next_frame(cx);
                w.render_frame(cx);
                let map = table.read(cx).map_view.clone().unwrap();
                assert!(!map.read(cx).expanded);
                assert_eq!(
                    map.read(cx).camera,
                    normal.unwrap(),
                    "the exiting fullscreen child must not refit the normal map"
                );
                assert_eq!(w.find_all("board-map-canvas").len(), 1);
            })
            .unwrap();
            cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn map_native_modals_use_safe_board_bounds_and_fullscreen_restores_normal_state(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(820.)));
        cx.update_window(handle, |_, w, cx| {
            mount_locations(&table, w, cx);
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.set_safe_bottom(px(34.), cx);
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let mut normal = None;
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click(format!("map-pin-{}", Uuid::from_u128(1)), cx);
            w.click("map-zoom-in", cx);
            let map = table.read(cx).map_view.clone().unwrap();
            normal = Some(map.read(cx).camera);
            w.click("map-widget-menu", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).expanded);
            assert_eq!(map.read(cx).camera.zoom, 15.);
            assert!(map.read(cx).selected.is_empty());
            let body = w.find("content-scroll").bounds();
            let sheet = w.find("map-native-fullscreen-sheet").bounds();
            // Base Dialog's anchored transform rounds to a pixel; a fractional
            // parent origin can shift the whole sheet by at most half a pixel.
            assert!((sheet.left() - body.left() - px(8.)).abs() <= px(0.5));
            assert!((sheet.top() - body.top() - px(8.)).abs() <= px(0.5));
            assert_eq!(sheet.size.width, body.size.width - px(16.));
            assert_eq!(sheet.size.height, body.size.height - px(34.) - px(16.));
            assert!(w.find("map-find-dock-overlay").visible());
            w.click("map-fullscreen-close", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(!map.read(cx).expanded);
            assert_eq!(map.read(cx).camera, normal.unwrap());
            assert_eq!(map.read(cx).selected, [Uuid::from_u128(1)]);
            assert!(map.read(cx).details_open);
            w.click("map-settings", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let body = w.find("content-scroll").bounds();
            let sheet = w.find("map-native-settings-sheet").bounds();
            // Base Dialog's anchored transform rounds to a pixel; a fractional
            // parent origin can shift the whole sheet by at most half a pixel.
            assert!((sheet.left() - body.left() - px(8.)).abs() <= px(0.5));
            assert!((sheet.top() - body.top() - px(8.)).abs() <= px(0.5));
            assert_eq!(sheet.size.width, body.size.width - px(16.));
            assert_eq!(sheet.size.height, body.size.height - px(34.) - px(16.));
            let map = table.read(cx).map_view.clone().unwrap();
            let settings = map.read(cx).settings.clone().unwrap();
            settings.update(cx, |settings, cx| {
                settings.saving = true;
                cx.notify();
            });
            w.render_frame(cx);
            let focus = settings.read(cx).native_focus.clone();
            focus.focus(w, cx);
            w.press("escape", cx);
            assert!(
                map.read(cx).settings.is_some(),
                "busy Escape is consumed by the modal host"
            );
            settings.update(cx, |settings, cx| {
                settings.saving = false;
                cx.notify();
            });
            w.render_frame(cx);
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, _, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).settings.is_none());
            assert_eq!(map.read(cx).camera, normal.unwrap());
        })
        .unwrap();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click("map-widget-menu", cx);
            w.press("down", cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click("mobile-quick-find", cx);
            assert_eq!(w.find("mobile-quick-find").focused(), Some(true));
            assert!(table.update(cx, |table, cx| table.dismiss_top(w, cx)));
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(!map.read(cx).expanded);
            assert_eq!(map.read(cx).camera, normal.unwrap());
            assert_eq!(map.read(cx).selected, [Uuid::from_u128(1)]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_status_choices_remain_available_with_a_pending_filter_and_failed_counts(
        cx: &mut TestAppContext,
    ) {
        use boardcraft_client::{
            ColumnKind, StatusChoice, StatusLabelRevisions, StatusLabels, TableWindow, ViewFilter,
            ViewFilterOperator,
        };
        fn click_label(label: &str, w: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
            let point = w.find_by_label(label).bounds().center();
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
        }
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(1500.)));
        cx.update_window(handle, |_, w, cx| {
            let mut saved = mount_locations(&table, w, cx);
            let mut columns = table.read(cx).columns.accepted.clone().unwrap();
            let mut status = columns.columns[0].clone();
            status.id = Uuid::from_u128(502);
            status.position = 2;
            status.title = "Pipeline".into();
            status.kind = ColumnKind::Status;
            status.labels.clear();
            let mut people = status.clone();
            people.id = Uuid::from_u128(503);
            people.position = 3;
            people.title = "People".into();
            people.kind = ColumnKind::People;
            columns.columns.extend([status, people]);
            let labels = StatusLabels {
                actor_id: columns.actor_id,
                column_id: Uuid::from_u128(502),
                can_edit: true,
                choices: [
                    ("working", "Working", 0),
                    ("done", "Done", 0),
                    ("stuck", "Stuck", 0),
                    ("retired", "Retired", 1),
                ]
                .into_iter()
                .map(|(key, label, state)| StatusChoice {
                    key: key.into(),
                    label: label.into(),
                    state,
                    color: "#0073ea".into(),
                })
                .collect(),
            };
            let binding = crate::session::Session::with_status_labels_for_tests(
                vec![labels],
                StatusLabelRevisions {
                    previous_board_revision: 7,
                    board_revision: 8,
                    previous_column_revision: 1,
                    column_revision: 2,
                },
                TableWindow {
                    offset: 0,
                    board_revision: 7,
                    view_revision: 1,
                    search_revision: None,
                    items: vec![],
                    columns: columns.clone(),
                    status: None,
                },
            );
            let mut me = ViewFilter::new(
                Uuid::from_u128(503).to_string(),
                ViewFilterOperator::Contains,
            );
            me.current_user = true;
            saved.settings.as_mut().unwrap().filters = vec![me];
            table.update(cx, |table, _| table.columns.accepted = Some(columns));
            mount(&table, saved, w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, _| map.binding = binding);
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.render_frame(cx);
            w.click("map-settings", cx);
            w.click("map-section-filters", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(350));
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let button = w.find("map-switch-filters").bounds();
            let label = w.find("map-switch-filters-label").bounds();
            assert!(label.left() >= button.left() && label.right() <= button.right());
            assert!(
                label.size.height > px(20.),
                "the full native switch label wraps to two centered lines"
            );
            w.scroll(
                "map-settings-body-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(100_000.))),
                cx,
            );
            assert!(w.try_find("map-filter-choices-error").is_some());
            w.click("map-switch-filters", cx);
            w.click("map-root-filters-add-filter", cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx).settings_snapshot().filters[1].column_id,
                "$name"
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            click_label("Filter 2 column", w, cx);
            for _ in 0..3 {
                w.press("down", cx);
            }
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let column = w.find_by_label("Filter 2 column").bounds();
            let operator = w.find_by_label("Filter 2 operator").bounds();
            let value = w.find_by_label("Filter 2 values").bounds();
            let remove = w.find_by_label("Remove filter 2").bounds();
            assert_eq!(column.top(), operator.top());
            assert!(value.top() >= column.bottom());
            assert!(remove.top() >= value.bottom());
            assert!(
                value.size.width > column.size.width * 1.8,
                "native values span the second row: column={column:?}, value={value:?}"
            );
            click_label("Filter 2 values", w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            for label in ["Working", "Done", "Stuck"] {
                assert_eq!(w.find_by_label(label).checked(), Some(false));
            }
            assert!(w.try_find_by_label("Retired").is_none());
            click_label("Stuck", w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, _, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx).settings_snapshot().filters[1].values,
                ["stuck"]
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_presentation_wraps_details_and_keeps_native_settings_tabs_fixed(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            let mut saved = mount_locations(&table,w,cx);
            saved.settings.as_mut().unwrap().configuration_note = Some("Review imported location settings before saving. ".repeat(30));
            mount(&table,saved,w,cx);
            let map=table.read(cx).map_view.clone().unwrap();
            map.update(cx,|map,cx| {
                let mut location=point_value(1,"-27.470500","153.026000");
                location.address="A long street address with multiple venue and delivery instructions for this customer".into();
                map.report=Some(report(vec![location]));cx.notify();
            });
            w.render_frame(cx);w.click("map-settings",cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let popup = w.find("map-settings-content").bounds();
            assert_eq!(
                popup.size.width,
                w.rem_size() * 50.,
                "the complete popup, including its border, is800px at the default rem size"
            );
            assert_eq!(
                w.find("map-settings-heading").bounds().left(),
                popup.left() + px(1.)
            );
            assert_eq!(
                w.find("map-settings-fields").bounds().left(),
                popup.left() + px(1.)
            );
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(820.)));
        cx.update_window(handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert!(
                w.try_find("board-search-input").is_some(),
                "a narrow desktop keeps desktop controls"
            );
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
                cx,
            );
            w.click("map-location-details", cx);
            w.render_frame(cx);
            let canvas = w.find("board-map-canvas").bounds();
            let detail = w.find("map-details-table").bounds();
            assert!(
                detail.size.width <= canvas.size.width,
                "the details table must not force a672px minimum"
            );
            let address = w
                .find(format!("map-address-{}", Uuid::from_u128(1)))
                .bounds();
            assert!(address.size.width <= px(220.));
            assert!(
                address.size.height > px(24.),
                "the narrow desktop address wraps instead of truncating"
            );
            assert!(w.find("map-detail-scroll").bounds().size.height <= px(340.));
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(100_000.))),
                cx,
            );
            w.click("map-settings", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let mut strip = None;
        let strip_in_sheet = |w: &mut gpui_kit::Window| {
            let mut bounds = w.find("map-settings-sections").bounds();
            bounds.origin -= w.find("map-native-settings-sheet").bounds().origin;
            bounds
        };
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            strip = Some(strip_in_sheet(w));
            w.scroll(
                "map-settings-sections",
                gpui_kit::ScrollDelta::Pixels(point(px(-100_000.), px(0.))),
                cx,
            );
            assert_eq!(w.find("map-section-settings").checked(), Some(true));
            w.scroll(
                "map-settings-sections",
                gpui_kit::ScrollDelta::Pixels(point(px(100_000.), px(0.))),
                cx,
            );
            assert_eq!(w.find("map-section-filters").checked(), Some(false));
            assert!(w.find("map-section-filters").bounds().size.height >= px(44.));
            assert!(
                w.find("map-settings-body-scroll").bounds().top()
                    >= w.find("map-settings-sections").bounds().bottom()
            );
            w.scroll(
                "map-settings-body-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
                cx,
            );
            assert!(!w.find("map-settings-heading").visible());
            assert_eq!(strip_in_sheet(w), strip.unwrap());
            w.click("map-section-filters", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(strip_in_sheet(w), strip.unwrap());
            assert_eq!(w.find("map-section-filters").checked(), Some(true));
            w.scroll(
                "map-settings-sections",
                gpui_kit::ScrollDelta::Pixels(point(px(-100_000.), px(0.))),
                cx,
            );
            assert_eq!(w.find("map-section-settings").checked(), Some(false));
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(
                map.read(cx).settings.as_ref().unwrap().read(cx).section == super::Section::Filters
            );
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, _, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).settings.is_none());
            assert!(
                map.read(cx).draft.is_none(),
                "scrolling and changing sections do not edit the accepted settings"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_native_settings_footer_tap_cannot_be_claimed_by_the_underlying_canvas(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        // Table is the board body here, below the phone's native header/view row.
        cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(650.)));
        cx.update_window(handle, |_, w, cx| {
            let mut saved = view();
            saved.settings.as_mut().unwrap().configuration_note =
                Some("Choose a Location column in Settings to configure this map.".into());
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            mount(&table, saved, w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            map.update(cx, |map, cx| {
                let mut data = report(vec![]);
                data.issues
                    .push("Choose a Location column in Settings to configure this map.".into());
                map.report = Some(data);
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click("map-settings", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click("map-configuration-reviewed", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).draft.is_some());
            assert!(map.read(cx).configuration_note().is_none());
            let position = w.find("map-settings-discard").bounds().center();
            let canvas = w.find("board-map-canvas").bounds();
            assert!(canvas.contains(&position), "fixture must place the native footer over the underlay Map, canvas={canvas:?}, footer={position:?}");
            assert!(!map.read(cx).touch_controls.iter().any(|bounds| bounds.contains(&position)),
                "the footer must not be accidentally protected by the underlay attribution or zoom controls");
            for phase in [gpui_kit::TouchPhase::Started, gpui_kit::TouchPhase::Ended] {
                w.dispatch_event(gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                    id:gpui_kit::TouchId(483), phase, position,
                    predicted_position:None, force:None, timestamp:None,
                }), cx);
            }
            w.render_frame(cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(
                map.read(cx).settings.is_none(),
                "a raw footer tap must reach Discard instead of starting a Map drag"
            );
            assert!(map.read(cx).dragging.is_none());
            assert!(map.read(cx).draft.is_none());
            assert_eq!(
                map.read(cx).configuration_note().as_deref(),
                Some("Choose a Location column in Settings to configure this map.")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_mobile_apply_spans_the_footer_and_keeps_the_location_preview(cx: &mut TestAppContext) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(820.)));
        cx.update_window(handle, |_, w, cx| {
            let mut saved = mount_locations(&table, w, cx);
            saved.settings.as_mut().unwrap().configuration_note =
                Some("Review imported location settings".into());
            mount(&table, saved, w, cx);
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let parent_height = w.find("content-scroll").bounds().size.height;
            let expected = (parent_height * 0.66)
                .min(w.rem_size() * 53.125)
                .max(w.rem_size() * 16.25);
            assert!((w.find("board-map-canvas").bounds().size.height - expected).abs() < px(1.));
            assert!(table.read(cx).dock_visible);
            table.update(cx, |table, cx| table.set_safe_bottom(px(34.), cx));
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let parent_height = w.find("content-scroll").bounds().size.height;
            let expected = ((parent_height - px(34.)) * 0.66)
                .min(w.rem_size() * 53.125)
                .max(w.rem_size() * 16.25);
            assert!((w.find("board-map-canvas").bounds().size.height - expected).abs() < px(1.));
            table.update(cx, |table, cx| table.set_dock_visible(false, cx));
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let parent_height = w.find("content-scroll").bounds().size.height;
            let expected = ((parent_height - px(34.)) * 0.66)
                .min(w.rem_size() * 53.125)
                .max(w.rem_size() * 16.25);
            assert!((w.find("board-map-canvas").bounds().size.height - expected).abs() < px(1.));
            table.update(cx, |table, cx| table.set_dock_visible(true, cx));
        })
        .unwrap();
        cx.simulate_window_resize(handle, gpui_kit::size(px(390.), px(980.)));
        cx.update_window(handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let parent_height = w.find("content-scroll").bounds().size.height;
            let expected = ((parent_height - px(34.)) * 0.66)
                .min(w.rem_size() * 53.125)
                .max(w.rem_size() * 16.25);
            assert!((w.find("board-map-canvas").bounds().size.height - expected).abs() < px(1.));
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Desktop, cx)
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let expected = (w.viewport_size().height * 0.66)
                .min(w.rem_size() * 53.125)
                .max(w.rem_size() * 16.25);
            assert!((w.find("board-map-canvas").bounds().size.height - expected).abs() < px(1.));
            assert!(w.try_find("board-search-input").is_some());
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            choose_venue(w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let discard = w.find("map-settings-discard").bounds();
            let apply = w.find("map-settings-apply").bounds();
            let footer = w.find("map-settings-footer").bounds();
            assert!(apply.top() >= discard.bottom());
            assert!(apply.size.width > discard.size.width * 1.8);
            assert_eq!(apply.left(), discard.left());
            assert!(apply.size.height >= px(44.));
            assert!(discard.size.height >= px(44.));
            assert!(footer.bottom() <= w.viewport_size().height);
            let map = table.read(cx).map_view.clone().unwrap();
            assert_eq!(
                map.read(cx).configuration_note().as_deref(),
                Some("Review imported location settings")
            );
            w.click("map-configuration-reviewed", cx);
            w.click("map-settings-apply", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).settings.is_none());
            assert_eq!(
                map.read(cx)
                    .draft
                    .as_ref()
                    .unwrap()
                    .settings
                    .location_column_id,
                Some(Uuid::from_u128(501))
            );
            assert_eq!(
                map.read(cx)
                    .view
                    .settings
                    .as_ref()
                    .unwrap()
                    .location_column_id,
                Some(Uuid::from_u128(500))
            );
            assert_eq!(map.read(cx).view.revision, 1);
            assert!(map.read(cx).configuration_note().is_none());
            assert_eq!(
                map.read(cx)
                    .view
                    .settings
                    .as_ref()
                    .unwrap()
                    .configuration_note
                    .as_deref(),
                Some("Review imported location settings")
            );
            w.render_frame(cx);
            w.click("map-settings", cx);
            assert_eq!(
                map.read(cx)
                    .settings
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .location
                    .read(cx)
                    .selected_value(),
                Some(&Some(Uuid::from_u128(501)))
            );
            assert!(w.try_find("map-configuration-reviewed").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn shared_map_settings_are_disabled_and_mobile_keeps_the_same_map_entity(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, false, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            let mut saved = view();
            saved.settings.as_mut().unwrap().configuration_note =
                Some("Review imported location settings".into());
            mount(&table, saved, w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx)
            });
            w.render_frame(cx);
            assert_eq!(table.read(cx).map_view.as_ref().unwrap(), &map);
            assert!(w.try_find("board-search-input").is_none());
            assert!(w.find("board-map-canvas").bounds().size.width > px(0.));
            w.click("map-settings", cx);
            assert_eq!(w.find("map-settings-save").disabled(), Some(true));
            assert_eq!(w.find("map-location-column").disabled(), Some(true));
            assert_eq!(w.find("map-configuration-reviewed").disabled(), Some(true));
            w.click("map-configuration-reviewed", cx);
            assert_eq!(
                map.read(cx).configuration_note().as_deref(),
                Some("Review imported location settings")
            );
            w.click("map-settings-save", cx);
            assert!(!map.read(cx).settings.as_ref().unwrap().read(cx).saving);
            assert_eq!(map.read(cx).view.revision, 1);
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let map = table.read(cx).map_view.clone().unwrap();
            assert!(map.read(cx).settings.is_none());
            w.render_frame(cx);
            w.click("map-settings", cx);
            w.click("close", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, _, cx| {
            assert!(
                table
                    .read(cx)
                    .map_view
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .settings
                    .is_none()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn map_rejects_a_stale_report_and_live_filters_keep_previous_locations_on_failure(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            mount(&table, view(), w, cx);
            let map = table.read(cx).map_view.clone().unwrap();
            let generation = map.read(cx).generation;
            map.update(cx, |map, cx| {
                let accepted = map.report.clone().unwrap();
                map.set_query(
                    "Customer".into(),
                    Default::default(),
                    std::time::Duration::from_millis(250),
                    w,
                    cx,
                );
                assert!(map.generation > generation);
                map.accept_report(generation, Ok(report(vec![])), w, cx);
                assert_eq!(map.report.as_ref(), Some(&accepted));
                assert!(map.request.is_some());
                assert!(!map.loading);
                map.accept_report(
                    map.generation,
                    Err(boardcraft_client::EditError::Transport),
                    w,
                    cx,
                );
                assert_eq!(map.points().len(), 1);
                assert!(map.error.is_some());
                assert_eq!(map.current_search(), "Customer");
            });
        })
        .unwrap();
    }
}
