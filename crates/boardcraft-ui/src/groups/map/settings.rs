use super::*;
use boardcraft_client::{
    StatusChoice, ViewColumnWidth, ViewFacets, ViewFacetsQuery, ViewPresentation, ViewPrincipal,
    ViewRelativeDate, ViewSort, ViewSortDirection,
};
use gpui_kit::component::input::{NumberInput, StepAction};
use gpui_kit::component::{
    calendar::Date,
    date_picker::{DatePicker, DatePickerEvent, DatePickerState},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Person,
    Filters,
    Sort,
    Columns,
    Groups,
    Layout,
}
impl Section {
    pub(super) const ALL: [Self; 6] = [
        Self::Person,
        Self::Filters,
        Self::Sort,
        Self::Columns,
        Self::Groups,
        Self::Layout,
    ];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Filters => "Filter",
            Self::Sort => "Sort",
            Self::Columns => "Columns",
            Self::Groups => "Group by",
            Self::Layout => "Settings",
        }
    }
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Filters => "filters",
            Self::Sort => "sort",
            Self::Columns => "columns",
            Self::Groups => "groups",
            Self::Layout => "settings",
        }
    }
    pub(super) fn title(self, advanced: bool) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Filters => {
                if advanced {
                    "Advanced filters"
                } else {
                    "Quick filters"
                }
            }
            Self::Sort => "Sort",
            Self::Columns => "Display columns",
            Self::Groups => "Group by",
            Self::Layout => "View settings",
        }
    }
}

#[derive(Clone)]
struct Choice {
    value: String,
    title: SharedString,
    disabled: bool,
}
impl SelectItem for Choice {
    type Value = String;
    fn title(&self) -> SharedString {
        self.title.clone()
    }
    fn value(&self) -> &String {
        &self.value
    }
    fn disabled(&self) -> bool {
        self.disabled
    }
}
fn choices(values: impl IntoIterator<Item = (String, String)>) -> Vec<Choice> {
    values
        .into_iter()
        .map(|(value, title)| Choice {
            value,
            title: title.into(),
            disabled: false,
        })
        .collect()
}
fn values(values: &[(&str, &str)]) -> Vec<Choice> {
    choices(values.iter().map(|(a, b)| (a.to_string(), b.to_string())))
}
fn code(value: &impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}
fn parse<T: serde::de::DeserializeOwned>(value: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(value.into())).ok()
}
fn group_mut<'a>(
    settings: &'a mut ViewSettings,
    path: &[usize],
) -> Option<&'a mut ViewFilterGroup> {
    let mut group = settings.filter_group.as_mut()?;
    for ix in path {
        group = group.groups.get_mut(*ix)?;
    }
    Some(group)
}
fn filters_mut<'a>(
    settings: &'a mut ViewSettings,
    path: &Option<Vec<usize>>,
) -> Option<&'a mut Vec<ViewFilter>> {
    match path {
        None => Some(&mut settings.filters),
        Some(path) => Some(&mut group_mut(settings, path)?.filters),
    }
}
pub(super) fn filter_count(settings: &ViewSettings) -> usize {
    fn count(group: &ViewFilterGroup) -> usize {
        group.filters.len() + group.groups.iter().map(count).sum::<usize>()
    }
    settings.filters.len() + settings.filter_group.as_ref().map_or(0, count)
}
fn kind(column: ColumnKind) -> ColumnKind {
    match column {
        ColumnKind::Rating
        | ColumnKind::Vote
        | ColumnKind::TimeTracking
        | ColumnKind::AutoNumber
        | ColumnKind::ProgressTracking => ColumnKind::Number,
        ColumnKind::Week
        | ColumnKind::Timeline
        | ColumnKind::CreationLog
        | ColumnKind::LastUpdated => ColumnKind::Date,
        ColumnKind::Text
        | ColumnKind::LongText
        | ColumnKind::ExtractInfo
        | ColumnKind::Link
        | ColumnKind::Location
        | ColumnKind::Country
        | ColumnKind::Email
        | ColumnKind::Phone
        | ColumnKind::Hour
        | ColumnKind::ColorPicker
        | ColumnKind::WorldClock
        | ColumnKind::ItemId => ColumnKind::Text,
        other => other,
    }
}
pub(super) fn sortable(column: ColumnKind) -> bool {
    !matches!(
        column,
        ColumnKind::Formula
            | ColumnKind::Files
            | ColumnKind::Doc
            | ColumnKind::Button
            | ColumnKind::Mirror
    )
}
fn operators(column: ColumnKind) -> Vec<Choice> {
    use ViewFilterOperator::*;
    let mut ops = if matches!(column, ColumnKind::ConnectBoards | ColumnKind::Dependency) {
        vec![]
    } else {
        vec![Equals, NotEquals]
    };
    ops.extend(match column {
        ColumnKind::Date => vec![Before, After, OnOrBefore, OnOrAfter, InLastDays, InNextDays],
        ColumnKind::Number => vec![LessThan, LessOrEqual, GreaterThan, GreaterOrEqual],
        ColumnKind::People | ColumnKind::Dropdown | ColumnKind::Tags => {
            vec![Contains, NotContains, ContainsAll]
        }
        ColumnKind::Text => vec![Contains, NotContains],
        _ => vec![],
    });
    ops.extend([IsEmpty, IsNotEmpty]);
    choices(
        ops.into_iter()
            .map(|op| (code(&op), operator_label(op).into())),
    )
}
fn operator_label(op: ViewFilterOperator) -> &'static str {
    use ViewFilterOperator::*;
    match op {
        Equals => "is",
        NotEquals => "is not",
        Contains => "contains",
        NotContains => "doesn't contain",
        ContainsAll => "contains all",
        IsEmpty => "is empty",
        IsNotEmpty => "is not empty",
        LessThan => "is less than",
        LessOrEqual => "is less than or equal to",
        GreaterThan => "is greater than",
        GreaterOrEqual => "is greater than or equal to",
        Before => "is before",
        After => "is after",
        OnOrBefore => "is on or before",
        OnOrAfter => "is on or after",
        InLastDays => "is in the last days",
        InNextDays => "is in the next days",
    }
}
fn dates() -> Vec<Choice> {
    values(&[
        ("date", "Choose a date"),
        ("today", "Today"),
        ("yesterday", "Yesterday"),
        ("tomorrow", "Tomorrow"),
        ("this_week", "This week"),
        ("last_week", "Last week"),
        ("next_week", "Next week"),
    ])
}

#[derive(Clone)]
enum Change {
    FilterColumn(Option<Vec<usize>>, usize),
    FilterOperator(Option<Vec<usize>>, usize),
    FilterValue(Option<Vec<usize>>, usize),
    FilterDate(Option<Vec<usize>>, usize),
    Mode(Option<Vec<usize>>),
    SortColumn(usize),
    SortDirection(usize),
    SortStatus(usize),
    PendingColumn,
    PendingDirection,
    GroupBy,
    GroupSort,
    Width(String),
    QuickText(String),
    ColumnQuery,
    ChoiceQuery(String),
}
struct Selection {
    state: Entity<SelectState<Vec<Choice>>>,
    _events: Subscription,
    change: Change,
}
struct Text {
    state: Entity<InputState>,
    _events: Subscription,
    change: Change,
}
struct DateControl {
    state: Entity<DatePickerState>,
    _events: Subscription,
    change: Change,
}
#[derive(Default)]
pub(super) struct Editors {
    pub(super) advanced: bool,
    pub(super) pending_sort: bool,
    pub(super) new_view: Option<Uuid>,
    pending_direction: ViewSortDirection,
    initialized: bool,
    selections: HashMap<String, Selection>,
    texts: HashMap<String, Text>,
    dates: HashMap<String, DateControl>,
    ids: HashMap<String, Vec<Uuid>>,
    used: HashSet<String>,
    column_query: String,
    choice_queries: HashMap<String, String>,
    layout_controls: bool,
    facets: Option<ViewFacets>,
    facet_request: Option<Task<()>>,
    facet_generation: u64,
    facets_loading: bool,
    facets_error: Option<String>,
    principals: Vec<ViewPrincipal>,
    principal_request: Option<Task<()>>,
    principal_generation: u64,
    principals_loading: bool,
    principals_error: Option<String>,
    status_labels: HashMap<Uuid, Vec<StatusChoice>>,
    status_request: Option<Task<()>>,
    status_generation: u64,
    status_loading: bool,
    status_error: Option<String>,
}
impl Editors {
    pub(super) fn new(settings: &ViewSettings) -> Self {
        Self {
            advanced: settings.filter_group.is_some(),
            pending_sort: settings.sorts.is_empty(),
            initialized: true,
            ..Self::default()
        }
    }
}

impl MapSettings {
    pub(super) fn facet_match_count(&self) -> Option<usize> {
        self.editors
            .facets
            .as_ref()
            .map(|facets| facets.matched_items)
    }
    fn button(&self, id: impl Into<gpui_kit::ElementId>, cx: &App) -> Button {
        Button::new(id).when(self.touch(cx), |button| button.min_h(rems(2.75)))
    }
    fn checkbox(&self, id: impl Into<gpui_kit::ElementId>, cx: &App) -> Checkbox {
        Checkbox::new(id).when(self.touch(cx), |checkbox| checkbox.min_h(rems(2.75)))
    }
    fn snapshot(&self, cx: &App) -> ViewSettings {
        self.owner
            .upgrade()
            .map_or_else(ViewSettings::default, |owner| {
                let owner = owner.read(cx);
                if self.widget_filter {
                    owner.chart_filter_snapshot()
                } else {
                    owner.settings_snapshot()
                }
            })
    }
    fn columns(&self, cx: &App) -> Vec<BoardColumn> {
        self.owner
            .upgrade()
            .map_or_else(Vec::new, |owner| owner.read(cx).columns.clone())
    }
    fn column_choices(&self, cx: &App) -> Vec<Choice> {
        let mut result = vec![("$name".into(), "Item".into())];
        result.extend(
            self.columns(cx)
                .iter()
                .filter(|c| sortable(c.kind))
                .map(|c| {
                    (
                        c.id.to_string(),
                        format!(
                            "{}{}",
                            c.title,
                            if c.kind == ColumnKind::Timeline {
                                " (start date)"
                            } else {
                                ""
                            }
                        ),
                    )
                }),
        );
        result.push(("$group".into(), "Group".into()));
        choices(result)
    }
    fn column_kind(&self, id: &str, cx: &App) -> ColumnKind {
        if id == "$name" {
            return ColumnKind::Text;
        }
        if id == "$group" {
            ColumnKind::Status
        } else {
            self.columns(cx)
                .iter()
                .find(|c| c.id.to_string() == id)
                .map_or(ColumnKind::Button, |c| kind(c.kind))
        }
    }
    fn group_choices(&self, cx: &App) -> Vec<(String, String)> {
        self.owner
            .upgrade()
            .and_then(|map| map.read(cx).owner.upgrade())
            .map_or_else(Vec::new, |table| {
                table
                    .read(cx)
                    .read
                    .groups()
                    .iter()
                    .map(|g| (g.id().to_owned(), g.name().to_owned()))
                    .collect()
            })
    }
    fn touch(&self, cx: &App) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).presentation.is_touch())
    }
    fn editable(&self) -> bool {
        self.writable && !self.saving
    }
    pub(super) fn change_section(
        &mut self,
        section: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prepare_section(section, self.touch(cx), &self.snapshot(cx));
        self.sync_editors(w, cx);
        self.refresh_facets(w, cx);
        cx.notify();
    }
    pub(super) fn prepare_section(
        &mut self,
        section: Section,
        touch: bool,
        settings: &ViewSettings,
    ) {
        self.section = section;
        self.editors.advanced = if touch {
            false
        } else {
            settings.filter_group.is_some()
        };
        if !touch {
            self.editors.pending_sort = settings.sorts.is_empty();
        }
    }
    fn edit(&mut self, next: ViewSettings, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        self.dirty = true;
        let widget_filter = self.widget_filter;
        let _ = self.owner.update(cx, |map, cx| {
            if widget_filter {
                map.edit_chart_filters(next, w, cx);
            } else {
                map.preview_settings(next, w, cx);
            }
        });
        self.sync_editors(w, cx);
        self.refresh_facets(w, cx);
        cx.notify();
    }
    fn row_ids(&mut self, key: &str, count: usize) -> Vec<Uuid> {
        let ids = self.editors.ids.entry(key.into()).or_default();
        while ids.len() < count {
            ids.push(Uuid::new_v4());
        }
        ids.truncate(count);
        ids.clone()
    }
    fn remove_row_id(&mut self, key: &str, ix: usize) {
        if let Some(ids) = self.editors.ids.get_mut(key)
            && ix < ids.len()
        {
            ids.remove(ix);
        }
    }
    fn selection(
        &mut self,
        key: String,
        items: Vec<Choice>,
        selected: String,
        change: Change,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editors.used.insert(key.clone());
        let mut items = items;
        if !items.iter().any(|c| c.value == selected) {
            items.push(Choice {
                value: selected.clone(),
                title: "Unavailable column".into(),
                disabled: false,
            });
        }
        if let Some(entry) = self.editors.selections.get_mut(&key) {
            entry.change = change;
            entry.state.update(cx, |state, cx| {
                state.set_items(items, w, cx);
                state.set_selected_value(&selected, w, cx);
            });
            return;
        }
        let ix = items
            .iter()
            .position(|c| c.value == selected)
            .map(IndexPath::new);
        let state = cx.new(|cx| SelectState::new(items, ix, w, cx));
        let name = key.clone();
        let events = cx.subscribe_in(&state, w, move |settings, _, event, w, cx| {
            if let SelectEvent::Confirm(Some(value)) = event {
                let change = settings
                    .editors
                    .selections
                    .get(&name)
                    .map(|c| c.change.clone());
                if let Some(change) = change {
                    settings.change(change, value.clone(), w, cx);
                }
            }
        });
        self.editors.selections.insert(
            key,
            Selection {
                state,
                _events: events,
                change,
            },
        );
    }
    fn text(
        &mut self,
        key: String,
        value: String,
        change: Change,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editors.used.insert(key.clone());
        let placeholder = match &change {
            Change::ColumnQuery => "Find columns to show/hide",
            Change::ChoiceQuery(_) => "Search",
            Change::QuickText(id) => {
                if self.column_kind(id, cx) == ColumnKind::Number {
                    "Equals…"
                } else {
                    "Contains…"
                }
            }
            Change::Width(_) => "48–800",
            _ => "Value",
        };
        if let Some(entry) = self.editors.texts.get_mut(&key) {
            entry.change = change;
            if entry.state.read(cx).value().as_str() != value {
                entry
                    .state
                    .update(cx, |state, cx| state.set_value(value, w, cx));
            }
            entry
                .state
                .update(cx, |state, cx| state.set_placeholder(placeholder, w, cx));
            return;
        }
        let width = matches!(change, Change::Width(_));
        let state = cx.new(|cx| {
            let state = InputState::new(w, cx)
                .default_value(value)
                .placeholder(placeholder);
            if width {
                state.step_by(|value, action, _| {
                    (value
                        + if action == StepAction::Increment {
                            1.
                        } else {
                            -1.
                        })
                    .clamp(48., 800.)
                })
            } else {
                state
            }
        });
        let name = key.clone();
        let events = cx.subscribe_in(&state, w, move |settings, state, event, w, cx| {
            if matches!(event, InputEvent::Change) {
                let value = state.read(cx).value().to_string();
                let change = settings.editors.texts.get(&name).map(|c| c.change.clone());
                if let Some(change) = change {
                    settings.change(change, value, w, cx);
                }
            }
        });
        self.editors.texts.insert(
            key,
            Text {
                state,
                _events: events,
                change,
            },
        );
    }
    fn date_control(
        &mut self,
        key: String,
        value: &str,
        change: Change,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editors.used.insert(key.clone());
        let date = Date::Single(value.parse().ok());
        if let Some(entry) = self.editors.dates.get_mut(&key) {
            entry.change = change;
            if entry.state.read(cx).date() != date {
                entry
                    .state
                    .update(cx, |state, cx| state.set_date(date, w, cx));
            }
            return;
        }
        let state = cx.new(|cx| {
            let mut state = DatePickerState::new(w, cx).date_format("%Y-%m-%d");
            state.set_date(date, w, cx);
            state
        });
        let name = key.clone();
        let events = cx.subscribe_in(&state, w, move |settings, _, event, w, cx| {
            let DatePickerEvent::Change(value) = event;
            let action = settings.editors.dates.get(&name).map(|c| c.change.clone());
            if let Some(action) = action {
                settings.change(
                    action,
                    value
                        .format("%Y-%m-%d")
                        .map_or_else(String::new, |v| v.to_string()),
                    w,
                    cx,
                );
            }
        });
        self.editors.dates.insert(
            key,
            DateControl {
                state,
                _events: events,
                change,
            },
        );
    }
    fn select_element(&self, key: &str, label: String, cx: &App) -> AnyElement {
        let Some(control) = self.editors.selections.get(key) else {
            return div().into_any_element();
        };
        div()
            .flex_1()
            .min_w(rems(7.))
            .when(key.starts_with("map-filter-"), |select| select.min_w_0())
            .h(rems(if self.touch(cx) { 2.75 } else { 2. }))
            .child(
                Select::new(&control.state)
                    .id(key.to_owned())
                    .accessibility_label(label)
                    .w_full()
                    .h_full()
                    .when(key.ends_with("-mode"), |select| {
                        select.text_size(rems(0.8125)).px(rems(0.375))
                    })
                    .disabled(!self.editable())
                    .when(self.touch(cx), |select| select.min_h(rems(2.75))),
            )
            .into_any_element()
    }
    fn input_element(
        &self,
        key: &str,
        label: String,
        _placeholder: &'static str,
        cx: &App,
    ) -> AnyElement {
        let Some(control) = self.editors.texts.get(key) else {
            return div().into_any_element();
        };
        if matches!(control.change, Change::Width(_)) {
            return div()
                .id(key.to_owned())
                .test_support()
                .child(
                    NumberInput::new(&control.state)
                        .accessibility_label(label)
                        .placeholder("48–800")
                        .disabled(!self.editable())
                        .when(self.touch(cx), |input| input.min_h(rems(2.75))),
                )
                .into_any_element();
        }
        Input::new(&control.state)
            .id(key.to_owned())
            .aria_label(label)
            .disabled(!self.editable())
            .when(matches!(control.change, Change::QuickText(_)), |input| {
                input.text_xs()
            })
            .when(self.touch(cx), |input| input.min_h(rems(2.75)))
            .into_any_element()
    }
    fn sync_filters(
        &mut self,
        path: Option<Vec<usize>>,
        namespace: &str,
        filters: &[ViewFilter],
        mode: ViewFilterMode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.row_ids(namespace, filters.len());
        self.selection(
            format!("{namespace}-mode"),
            if path.is_some() {
                values(&[("all", "All match (AND)"), ("any", "Any match (OR)")])
            } else {
                values(&[("all", "all conditions"), ("any", "any condition")])
            },
            code(&mode),
            Change::Mode(path.clone()),
            w,
            cx,
        );
        for (ix, filter) in filters.iter().enumerate() {
            let key = format!("map-filter-{}", ids[ix]);
            let column = self.column_kind(&filter.column_id, cx);
            self.selection(
                format!("{key}-column"),
                self.column_choices(cx),
                filter.column_id.clone(),
                Change::FilterColumn(path.clone(), ix),
                w,
                cx,
            );
            let mut ops = operators(column);
            if matches!(
                filter.relative_date,
                Some(
                    ViewRelativeDate::ThisWeek
                        | ViewRelativeDate::LastWeek
                        | ViewRelativeDate::NextWeek
                )
            ) {
                ops = values(&[("equals", "is"), ("not_equals", "is not")]);
            }
            self.selection(
                format!("{key}-operator"),
                ops,
                code(&filter.operator),
                Change::FilterOperator(path.clone(), ix),
                w,
                cx,
            );
            self.selection(
                format!("{key}-date"),
                dates(),
                filter
                    .relative_date
                    .map_or_else(|| "date".into(), |v| code(&v)),
                Change::FilterDate(path.clone(), ix),
                w,
                cx,
            );
            let mut checkbox_choices = values(&[
                ("", "Choose value"),
                ("true", "Checked"),
                ("false", "Unchecked"),
            ]);
            checkbox_choices[0].disabled = true;
            self.selection(
                format!("{key}-checkbox"),
                checkbox_choices,
                filter.values.first().cloned().unwrap_or_default(),
                Change::FilterValue(path.clone(), ix),
                w,
                cx,
            );
            self.text(
                format!("{key}-value"),
                filter.values.first().cloned().unwrap_or_default(),
                Change::FilterValue(path.clone(), ix),
                w,
                cx,
            );
            if column == ColumnKind::Date
                && filter.relative_date.is_none()
                && !matches!(
                    filter.operator,
                    ViewFilterOperator::InLastDays | ViewFilterOperator::InNextDays
                )
            {
                self.date_control(
                    format!("{key}-calendar"),
                    filter.values.first().map_or("", String::as_str),
                    Change::FilterValue(path.clone(), ix),
                    w,
                    cx,
                );
            }
            self.text(
                format!("{key}-query"),
                self.editors
                    .choice_queries
                    .get(&key)
                    .cloned()
                    .unwrap_or_default(),
                Change::ChoiceQuery(key),
                w,
                cx,
            );
        }
    }
    fn sync_group(
        &mut self,
        group: &ViewFilterGroup,
        path: Vec<usize>,
        namespace: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_filters(
            Some(path.clone()),
            namespace,
            &group.filters,
            group.mode,
            w,
            cx,
        );
        let ids = self.row_ids(&format!("{namespace}-groups"), group.groups.len());
        for (ix, child) in group.groups.iter().enumerate() {
            let mut next = path.clone();
            next.push(ix);
            self.sync_group(child, next, &format!("map-group-{}", ids[ix]), w, cx);
        }
    }
    pub(super) fn sync_editors(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let settings = self.snapshot(cx);
        if !self.editors.initialized {
            self.editors.initialized = true;
            self.editors.pending_sort = settings.sorts.is_empty();
            self.editors.advanced = settings.filter_group.is_some();
        }
        self.editors.used.clear();
        self.sync_filters(
            None,
            "map-root-filters",
            &settings.filters,
            settings.filter_mode,
            w,
            cx,
        );
        if let Some(group) = &settings.filter_group {
            self.sync_group(group, vec![], "map-root-group", w, cx);
        }
        let ids = self.row_ids("map-sorts", settings.sorts.len());
        let all = self.column_choices(cx);
        let remaining: Vec<_> = all
            .iter()
            .filter(|c| !settings.sorts.iter().any(|s| s.column_id == c.value))
            .cloned()
            .collect();
        for (ix, sort) in settings.sorts.iter().enumerate() {
            let key = format!("map-sort-{}", ids[ix]);
            let mut columns = remaining.clone();
            columns.extend(all.iter().filter(|c| c.value == sort.column_id).cloned());
            self.selection(
                format!("{key}-column"),
                columns,
                sort.column_id.clone(),
                Change::SortColumn(ix),
                w,
                cx,
            );
            self.selection(
                format!("{key}-direction"),
                values(&[("asc", "Ascending"), ("desc", "Descending")]),
                code(&sort.direction),
                Change::SortDirection(ix),
                w,
                cx,
            );
            self.selection(
                format!("{key}-status"),
                values(&[
                    ("label_order", "Label order"),
                    ("alphabetical", "Alphabetical"),
                ]),
                code(&sort.status_sort),
                Change::SortStatus(ix),
                w,
                cx,
            );
        }
        let mut pending = vec![Choice {
            value: String::new(),
            title: "Choose column".into(),
            disabled: true,
        }];
        pending.extend(remaining);
        self.selection(
            "map-pending-sort-column".into(),
            pending,
            String::new(),
            Change::PendingColumn,
            w,
            cx,
        );
        self.selection(
            "map-pending-sort-direction".into(),
            values(&[("asc", "Ascending"), ("desc", "Descending")]),
            code(&self.editors.pending_direction),
            Change::PendingDirection,
            w,
            cx,
        );
        let mut groups = vec![
            ("$groups".into(), "Board groups".into()),
            ("$flat".into(), "No grouping".into()),
        ];
        groups.extend(
            self.columns(cx)
                .iter()
                .filter(|c| c.kind == ColumnKind::Status)
                .map(|c| (c.id.to_string(), c.title.clone())),
        );
        self.selection(
            "map-group-by".into(),
            choices(groups),
            if settings.presentation == ViewPresentation::Flat {
                "$flat".into()
            } else {
                settings
                    .group_by_column_id
                    .map_or_else(|| "$groups".into(), |id| id.to_string())
            },
            Change::GroupBy,
            w,
            cx,
        );
        self.selection(
            "map-group-sort".into(),
            values(&[
                ("label_order:asc", "Order of labels"),
                ("label_order:desc", "Reverse order of labels"),
                ("alphabetical:asc", "A → Z"),
                ("alphabetical:desc", "Z → A"),
            ]),
            format!(
                "{}:{}",
                code(&settings.group_by_status_sort),
                code(&settings.group_by_direction)
            ),
            Change::GroupSort,
            w,
            cx,
        );
        self.text(
            "map-column-query".into(),
            self.editors.column_query.clone(),
            Change::ColumnQuery,
            w,
            cx,
        );
        let mut columns = vec![("$name".into(), 300)];
        columns.extend(
            self.columns(cx)
                .iter()
                .map(|c| (c.id.to_string(), c.width as i32)),
        );
        for (id, width) in columns {
            self.text(
                format!("map-width-{id}"),
                settings
                    .column_widths
                    .iter()
                    .find(|c| c.column_id == id)
                    .map_or(width, |c| c.width)
                    .to_string(),
                Change::Width(id),
                w,
                cx,
            );
        }
        for column in self.columns(cx) {
            let id = column.id.to_string();
            let simple = settings.filters.iter().find(|f| {
                f.column_id == id
                    && matches!(
                        f.operator,
                        ViewFilterOperator::Equals | ViewFilterOperator::Contains
                    )
            });
            self.text(
                format!("map-quick-text-{id}"),
                simple
                    .and_then(|f| f.values.first())
                    .cloned()
                    .unwrap_or_default(),
                Change::QuickText(id),
                w,
                cx,
            );
        }
        let item_filter = settings.filters.iter().find(|f| {
            f.column_id == "$name"
                && matches!(
                    f.operator,
                    ViewFilterOperator::Equals | ViewFilterOperator::Contains
                )
        });
        self.text(
            "map-quick-text-$name".into(),
            item_filter
                .and_then(|f| f.values.first())
                .cloned()
                .unwrap_or_default(),
            Change::QuickText("$name".into()),
            w,
            cx,
        );
        let used = &self.editors.used;
        self.editors.selections.retain(|key, _| used.contains(key));
        self.editors.texts.retain(|key, _| used.contains(key));
        self.editors.dates.retain(|key, _| used.contains(key));
    }
    fn change(&mut self, change: Change, value: String, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let mut next = self.snapshot(cx);
        match change {
            Change::ColumnQuery => {
                self.editors.column_query = value;
                cx.notify();
                return;
            }
            Change::ChoiceQuery(key) => {
                self.editors.choice_queries.insert(key, value);
                cx.notify();
                return;
            }
            Change::FilterColumn(path, ix) => {
                let checkbox = self.column_kind(&value, cx) == ColumnKind::Checkbox;
                if let Some(filter) = filters_mut(&mut next, &path).and_then(|f| f.get_mut(ix)) {
                    filter.column_id = value;
                    filter.operator = ViewFilterOperator::Equals;
                    filter.values = if checkbox {
                        vec!["true".into()]
                    } else {
                        vec![]
                    };
                    filter.current_user = false;
                    filter.relative_date = None;
                }
            }
            Change::FilterOperator(path, ix) => {
                if let Some(filter) = filters_mut(&mut next, &path).and_then(|f| f.get_mut(ix))
                    && let Some(op) = parse(&value)
                {
                    filter.operator = op;
                    if matches!(
                        op,
                        ViewFilterOperator::IsEmpty | ViewFilterOperator::IsNotEmpty
                    ) {
                        filter.values.clear();
                        filter.current_user = false;
                        filter.relative_date = None;
                    }
                    if matches!(
                        op,
                        ViewFilterOperator::InLastDays | ViewFilterOperator::InNextDays
                    ) {
                        filter.values.clear();
                        filter.relative_date = None;
                    }
                    if !matches!(
                        op,
                        ViewFilterOperator::IsEmpty | ViewFilterOperator::IsNotEmpty
                    ) && filter.values.is_empty()
                        && self.column_kind(&filter.column_id, cx) == ColumnKind::Checkbox
                    {
                        filter.values.push("true".into());
                    }
                }
            }
            Change::FilterValue(path, ix) => {
                if let Some(filter) = filters_mut(&mut next, &path).and_then(|f| f.get_mut(ix)) {
                    filter.values = vec![value];
                }
            }
            Change::FilterDate(path, ix) => {
                if let Some(filter) = filters_mut(&mut next, &path).and_then(|f| f.get_mut(ix)) {
                    filter.relative_date = parse(&value);
                    filter.values.clear();
                    if matches!(
                        filter.relative_date,
                        Some(
                            ViewRelativeDate::ThisWeek
                                | ViewRelativeDate::LastWeek
                                | ViewRelativeDate::NextWeek
                        )
                    ) {
                        filter.operator = ViewFilterOperator::Equals;
                    }
                }
            }
            Change::Mode(path) => {
                if let Some(mode) = parse(&value) {
                    if let Some(path) = path {
                        if let Some(group) = group_mut(&mut next, &path) {
                            group.mode = mode;
                        }
                    } else {
                        next.filter_mode = mode;
                    }
                }
            }
            Change::SortColumn(ix) => {
                if let Some(sort) = next.sorts.get_mut(ix) {
                    sort.column_id = value;
                }
            }
            Change::SortDirection(ix) => {
                if let (Some(sort), Some(direction)) = (next.sorts.get_mut(ix), parse(&value)) {
                    sort.direction = direction;
                }
            }
            Change::SortStatus(ix) => {
                if let (Some(sort), Some(order)) = (next.sorts.get_mut(ix), parse(&value)) {
                    sort.status_sort = order;
                }
            }
            Change::PendingColumn => {
                if value.is_empty() {
                    return;
                }
                let mut sort = ViewSort::new(value);
                sort.direction = self.editors.pending_direction;
                next.sorts.push(sort);
                self.editors.pending_sort = false;
            }
            Change::PendingDirection => {
                if let Some(direction) = parse(&value) {
                    self.editors.pending_direction = direction;
                }
                cx.notify();
                return;
            }
            Change::GroupBy => {
                next.presentation = if value == "$flat" {
                    ViewPresentation::Flat
                } else {
                    ViewPresentation::Grouped
                };
                next.group_by_column_id = Uuid::parse_str(&value).ok();
                next.collapsed_group_ids.clear();
            }
            Change::GroupSort => {
                if let Some((order, direction)) = value.split_once(':')
                    && let (Some(order), Some(direction)) = (parse(order), parse(direction))
                {
                    next.group_by_status_sort = order;
                    next.group_by_direction = direction;
                }
            }
            Change::Width(id) => {
                if let Ok(width) = value.parse::<i32>() {
                    next.column_widths.retain(|c| c.column_id != id);
                    next.column_widths.push(ViewColumnWidth::new(id, width));
                } else {
                    return;
                }
            }
            Change::QuickText(id) => {
                let column = self.column_kind(&id, cx);
                next.filters.retain(|f| f.column_id != id);
                if !value.is_empty() {
                    let mut filter = ViewFilter::new(
                        id,
                        if column == ColumnKind::Number {
                            ViewFilterOperator::Equals
                        } else {
                            ViewFilterOperator::Contains
                        },
                    );
                    filter.values = vec![value];
                    next.filters.push(filter);
                }
            }
        }
        self.edit(next, w, cx);
    }
    pub(super) fn clear_disabled(&self, cx: &App) -> bool {
        self.section == Section::Layout
            || (self.section == Section::Sort && self.snapshot(cx).sorts.is_empty())
    }
    pub(super) fn clear_section(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.snapshot(cx);
        match self.section {
            Section::Person | Section::Filters => {
                next.filters.clear();
                next.filter_group = None;
            }
            Section::Sort => next.sorts.clear(),
            Section::Columns => next.hidden_column_ids.clear(),
            Section::Groups => {
                next.group_ids.clear();
                next.group_by_column_id = None;
                next.presentation = ViewPresentation::Grouped;
            }
            Section::Layout => return,
        }
        self.edit(next, w, cx);
    }
    pub(super) fn refresh_facets(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.refresh_status_labels(w, cx);
        if !matches!(self.section, Section::Person | Section::Filters) {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let map = owner.read(cx);
        let (binding, board) = (map.binding.clone(), map.board);
        let settings = self.snapshot(cx);
        let mut ids: Vec<_> = map
            .columns
            .iter()
            .filter(|c| {
                if self.section == Section::Person {
                    c.kind == ColumnKind::People
                } else {
                    !matches!(
                        c.kind,
                        ColumnKind::Formula | ColumnKind::Files | ColumnKind::Doc
                    )
                }
            })
            .map(|c| c.id.to_string())
            .collect();
        if self.section == Section::Filters {
            ids.insert(0, "$name".into());
        }
        self.editors.facet_generation = self.editors.facet_generation.wrapping_add(1);
        let generation = self.editors.facet_generation;
        self.editors.facets_loading = true;
        self.editors.facets_error = None;
        self.editors.facet_request = Some(cx.spawn_in(w, async move |state, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let mut result = ViewFacets::default();
            let mut failure = None;
            for batch in ids.chunks(12) {
                match session::read_view_facets(
                    &binding,
                    board,
                    &ViewFacetsQuery::new(settings.clone(), batch.to_vec()),
                    cx.background_executor(),
                )
                .await
                {
                    Ok(report) => {
                        result.matched_items = report.matched_items;
                        result.columns.extend(report.columns);
                        result.issues.extend(report.issues);
                    }
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
            let _ = state.update_in(cx, |state, _, cx| {
                if state.editors.facet_generation != generation {
                    return;
                }
                state.editors.facet_request = None;
                state.editors.facets_loading = false;
                if let Some(error) = failure {
                    state.editors.facets_error = Some(match error {
                        EditError::ViewValidation(reason) => reason.message().to_owned(),
                        _ => "Counts could not be refreshed. Try again.".into(),
                    });
                } else {
                    state.editors.facets = Some(result);
                }
                cx.notify();
            });
        }));
        self.refresh_principals(w, cx);
        cx.notify();
    }
    pub(super) fn invalidate_status_labels(&mut self) {
        self.editors.status_labels.clear();
        self.editors.status_request = None;
        self.editors.status_loading = false;
        self.editors.status_error = None;
        self.editors.status_generation = self.editors.status_generation.wrapping_add(1);
    }
    fn status_choices(&self, column: Uuid, cx: &App) -> Option<Vec<StatusChoice>> {
        self.editors
            .status_labels
            .get(&column)
            .cloned()
            .or_else(|| {
                self.owner
                    .upgrade()
                    .and_then(|map| map.read(cx).owner.upgrade())
                    .and_then(|table| {
                        table
                            .read(cx)
                            .status
                            .choices(column)
                            .map(<[StatusChoice]>::to_vec)
                    })
            })
    }
    pub(super) fn refresh_status_labels(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editors.status_loading {
            return;
        }
        let columns = self
            .columns(cx)
            .into_iter()
            .filter(|column| column.kind == ColumnKind::Status)
            .filter(|column| !self.editors.status_labels.contains_key(&column.id))
            .map(|column| column.id)
            .collect::<Vec<_>>();
        if columns.is_empty() {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let map = owner.read(cx);
        let (binding, board) = (map.binding.clone(), map.board);
        let actor = map.owner.upgrade().and_then(|table| {
            table
                .read(cx)
                .columns
                .accepted
                .as_ref()
                .map(|columns| columns.actor_id)
        });
        self.editors.status_generation = self.editors.status_generation.wrapping_add(1);
        let generation = self.editors.status_generation;
        self.editors.status_loading = true;
        self.editors.status_error = None;
        self.editors.status_request = Some(cx.spawn_in(w, async move |state, cx| {
            let results = futures::future::join_all(columns.into_iter().map(|column| {
                let (binding, executor) = (&binding, cx.background_executor());
                async move {
                    (
                        column,
                        session::read_status_labels(binding, board, column, executor).await,
                    )
                }
            }))
            .await;
            let _ = state.update_in(cx, |state, _, cx| {
                if state.editors.status_generation != generation {
                    return;
                }
                state.editors.status_request = None;
                state.editors.status_loading = false;
                for (column, result) in results {
                    match result {
                        Ok(labels)
                            if labels.column_id == column
                                && actor.is_none_or(|actor| labels.actor_id == actor) =>
                        {
                            state.editors.status_labels.insert(column, labels.choices);
                        }
                        _ => {
                            state.editors.status_error =
                                Some("Status labels could not be refreshed. Try again.".into())
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn status_feedback(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(self.editors.status_loading, |body| {
                body.child(
                    div()
                        .id("map-status-labels-loading")
                        .role(Role::Status)
                        .text_xs()
                        .child("Loading status labels…"),
                )
            })
            .when_some(self.editors.status_error.as_ref(), |body, error| {
                body.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                )
                .child(
                    self.button("map-retry-status-labels", cx)
                        .label("Retry status labels")
                        .on_click(
                            cx.listener(|settings, _, w, cx| settings.refresh_status_labels(w, cx)),
                        ),
                )
            })
            .into_any_element()
    }
    fn refresh_principals(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let map = owner.read(cx);
        let (binding, board) = (map.binding.clone(), map.board);
        let snapshot = self.snapshot(cx);
        let people_columns: HashSet<_> = map
            .columns
            .iter()
            .filter(|column| column.kind == ColumnKind::People)
            .map(|column| column.id.to_string())
            .collect();
        let mut retained = Vec::new();
        fn collect(
            filters: &[ViewFilter],
            group: Option<&ViewFilterGroup>,
            ids: &mut Vec<String>,
            people: &HashSet<String>,
        ) {
            ids.extend(
                filters
                    .iter()
                    .filter(|f| people.contains(&f.column_id))
                    .flat_map(|f| f.values.iter().cloned()),
            );
            if let Some(group) = group {
                collect(&group.filters, None, ids, people);
                for child in &group.groups {
                    collect(&[], Some(child), ids, people);
                }
            }
        }
        collect(
            &snapshot.filters,
            snapshot.filter_group.as_ref(),
            &mut retained,
            &people_columns,
        );
        retained.sort();
        retained.dedup();
        self.editors.principal_generation = self.editors.principal_generation.wrapping_add(1);
        let generation = self.editors.principal_generation;
        self.editors.principals_loading = true;
        self.editors.principals_error = None;
        self.editors.principal_request = Some(cx.spawn_in(w, async move |state, cx| {
            let result =
                session::read_view_principals(&binding, board, &retained, cx.background_executor())
                    .await;
            let _ = state.update_in(cx, |state, _, cx| {
                if state.editors.principal_generation != generation {
                    return;
                }
                state.editors.principals_loading = false;
                state.editors.principal_request = None;
                match result {
                    Ok(people) => state.editors.principals = people,
                    Err(error) => {
                        state.editors.principals_error = Some(match error {
                            EditError::ViewValidation(reason) => reason.message().into(),
                            _ => "People could not be refreshed. Try again.".into(),
                        })
                    }
                }
                cx.notify();
            });
        }));
    }
}

impl MapSettings {
    fn summary_column(&self, id: &str, cx: &App) -> String {
        if id == "$name" {
            return "Name".into();
        }
        if id == "$group" {
            return "Group".into();
        }
        if let Some(column) = self.columns(cx).iter().find(|c| c.id.to_string() == id) {
            return column.title.clone();
        }
        self.owner
            .upgrade()
            .and_then(|map| map.read(cx).owner.upgrade())
            .and_then(|table| {
                table
                    .read(cx)
                    .columns
                    .accepted
                    .as_ref()
                    .and_then(|columns| {
                        columns
                            .hidden_columns
                            .iter()
                            .find(|c| c.id.to_string() == id)
                    })
                    .map(|c| c.title.clone())
            })
            .unwrap_or_else(|| "Unavailable column".into())
    }
    fn summary_filter(&self, filter: &ViewFilter, cx: &App) -> String {
        let kind = self.column_kind(&filter.column_id, cx);
        let choices = self.filter_choices(filter, cx);
        let mut values: Vec<String> = filter
            .values
            .iter()
            .map(|value| {
                if filter.column_id == "$group"
                    || matches!(
                        kind,
                        ColumnKind::People | ColumnKind::Status | ColumnKind::Dropdown
                    )
                {
                    choices.iter().find(|(id, _)| id == value).map_or_else(
                        || {
                            if kind == ColumnKind::People {
                                "Unavailable person".into()
                            } else {
                                value.clone()
                            }
                        },
                        |(_, title)| {
                            if title.is_empty() {
                                "Empty".into()
                            } else {
                                title.clone()
                            }
                        },
                    )
                } else if kind == ColumnKind::Checkbox {
                    if value == "true" {
                        "Checked".into()
                    } else {
                        "Unchecked".into()
                    }
                } else {
                    value.clone()
                }
            })
            .collect();
        if filter.current_user {
            values.insert(0, "Current user".into());
        }
        if let Some(date) = filter.relative_date {
            values.push(code(&date).replace('_', " "));
        }
        format!(
            "{} {}{}{}",
            self.summary_column(&filter.column_id, cx),
            operator_label(filter.operator),
            if values.is_empty() {
                String::new()
            } else {
                format!(" {}", values.join(", "))
            },
            if matches!(
                filter.operator,
                ViewFilterOperator::InLastDays | ViewFilterOperator::InNextDays
            ) {
                " days"
            } else {
                ""
            }
        )
    }
    fn summary_group(&self, group: &ViewFilterGroup, cx: &App) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_1()
            .pl_3()
            .child(
                div()
                    .font_semibold()
                    .child(if group.mode == ViewFilterMode::All {
                        "All match (AND)"
                    } else {
                        "Any match (OR)"
                    }),
            );
        for filter in &group.filters {
            body = body.child(self.summary_filter(filter, cx));
        }
        for child in &group.groups {
            body = body.child(self.summary_group(child, cx));
        }
        body.into_any_element()
    }
    pub(super) fn render_summary(&self, settings: &ViewSettings, cx: &App) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_sm()
            .child(div().font_semibold().child("Filters"));
        if settings.filters.is_empty() && settings.filter_group.is_none() {
            body = body.child("No filters");
        }
        for (ix, filter) in settings.filters.iter().enumerate() {
            body = body.child(format!(
                "{}{}",
                if ix == 0 {
                    ""
                } else if settings.filter_mode == ViewFilterMode::All {
                    "AND "
                } else {
                    "OR "
                },
                self.summary_filter(filter, cx)
            ));
        }
        if let Some(group) = &settings.filter_group {
            if !settings.filters.is_empty() {
                body = body.child("AND");
            }
            body = body.child(self.summary_group(group, cx));
        }
        body = body.child(div().font_semibold().child("Sort"));
        if settings.sorts.is_empty() {
            body = body.child("No sorting");
        }
        for sort in &settings.sorts {
            body = body.child(format!(
                "{} · {}{}",
                self.summary_column(&sort.column_id, cx),
                if sort.direction == ViewSortDirection::Asc {
                    "Ascending"
                } else {
                    "Descending"
                },
                if self.column_kind(&sort.column_id, cx) == ColumnKind::Status
                    && sort.column_id != "$group"
                {
                    format!(
                        " · {}",
                        if code(&sort.status_sort) == "alphabetical" {
                            "Alphabetical"
                        } else {
                            "Label order"
                        }
                    )
                } else {
                    String::new()
                }
            ));
        }
        let names = self.group_choices(cx);
        let group_name = |id: &String| {
            names
                .iter()
                .find(|(value, _)| value == id)
                .map_or_else(|| "Unavailable group".into(), |(_, name)| name.clone())
        };
        body = body.child(format!(
            "Groups: {}",
            if settings.group_ids.is_empty() {
                "All groups".into()
            } else {
                settings
                    .group_ids
                    .iter()
                    .map(group_name)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        ));
        body = body.child(if settings.presentation == ViewPresentation::Flat {
            "No grouping".into()
        } else if let Some(id) = settings.group_by_column_id {
            format!("Grouped by {}", self.summary_column(&id.to_string(), cx))
        } else {
            "Grouped by board groups".into()
        });
        if settings.group_by_column_id.is_some() {
            body = body.child(format!(
                "{} · {}{}",
                if settings.show_empty_groups {
                    "Show empty groups"
                } else {
                    "Hide empty groups"
                },
                if code(&settings.group_by_status_sort) == "alphabetical" {
                    "Alphabetical"
                } else {
                    "Order of labels"
                },
                if settings.group_by_direction == ViewSortDirection::Desc {
                    " (reversed)"
                } else {
                    ""
                }
            ));
        }
        if let Some(id) = settings.location_column_id {
            body = body.child(format!(
                "Locations: {}",
                self.summary_column(&id.to_string(), cx)
            ));
        }
        if let Some(id) = settings.status_column_id {
            body = body.child(format!(
                "Status column: {}",
                self.summary_column(&id.to_string(), cx)
            ));
        }
        if let Some(id) = settings.date_column_id {
            body = body.child(format!(
                "Calendar dates: {}",
                self.summary_column(&id.to_string(), cx)
            ));
        }
        if let Some(id) = settings.end_date_column_id {
            body = body.child(format!(
                "End date: {}",
                self.summary_column(&id.to_string(), cx)
            ));
        }
        if let Some(note) = &settings.configuration_note {
            body = body.child(note.clone());
        }
        body = body.child(format!(
            "Hidden columns: {}",
            if settings.hidden_column_ids.is_empty() {
                "None".into()
            } else {
                settings
                    .hidden_column_ids
                    .iter()
                    .map(|id| self.summary_column(id, cx))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        ));
        if !settings.column_order.is_empty() {
            body = body.child(format!(
                "Column order: {}",
                settings
                    .column_order
                    .iter()
                    .map(|id| self.summary_column(id, cx))
                    .collect::<Vec<_>>()
                    .join(" → ")
            ));
        }
        if !settings.column_widths.is_empty() {
            body = body.child(format!(
                "Widths: {}",
                settings
                    .column_widths
                    .iter()
                    .map(|c| format!("{} {}px", self.summary_column(&c.column_id, cx), c.width))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !settings.collapsed_group_ids.is_empty() {
            body = body.child(format!(
                "Collapsed: {}",
                settings
                    .collapsed_group_ids
                    .iter()
                    .map(group_name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !settings.search.is_empty() {
            body = body.child(format!("Saved search: “{}”", settings.search));
        }
        body.into_any_element()
    }
    pub(super) fn section_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("map-settings-sections")
            .role(Role::Group)
            .aria_label("View settings sections")
            .test_support()
            .flex_none()
            .flex()
            .gap_1()
            .overflow_x_scroll()
            .py_2()
            .px_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(
                Section::ALL
                    .into_iter()
                    .filter(|section| {
                        (self.accepted.kind != ViewKind::Charts
                            || matches!(section, Section::Person | Section::Filters))
                            && (self.accepted.kind != ViewKind::Table
                                || *section != Section::Layout)
                    })
                    .map(|section| {
                        self.button(format!("map-section-{}", section.key()), cx)
                            .label(section.label())
                            .ghost()
                            .border_0()
                            .line_height(gpui_kit::relative(1.2))
                            .when(self.section == section, |mut button| {
                                button.style().box_shadow = Some(vec![
                                    gpui_kit::BoxShadow::new(px(0.), px(-2.), cx.theme().link)
                                        .inset(),
                                ]);
                                button
                                    .bg(cx.theme().selection)
                                    .text_color(cx.theme().foreground)
                            })
                            .selected(self.section == section)
                            .toggled(self.section == section)
                            .min_h(rems(2.75))
                            .px_3()
                            .py_2()
                            .flex_none()
                            .disabled(self.saving)
                            .on_click(cx.listener(move |settings, _, w, cx| {
                                settings.change_section(section, w, cx)
                            }))
                    }),
            )
            .into_any_element()
    }
    pub(super) fn switch_filters(&self, cx: &mut Context<Self>) -> AnyElement {
        settings_button(
            "map-switch-filters",
            if self.editors.advanced {
                "Switch to quick filters"
            } else {
                "Switch to advanced filters"
            },
            self.touch(cx),
        )
        .px_1()
        .disabled(self.saving)
        .on_click(cx.listener(|settings, _, _, cx| {
            settings.editors.advanced = !settings.editors.advanced;
            cx.notify();
        }))
        .into_any_element()
    }
    pub(super) fn render_editor(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.section {
            Section::Person | Section::Filters => {
                if self.editors.advanced {
                    self.advanced(w, cx)
                } else {
                    self.quick(cx)
                }
            }
            Section::Sort => self.sorts(cx),
            Section::Columns => self.column_presentation(cx),
            Section::Groups => self.grouping(w, cx),
            Section::Layout => div().into_any_element(),
        }
    }
    fn quick_toggle(
        &mut self,
        column: String,
        value: String,
        people: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.snapshot(cx);
        let old = next
            .filters
            .iter()
            .find(|f| {
                f.column_id == column
                    && matches!(
                        f.operator,
                        ViewFilterOperator::Equals | ViewFilterOperator::Contains
                    )
            })
            .cloned();
        let mut values = old.as_ref().map_or_else(Vec::new, |f| f.values.clone());
        if values.contains(&value) {
            values.retain(|v| v != &value);
        } else {
            values.push(value);
        }
        let current_user = old.is_some_and(|f| f.current_user);
        next.filters.retain(|f| f.column_id != column);
        if !values.is_empty() || current_user {
            let mut filter = ViewFilter::new(
                column,
                if people {
                    ViewFilterOperator::Contains
                } else {
                    ViewFilterOperator::Equals
                },
            );
            filter.values = values;
            filter.current_user = current_user;
            next.filters.push(filter);
        }
        self.edit(next, w, cx);
    }
    fn quick_blank(&mut self, column: String, w: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.snapshot(cx);
        let blank = next
            .filters
            .iter()
            .any(|f| f.column_id == column && f.operator == ViewFilterOperator::IsEmpty);
        next.filters.retain(|f| f.column_id != column);
        if !blank {
            next.filters
                .push(ViewFilter::new(column, ViewFilterOperator::IsEmpty));
        }
        self.edit(next, w, cx);
    }
    fn actor_id(&self, cx: &App) -> Option<Uuid> {
        self.owner
            .upgrade()
            .and_then(|map| map.read(cx).owner.upgrade())
            .and_then(|table| {
                table
                    .read(cx)
                    .columns
                    .accepted
                    .as_ref()
                    .map(|columns| columns.actor_id)
            })
    }
    fn choice_color(&self, column: &str, value: &str, cx: &App) -> Option<gpui_kit::Hsla> {
        let id = Uuid::parse_str(column).ok()?;
        let color = if self.column_kind(column, cx) == ColumnKind::Status {
            self.status_choices(id, cx)?
                .into_iter()
                .find(|label| label.key == value)?
                .color
        } else {
            self.columns(cx)
                .into_iter()
                .find(|column| column.id == id)?
                .labels
                .into_iter()
                .find(|label| label.id == value)?
                .color
        };
        gpui_kit::Hsla::parse_hex(&color).ok()
    }
    fn count_label(&self, column: &str, value: &str) -> String {
        self.editors
            .facets
            .as_ref()
            .and_then(|f| f.columns.iter().find(|c| c.column_id == column))
            .and_then(|c| c.values.iter().find(|v| v.value == value))
            .filter(|v| v.count > 0)
            .map_or_else(String::new, |v| format!(" {}", v.count))
    }
    fn filter_badge(&self, id: &str) -> Option<AnyElement> {
        self.editors
            .principals
            .iter()
            .find(|p| p.id == id)
            .map(|p| crate::groups::text_cell::person_badge(id, Some(p)))
    }

    fn quick_button(
        &self,
        id: String,
        label: SharedString,
        count: String,
        badge: Option<AnyElement>,
        cx: &App,
    ) -> Button {
        self.button(id, cx)
            .accessibility_label(format!("{label}{count}"))
            .h_auto()
            .min_h(rems(if self.touch(cx) { 2.75 } else { 2. }))
            .w_full()
            .min_w_0()
            .px_2()
            .py(rems(0.4375))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(rems(0.3125))
                    .children(badge)
                    .child(div().min_w_0().truncate().text_xs().child(label))
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .text_size(rems(0.6875))
                            .text_color(cx.theme().muted_foreground)
                            .child(count.trim().to_owned()),
                    ),
            )
    }
    fn quick(&self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.snapshot(cx);
        let people_only = self.section == Section::Person;
        let columns: Vec<_> = self
            .columns(cx)
            .into_iter()
            .filter(|c| {
                if people_only {
                    c.kind == ColumnKind::People
                } else {
                    !matches!(
                        c.kind,
                        ColumnKind::Formula | ColumnKind::Files | ColumnKind::Doc
                    )
                }
            })
            .collect();
        let mut columns: Vec<_> = columns
            .into_iter()
            .map(|c| (c.id.to_string(), c.title.clone(), kind(c.kind), Some(c)))
            .collect();
        if !people_only {
            columns.insert(0, ("$name".into(), "Item".into(), ColumnKind::Text, None));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().font_semibold().child(if people_only {
                "People columns"
            } else {
                "All columns"
            }));
        if self.editors.facets_loading {
            body = body.child(
                div()
                    .id("map-facets-loading")
                    .role(Role::Status)
                    .text_sm()
                    .child("Updating counts…"),
            );
        }
        if self.editors.principals_loading {
            body = body.child(
                div()
                    .id("map-principals-loading")
                    .role(Role::Status)
                    .text_sm()
                    .child("Loading people…"),
            );
        }
        if let Some(error) = self
            .editors
            .facets_error
            .as_ref()
            .or(self.editors.principals_error.as_ref())
        {
            body = body
                .child(
                    div()
                        .id("map-filter-choices-error")
                        .test_support()
                        .role(Role::Status)
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                )
                .child(
                    self.button("map-retry-filter-choices", cx)
                        .label("Retry filter choices")
                        .on_click(cx.listener(|settings, _, w, cx| settings.refresh_facets(w, cx))),
                );
        }
        let touch = self.touch(cx);
        let mut grid = div()
            .id("map-quick-columns")
            .flex()
            .items_start()
            .gap_4()
            .pb_5()
            .when(touch, |grid| grid.flex_wrap())
            .when(!touch, |grid| grid.overflow_x_scroll());
        for (id, title, normalized, metadata) in &columns {
            let id = id.clone();
            let normalized = *normalized;
            let simple = snapshot.filters.iter().find(|f| {
                f.column_id == id
                    && matches!(
                        f.operator,
                        ViewFilterOperator::Equals | ViewFilterOperator::Contains
                    )
            });
            let mut list = div()
                .id(format!("map-quick-values-{id}"))
                .flex()
                .flex_col()
                .gap(rems(0.375))
                .min_w_0()
                .max_h(rems(14.5))
                .overflow_y_scroll()
                .pr_1();
            if normalized == ColumnKind::People {
                let dynamic = simple.is_some_and(|f| f.current_user);
                let col = id.clone();
                list = list.child(
                    self.quick_button(
                        format!("map-quick-{id}-me"),
                        "Me (dynamic)".into(),
                        self.actor_id(cx).map_or_else(String::new, |actor| {
                            self.count_label(&id, &actor.to_string())
                        }),
                        self.actor_id(cx)
                            .and_then(|actor| self.filter_badge(&actor.to_string())),
                        cx,
                    )
                    .selected(dynamic)
                    .toggled(dynamic)
                    .disabled(!self.editable())
                    .on_click(cx.listener(move |settings, _, w, cx| {
                        let mut next = settings.snapshot(cx);
                        let old = next
                            .filters
                            .iter()
                            .find(|f| {
                                f.column_id == col
                                    && matches!(
                                        f.operator,
                                        ViewFilterOperator::Equals | ViewFilterOperator::Contains
                                    )
                            })
                            .cloned();
                        let mut filter = ViewFilter::new(col.clone(), ViewFilterOperator::Contains);
                        filter.values = old.as_ref().map_or_else(Vec::new, |f| f.values.clone());
                        filter.current_user = !old.is_some_and(|f| f.current_user);
                        next.filters.retain(|f| f.column_id != col);
                        if filter.current_user || !filter.values.is_empty() {
                            next.filters.push(filter);
                        }
                        settings.edit(next, w, cx);
                    })),
                )
            }
            let options: Vec<(String, String)> = if normalized == ColumnKind::People {
                self.editors
                    .principals
                    .iter()
                    .map(|p| {
                        (
                            p.id.clone(),
                            if p.label.is_empty() {
                                p.name.clone()
                            } else {
                                p.label.clone()
                            },
                        )
                    })
                    .collect()
            } else if normalized == ColumnKind::Status {
                Uuid::parse_str(&id)
                    .ok()
                    .and_then(|column| self.status_choices(column, cx))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|label| label.state == 0 && label.key != "empty")
                    .map(|label| (label.key, label.label))
                    .collect()
            } else if normalized == ColumnKind::Dropdown {
                metadata
                    .iter()
                    .flat_map(|column| column.labels.iter())
                    .filter(|label| !label.archived)
                    .map(|l| (l.id.to_string(), l.name.clone()))
                    .collect()
            } else if normalized == ColumnKind::Checkbox {
                vec![
                    ("true".into(), "Checked".into()),
                    ("false".into(), "Unchecked".into()),
                ]
            } else if matches!(normalized, ColumnKind::Text | ColumnKind::Number) {
                self.editors
                    .facets
                    .as_ref()
                    .and_then(|r| r.columns.iter().find(|c| c.column_id == id))
                    .map_or_else(Vec::new, |c| {
                        c.values
                            .iter()
                            .filter(|v| !v.value.is_empty())
                            .map(|v| (v.value.clone(), v.label.clone()))
                            .collect()
                    })
            } else {
                vec![]
            };
            if matches!(normalized, ColumnKind::Text | ColumnKind::Number) {
                list = list.child(self.input_element(
                    &format!("map-quick-text-{id}"),
                    format!("Filter {}", title),
                    if normalized == ColumnKind::Number {
                        "Equals…"
                    } else {
                        "Contains…"
                    },
                    cx,
                ));
            }
            for (value, label) in options {
                let selected = simple.is_some_and(|f| f.values.contains(&value));
                let col = id.clone();
                let people = matches!(normalized, ColumnKind::People | ColumnKind::Dropdown);
                let label = if label.is_empty() {
                    "Empty".into()
                } else {
                    SharedString::from(label)
                };
                list = list.child(
                    self.quick_button(
                        format!("map-quick-{id}-{value}"),
                        label,
                        self.count_label(&id, &value),
                        if normalized == ColumnKind::People {
                            self.filter_badge(&value)
                        } else {
                            None
                        },
                        cx,
                    )
                    .selected(selected)
                    .toggled(selected)
                    .disabled(!self.editable())
                    .when(self.touch(cx), |b| b.min_h(rems(2.75)))
                    .on_click(cx.listener(move |settings, _, w, cx| {
                        settings.quick_toggle(col.clone(), value.clone(), people, w, cx)
                    })),
                );
            }
            if normalized == ColumnKind::Date {
                for choice in dates().into_iter().filter(|c| c.value != "date") {
                    let col = id.clone();
                    let date: ViewRelativeDate = parse(&choice.value).unwrap();
                    let selected = simple.is_some_and(|f| f.relative_date == Some(date));
                    list = list.child(
                        self.quick_button(
                            format!("map-quick-{id}-{}", choice.value),
                            choice.title,
                            String::new(),
                            None,
                            cx,
                        )
                        .selected(selected)
                        .toggled(selected)
                        .disabled(!self.editable())
                        .on_click(cx.listener(
                            move |settings, _, w, cx| {
                                let mut next = settings.snapshot(cx);
                                let selected = next
                                    .filters
                                    .iter()
                                    .any(|f| f.column_id == col && f.relative_date == Some(date));
                                next.filters.retain(|f| f.column_id != col);
                                if !selected {
                                    let mut filter =
                                        ViewFilter::new(col.clone(), ViewFilterOperator::Equals);
                                    filter.relative_date = Some(date);
                                    next.filters.push(filter);
                                }
                                settings.edit(next, w, cx);
                            },
                        )),
                    );
                }
            }
            if self
                .editors
                .facets
                .as_ref()
                .and_then(|r| r.columns.iter().find(|c| c.column_id == id))
                .is_some_and(|c| c.has_more)
                && matches!(normalized, ColumnKind::Text | ColumnKind::Number)
            {
                list = list.child(
                    div()
                        .text_sm()
                        .child("First 100 values. Use advanced filters to enter another value."),
                );
            }
            let selected = snapshot
                .filters
                .iter()
                .any(|f| f.column_id == id && f.operator == ViewFilterOperator::IsEmpty);
            let col = id.clone();
            list = list.child(
                self.quick_button(
                    format!("map-quick-{id}-blank"),
                    if normalized == ColumnKind::People {
                        "Unassigned"
                    } else {
                        "Blank"
                    }
                    .into(),
                    self.count_label(&id, ""),
                    None,
                    cx,
                )
                .selected(selected)
                .toggled(selected)
                .disabled(!self.editable())
                .on_click(
                    cx.listener(move |settings, _, w, cx| settings.quick_blank(col.clone(), w, cx)),
                ),
            );
            grid = grid.child(
                div()
                    .flex()
                    .flex_col()
                    .when(touch, |column| column.min_w(rems(9.375)).flex_1())
                    .when(!touch, |column| column.w(rems(9.375)).flex_none())
                    .child(
                        div()
                            .text_size(rems(0.8125))
                            .pb_3()
                            .text_color(cx.theme().muted_foreground)
                            .child(title.clone()),
                    )
                    .child(list),
            );
        }
        if columns.is_empty() {
            body = body.child(
                "No people columns on this board. Add a people column to filter by a person.",
            );
        }
        body.when(
            !people_only && (self.editors.status_loading || self.editors.status_error.is_some()),
            |body| body.child(self.status_feedback(cx)),
        )
        .child(grid)
        .into_any_element()
    }
    fn filter_choices(&self, filter: &ViewFilter, cx: &App) -> Vec<(String, String)> {
        let k = self.column_kind(&filter.column_id, cx);
        if filter.column_id == "$group" {
            self.group_choices(cx)
        } else if k == ColumnKind::Status {
            Uuid::parse_str(&filter.column_id)
                .ok()
                .and_then(|column| self.status_choices(column, cx))
                .unwrap_or_default()
                .into_iter()
                .filter(|label| label.state == 0 && label.key != "empty")
                .map(|label| (label.key, label.label))
                .collect()
        } else if k == ColumnKind::People {
            self.editors
                .principals
                .iter()
                .map(|p| {
                    (
                        p.id.clone(),
                        if p.label.is_empty() {
                            p.name.clone()
                        } else {
                            p.label.clone()
                        },
                    )
                })
                .collect()
        } else {
            self.columns(cx)
                .iter()
                .find(|c| c.id.to_string() == filter.column_id)
                .map_or_else(Vec::new, |c| {
                    c.labels
                        .iter()
                        .filter(|label| !label.archived)
                        .map(|l| (l.id.to_string(), l.name.clone()))
                        .collect()
                })
        }
    }
    fn choice_picker(
        &self,
        key: &str,
        path: Option<Vec<usize>>,
        ix: usize,
        filter: &ViewFilter,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options = self.filter_choices(filter, cx);
        let mut names: Vec<_> = options
            .iter()
            .filter(|(id, _)| filter.values.contains(id))
            .map(|(_, name)| name.clone())
            .collect();
        if filter.current_user {
            names.insert(0, "Current user".into());
        }
        let unknown: Vec<_> = filter
            .values
            .iter()
            .filter(|id| !options.iter().any(|(value, _)| value == *id))
            .cloned()
            .collect();
        let mut label = if names.is_empty() && unknown.is_empty() {
            "Choose values".into()
        } else {
            names.join(", ")
        };
        if !unknown.is_empty() {
            label.push_str(&format!(" · {} unavailable", unknown.len()));
        }
        let owner = cx.weak_entity();
        let name = key.to_owned();
        let current_filter = filter.clone();
        Popover::new(format!("{key}-picker"))
            .trigger_style(gpui_kit::StyleRefinement::default().w_full().min_w_0())
            .trigger(
                self.button(format!("{key}-values"), cx)
                    .label(label)
                    .icon(IconName::ChevronDown)
                    .accessibility_label(format!("Filter {} values", ix + 1))
                    .w_full()
                    .min_w_0()
                    .disabled(!self.editable()),
            )
            .content(move |_, _, cx| {
                owner
                    .update(cx, |settings, cx| {
                        settings.choice_contents(&name, path.clone(), ix, &current_filter, cx)
                    })
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .into_any_element()
    }
    fn choice_contents(
        &self,
        key: &str,
        path: Option<Vec<usize>>,
        ix: usize,
        filter: &ViewFilter,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options = self.filter_choices(filter, cx);
        let unknown: Vec<_> = filter
            .values
            .iter()
            .filter(|id| !options.iter().any(|(value, _)| value == *id))
            .cloned()
            .collect();
        let current = self.column_kind(&filter.column_id, cx) == ColumnKind::People;
        let query = self
            .editors
            .choice_queries
            .get(key)
            .cloned()
            .unwrap_or_default()
            .to_lowercase();
        let mut content = div()
            .id(format!("{key}-choice-options"))
            .flex()
            .flex_col()
            .gap_2()
            .w(rems(17.))
            .max_h(rems(20.))
            .overflow_y_scroll()
            .child(self.input_element(
                &format!("{key}-query"),
                format!("Search Filter {} values", ix + 1),
                "Search",
                cx,
            ));
        if self.column_kind(&filter.column_id, cx) == ColumnKind::Status
            && (self.editors.status_loading || self.editors.status_error.is_some())
        {
            content = content.child(self.status_feedback(cx));
        }
        if current && self.editors.principals_loading {
            content = content.child(
                div()
                    .id(format!("{key}-people-loading"))
                    .role(Role::Status)
                    .text_sm()
                    .child("Loading people…"),
            );
        }
        if current && let Some(error) = &self.editors.principals_error {
            content = content
                .child(
                    div()
                        .id(format!("{key}-people-error"))
                        .role(Role::Status)
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                )
                .child(
                    self.button(format!("{key}-people-retry"), cx)
                        .label("Retry people")
                        .disabled(self.saving)
                        .on_click(
                            cx.listener(|settings, _, w, cx| settings.refresh_principals(w, cx)),
                        ),
                );
        }
        if current {
            let path = path.clone();
            content = content.child(
                self.checkbox(format!("{key}-current-user"), cx)
                    .label("Current user")
                    .checked(filter.current_user)
                    .disabled(!self.editable())
                    .on_click(cx.listener(move |settings, checked: &bool, w, cx| {
                        let mut next = settings.snapshot(cx);
                        if let Some(filter) =
                            filters_mut(&mut next, &path).and_then(|f| f.get_mut(ix))
                        {
                            filter.current_user = *checked;
                        }
                        settings.edit(next, w, cx);
                    })),
            );
        }
        for (value, name) in options
            .into_iter()
            .filter(|(_, name)| name.to_lowercase().contains(&query))
        {
            let selected = filter.values.contains(&value);
            let color = self.choice_color(&filter.column_id, &value, cx);
            let name = if name.is_empty() {
                "Empty".to_owned()
            } else {
                name
            };
            let path = path.clone();
            content = content.child(
                self.checkbox(format!("{key}-value-{value}"), cx)
                    .accessibility_label(name.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.4375))
                            .text_xs()
                            .when(current, |row| row.children(self.filter_badge(&value)))
                            .when_some(color, |label, color| {
                                label.child(
                                    div().size(rems(0.625)).flex_none().rounded_full().bg(color),
                                )
                            })
                            .child(name),
                    )
                    .checked(selected)
                    .disabled(!self.editable())
                    .on_click(cx.listener(move |settings, checked: &bool, w, cx| {
                        let mut next = settings.snapshot(cx);
                        if let Some(filter) =
                            filters_mut(&mut next, &path).and_then(|f| f.get_mut(ix))
                        {
                            filter.values.retain(|v| v != &value);
                            if *checked {
                                filter.values.push(value.clone());
                            }
                        }
                        settings.edit(next, w, cx);
                    })),
            );
        }
        for value in unknown {
            let path = path.clone();
            content = content.child(
                self.checkbox(format!("{key}-unknown-{value}"), cx)
                    .label(format!("Unavailable value ({value})"))
                    .checked(true)
                    .disabled(!self.editable())
                    .on_click(cx.listener(move |settings, _, w, cx| {
                        let mut next = settings.snapshot(cx);
                        if let Some(filter) =
                            filters_mut(&mut next, &path).and_then(|f| f.get_mut(ix))
                        {
                            filter.values.retain(|v| v != &value);
                        }
                        settings.edit(next, w, cx);
                    })),
            );
        }
        let clear_path = path.clone();
        content = content.child(
            self.button(format!("{key}-clear-values"), cx)
                .label("Clear selection")
                .disabled(!self.editable())
                .on_click(cx.listener(move |settings, _, w, cx| {
                    let mut next = settings.snapshot(cx);
                    if let Some(filter) =
                        filters_mut(&mut next, &clear_path).and_then(|f| f.get_mut(ix))
                    {
                        filter.values.clear();
                        filter.current_user = false;
                    }
                    settings.edit(next, w, cx);
                })),
        );
        content.into_any_element()
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn filter_list(
        &self,
        path: Option<Vec<usize>>,
        namespace: &str,
        filters: &[ViewFilter],
        mode: ViewFilterMode,
        compact: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let narrow = w.viewport_size().width <= px(700.);
        let mut body = div().flex().flex_col().gap_2();
        if !compact {
            let clear_path = path.clone();
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().font_semibold().child("Advanced filters"))
                    .child(
                        self.button(format!("{namespace}-clear-filters"), cx)
                            .label("Clear all")
                            .ghost()
                            .disabled(!self.editable() || filters.is_empty())
                            .on_click(cx.listener(move |settings, _, w, cx| {
                                let mut next = settings.snapshot(cx);
                                if let Some(filters) = filters_mut(&mut next, &clear_path) {
                                    filters.clear();
                                }
                                settings.edit(next, w, cx);
                            })),
                    ),
            );
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mt_2()
                    .mb_5()
                    .text_size(rems(0.8125))
                    .child("Where")
                    .child(div().w(rems(7.)).flex_none().child(self.select_element(
                        &format!("{namespace}-mode"),
                        "Filter match mode".into(),
                        cx,
                    )))
                    .child("match"),
            );
        }
        if filters.is_empty() {
            body = body.child(
                div()
                    .text_size(rems(0.8125))
                    .text_color(cx.theme().muted_foreground)
                    .child(if compact {
                        "Add a condition or nested group."
                    } else {
                        "No filters applied. All matching board items are shown."
                    }),
            );
        }
        let ids = self.editors.ids.get(namespace).cloned().unwrap_or_default();
        for (ix, filter) in filters.iter().enumerate() {
            let Some(&id) = ids.get(ix) else { continue };
            let key = format!("map-filter-{id}");
            let k = self.column_kind(&filter.column_id, cx);
            let join = div()
                .w(rems(2.375))
                .flex_none()
                .pt_2()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(if ix == 0 {
                    "Where"
                } else if mode == ViewFilterMode::All {
                    "and"
                } else {
                    "or"
                });
            let column = self.select_element(
                &format!("{key}-column"),
                format!("Filter {} column", ix + 1),
                cx,
            );
            let operator = self.select_element(
                &format!("{key}-operator"),
                format!("Filter {} operator", ix + 1),
                cx,
            );
            let mut row = div()
                .id(format!("{key}-row"))
                .test_support()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap_2()
                .mb_3();
            if narrow {
                row = row.flex_col().child(
                    div()
                        .w_full()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(join)
                        .child(column)
                        .child(operator),
                );
            } else {
                row = row.child(join).child(column).child(operator);
            }
            let empty = matches!(
                filter.operator,
                ViewFilterOperator::IsEmpty | ViewFilterOperator::IsNotEmpty
            );
            let days = matches!(
                filter.operator,
                ViewFilterOperator::InLastDays | ViewFilterOperator::InNextDays
            );
            if !empty {
                let value = if matches!(
                    k,
                    ColumnKind::People | ColumnKind::Status | ColumnKind::Dropdown
                ) {
                    self.choice_picker(&key, path.clone(), ix, filter, cx)
                } else if k == ColumnKind::Checkbox {
                    self.select_element(
                        &format!("{key}-checkbox"),
                        format!("Filter {} value", ix + 1),
                        cx,
                    )
                } else if k == ColumnKind::Date && !days {
                    let mut value =
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.375))
                            .child(self.select_element(
                                &format!("{key}-date"),
                                format!("Filter {} date mode", ix + 1),
                                cx,
                            ));
                    if filter.relative_date.is_none()
                        && let Some(control) = self.editors.dates.get(&format!("{key}-calendar"))
                    {
                        value = value.child(
                            div()
                                .id(format!("{key}-date-control"))
                                .role(Role::Group)
                                .aria_label(format!("Filter {} date", ix + 1))
                                .child(
                                    DatePicker::new(&control.state)
                                        .placeholder("Choose a date")
                                        .cleanable(true)
                                        .disabled(!self.editable())
                                        .when(self.touch(cx), |picker| picker.min_h(rems(2.75))),
                                ),
                        );
                    }
                    value.into_any_element()
                } else {
                    self.input_element(
                        &format!("{key}-value"),
                        format!("Filter {} value", ix + 1),
                        if days { "Number of days" } else { "Value" },
                        cx,
                    )
                };
                let value = div()
                    .min_w_0()
                    .when(narrow, |value| {
                        value.self_stretch().ml(rems(2.875)).mr(rems(0.5625))
                    })
                    .when(!narrow, |value| value.flex_1())
                    .child(value);
                row = row.child(value);
            }
            let remove_path = path.clone();
            let ns = namespace.to_owned();
            row = row.child(
                self.button(format!("{key}-remove"), cx)
                    .icon(IconName::Close)
                    .ghost()
                    .accessibility_label(format!("Remove filter {}", ix + 1))
                    .min_w(rems(1.625))
                    .px(rems(0.125))
                    .disabled(!self.editable())
                    .on_click(cx.listener(move |settings, _, w, cx| {
                        let mut next = settings.snapshot(cx);
                        if let Some(filters) = filters_mut(&mut next, &remove_path)
                            && ix < filters.len()
                        {
                            filters.remove(ix);
                            if let Some(ids) = settings.editors.ids.get_mut(&ns) {
                                ids.retain(|value| *value != id);
                            }
                        }
                        settings.edit(next, w, cx);
                    })),
            );
            body = body.child(row);
        }
        let add_path = path.clone();
        let disabled = !self.editable() || filter_count(&self.snapshot(cx)) >= 30;
        body.child(
            self.button(format!("{namespace}-add-filter"), cx)
                .label("Add new filter")
                .ghost()
                .h_auto()
                .px_0()
                .py(rems(0.4375))
                .self_start()
                .disabled(disabled)
                .on_click(cx.listener(move |settings, _, w, cx| {
                    let mut next = settings.snapshot(cx);
                    if let Some(filters) = filters_mut(&mut next, &add_path) {
                        filters.push(ViewFilter::new("$name", ViewFilterOperator::Contains));
                    }
                    settings.edit(next, w, cx);
                })),
        )
        .into_any_element()
    }
    fn filter_group(
        &self,
        group: &ViewFilterGroup,
        path: Vec<usize>,
        namespace: &str,
        depth: usize,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .id(namespace.to_owned())
            .role(Role::Group)
            .aria_label(format!("Condition group level {depth}"))
            .flex()
            .flex_col()
            .gap_2()
            .border_1()
            .border_color(cx.theme().border)
            .p_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .font_semibold()
                            .child(if depth == 1 { "Where" } else { "Group" }),
                    )
                    .child(self.select_element(
                        &format!("{namespace}-mode"),
                        format!("Group level {depth} match mode"),
                        cx,
                    )),
            );
        if let Some((&remove_ix, parent)) = path.split_last() {
            let parent = parent.to_vec();
            let ns = namespace.to_owned();
            body = body.child(
                self.button(format!("{ns}-remove-group"), cx)
                    .label("Remove group")
                    .disabled(!self.editable())
                    .on_click(cx.listener(move |settings, _, w, cx| {
                        let mut next = settings.snapshot(cx);
                        if let Some(group) = group_mut(&mut next, &parent)
                            && remove_ix < group.groups.len()
                        {
                            group.groups.remove(remove_ix);
                            if let Some(id) = ns
                                .strip_prefix("map-group-")
                                .and_then(|id| Uuid::parse_str(id).ok())
                            {
                                for ids in settings.editors.ids.values_mut() {
                                    ids.retain(|value| *value != id);
                                }
                            }
                        }
                        settings.edit(next, w, cx);
                    })),
            );
        }
        body = body.child(self.filter_list(
            Some(path.clone()),
            namespace,
            &group.filters,
            group.mode,
            true,
            w,
            cx,
        ));
        let ids = self
            .editors
            .ids
            .get(&format!("{namespace}-groups"))
            .cloned()
            .unwrap_or_default();
        for (ix, child) in group.groups.iter().enumerate() {
            if let Some(id) = ids.get(ix) {
                let mut child_path = path.clone();
                child_path.push(ix);
                body = body
                    .child(div().child(if group.mode == ViewFilterMode::All {
                        "AND"
                    } else {
                        "OR"
                    }))
                    .child(self.filter_group(
                        child,
                        child_path,
                        &format!("map-group-{id}"),
                        depth + 1,
                        w,
                        cx,
                    ));
            }
        }
        if depth < 4 {
            let group_path = path.clone();
            body = body.child(
                self.button(format!("{namespace}-add-group"), cx)
                    .label("+ New group")
                    .ghost()
                    .h_auto()
                    .px_0()
                    .py(rems(0.4375))
                    .self_start()
                    .disabled(!self.editable() || filter_count(&self.snapshot(cx)) >= 30)
                    .on_click(cx.listener(move |settings, _, w, cx| {
                        let mut next = settings.snapshot(cx);
                        if let Some(group) = group_mut(&mut next, &group_path) {
                            group.groups.push(ViewFilterGroup::new(
                                if group.mode == ViewFilterMode::All {
                                    ViewFilterMode::Any
                                } else {
                                    ViewFilterMode::All
                                },
                            ));
                        }
                        settings.edit(next, w, cx);
                    })),
            );
        }
        body.into_any_element()
    }
    fn advanced(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.snapshot(cx);
        let mut body = div().flex().flex_col().gap_3();
        if let Some(group) = &snapshot.filter_group {
            if !snapshot.filters.is_empty() {
                body = body
                    .child("These conditions also apply to the entire expression below (AND).")
                    .child(self.filter_list(
                        None,
                        "map-root-filters",
                        &snapshot.filters,
                        snapshot.filter_mode,
                        false,
                        w,
                        cx,
                    ));
            }
            body = body
                .child(self.filter_group(group, vec![], "map-root-group", 1, w, cx))
                .child(
                    self.button("map-remove-expression", cx)
                        .label("Remove grouped expression")
                        .disabled(!self.editable())
                        .on_click(cx.listener(|settings, _, w, cx| {
                            let mut next = settings.snapshot(cx);
                            next.filter_group = None;
                            settings.edit(next, w, cx);
                        })),
                );
        } else {
            body = body
                .child(self.filter_list(
                    None,
                    "map-root-filters",
                    &snapshot.filters,
                    snapshot.filter_mode,
                    false,
                    w,
                    cx,
                ))
                .child(
                    self.button("map-new-expression", cx)
                        .label("+ New group")
                        .ghost()
                        .h_auto()
                        .px_0()
                        .py(rems(0.4375))
                        .self_start()
                        .disabled(!self.editable())
                        .on_click(cx.listener(|settings, _, w, cx| {
                            let mut next = settings.snapshot(cx);
                            let mut root = ViewFilterGroup::new(ViewFilterMode::All);
                            if !next.filters.is_empty() {
                                let mut previous = ViewFilterGroup::new(next.filter_mode);
                                previous.filters = std::mem::take(&mut next.filters);
                                root.groups.push(previous);
                            }
                            root.groups.push(ViewFilterGroup::new(ViewFilterMode::Any));
                            next.filter_mode = ViewFilterMode::All;
                            next.filter_group = Some(root);
                            settings.edit(next, w, cx);
                        })),
                );
        }
        body.child(div().text_sm().child(format!("Groups combine their own conditions and nested groups using AND or OR. {}/30 conditions.",filter_count(&snapshot)))).into_any_element()
    }
    fn sorts(&self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.snapshot(cx);
        let ids = self
            .editors
            .ids
            .get("map-sorts")
            .cloned()
            .unwrap_or_default();
        let mut body = div().flex().flex_col().gap_2();
        for (ix, sort) in snapshot.sorts.iter().enumerate() {
            let Some(id) = ids.get(ix) else { continue };
            let key = format!("map-sort-{id}");
            let mut row = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(if ix == 0 { "Sort by" } else { "Then by" })
                .child(self.select_element(
                    &format!("{key}-column"),
                    format!("Sort {} column", ix + 1),
                    cx,
                ))
                .child(self.select_element(
                    &format!("{key}-direction"),
                    format!("Sort {} direction", ix + 1),
                    cx,
                ));
            if sort.column_id != "$group"
                && self.column_kind(&sort.column_id, cx) == ColumnKind::Status
            {
                row = row.child(self.select_element(
                    &format!("{key}-status"),
                    format!("Sort {} status order", ix + 1),
                    cx,
                ));
            }
            for (direction, label, icon) in [
                (-1, "up", IconName::ChevronUp),
                (1, "down", IconName::ChevronDown),
            ] {
                row = row.child(
                    self.button(format!("{key}-{label}"), cx)
                        .icon(icon)
                        .accessibility_label(format!("Move sort {} {label}", ix + 1))
                        .disabled(
                            !self.editable()
                                || (direction < 0 && ix == 0)
                                || (direction > 0 && ix + 1 == snapshot.sorts.len()),
                        )
                        .on_click(cx.listener(move |settings, _, w, cx| {
                            let mut next = settings.snapshot(cx);
                            let target = (ix as isize + direction) as usize;
                            if target < next.sorts.len() {
                                next.sorts.swap(ix, target);
                                if let Some(ids) = settings.editors.ids.get_mut("map-sorts") {
                                    ids.swap(ix, target);
                                }
                            }
                            settings.edit(next, w, cx);
                        })),
                );
            }
            row = row.child(
                self.button(format!("{key}-remove"), cx)
                    .icon(IconName::Close)
                    .accessibility_label(format!("Remove sort {}", ix + 1))
                    .disabled(!self.editable())
                    .on_click(cx.listener(move |settings, _, w, cx| {
                        let mut next = settings.snapshot(cx);
                        if ix < next.sorts.len() {
                            next.sorts.remove(ix);
                            settings.remove_row_id("map-sorts", ix);
                        }
                        settings.edit(next, w, cx);
                    })),
            );
            body = body.child(row);
        }
        if self.editors.pending_sort {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(if snapshot.sorts.is_empty() {
                        "Sort by"
                    } else {
                        "Then by"
                    })
                    .child(self.select_element(
                        "map-pending-sort-column",
                        format!("Sort {} column", snapshot.sorts.len() + 1),
                        cx,
                    ))
                    .child(self.select_element(
                        "map-pending-sort-direction",
                        format!("Sort {} direction", snapshot.sorts.len() + 1),
                        cx,
                    ))
                    .child(
                        self.button("map-pending-sort-remove", cx)
                            .icon(IconName::Close)
                            .accessibility_label(format!(
                                "Remove sort {}",
                                snapshot.sorts.len() + 1
                            ))
                            .disabled(!self.editable())
                            .on_click(cx.listener(|settings, _, _, cx| {
                                settings.editors.pending_sort = false;
                                cx.notify();
                            })),
                    ),
            );
        }
        let remaining = self
            .column_choices(cx)
            .iter()
            .any(|c| !snapshot.sorts.iter().any(|s| s.column_id == c.value));
        body.child(
            self.button("map-new-sort", cx)
                .label("New sort")
                .disabled(
                    !self.editable()
                        || self.editors.pending_sort
                        || !remaining
                        || snapshot.sorts.len() >= 10,
                )
                .on_click(cx.listener(|settings, _, w, cx| {
                    settings.editors.pending_direction = ViewSortDirection::Asc;
                    settings.editors.pending_sort = true;
                    settings.sync_editors(w, cx);
                    cx.notify();
                })),
        )
        .into_any_element()
    }
    fn column_presentation(&self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.snapshot(cx);
        let columns = self.columns(cx);
        let mut ordered = vec![("$name".to_owned(), "Item".to_owned())];
        for id in &snapshot.column_order {
            if id != "$name"
                && let Some(c) = columns.iter().find(|c| c.id.to_string() == *id)
            {
                ordered.push((id.clone(), c.title.clone()));
            }
        }
        for c in &columns {
            let id = c.id.to_string();
            if !ordered.iter().any(|(value, _)| *value == id) {
                ordered.push((id, c.title.clone()));
            }
        }
        let count = ordered
            .iter()
            .filter(|(id, _)| !snapshot.hidden_column_ids.contains(id) || id == "$name")
            .count();
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .child(div().font_semibold().child("Display columns"))
                    .child(
                        self.button("map-reset-columns", cx)
                            .label("Reset columns")
                            .disabled(!self.editable())
                            .on_click(cx.listener(|settings, _, w, cx| {
                                let mut next = settings.snapshot(cx);
                                next.hidden_column_ids.clear();
                                next.column_order.clear();
                                next.column_widths.clear();
                                settings.edit(next, w, cx);
                            })),
                    ),
            )
            .child(self.input_element(
                "map-column-query",
                "Find columns to show or hide".into(),
                "Find columns to show/hide",
                cx,
            ))
            .child(
                self.checkbox("map-all-columns", cx)
                    .label(format!("All columns {count} selected"))
                    .checked(count == ordered.len())
                    .disabled(!self.editable())
                    .on_click(cx.listener(|settings, checked: &bool, w, cx| {
                        let mut next = settings.snapshot(cx);
                        next.hidden_column_ids = if *checked {
                            vec![]
                        } else {
                            settings
                                .columns(cx)
                                .iter()
                                .map(|c| c.id.to_string())
                                .collect()
                        };
                        settings.edit(next, w, cx);
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .child(div().font_semibold().child("Item columns"))
                    .child(
                        self.button("map-width-and-order", cx)
                            .label("Width and order")
                            .toggled(self.editors.layout_controls)
                            .disabled(!self.editable())
                            .on_click(cx.listener(|settings, _, _, cx| {
                                settings.editors.layout_controls =
                                    !settings.editors.layout_controls;
                                cx.notify();
                            })),
                    ),
            );
        let query = self.editors.column_query.trim().to_lowercase();
        let mut matching = 0;
        for (ix, (id, title)) in ordered.iter().enumerate() {
            if !title.to_lowercase().contains(&query) {
                continue;
            }
            matching += 1;
            let column = id.clone();
            let mut row = div().flex().items_center().gap_2().flex_wrap().child(
                self.checkbox(format!("map-show-column-{id}"), cx)
                    .label(title.clone())
                    .checked(id == "$name" || !snapshot.hidden_column_ids.contains(id))
                    .disabled(!self.editable() || id == "$name")
                    .on_click(cx.listener(move |settings, checked: &bool, w, cx| {
                        let mut next = settings.snapshot(cx);
                        next.hidden_column_ids.retain(|v| v != &column);
                        if !*checked {
                            next.hidden_column_ids.push(column.clone());
                        }
                        settings.edit(next, w, cx);
                    })),
            );
            if self.editors.layout_controls {
                row = row
                    .child(div().w(rems(6.)).child(self.input_element(
                        &format!("map-width-{id}"),
                        format!("Width of {title}"),
                        "48–800",
                        cx,
                    )))
                    .child("px");
                for (direction, label, icon) in [
                    (-1, "left", IconName::ChevronUp),
                    (1, "right", IconName::ChevronDown),
                ] {
                    let order: Vec<String> = ordered.iter().map(|(id, _)| id.clone()).collect();
                    row = row.child(
                        self.button(format!("map-column-{id}-{label}"), cx)
                            .icon(icon)
                            .accessibility_label(format!("Move {title} {label}"))
                            .disabled(
                                !self.editable()
                                    || id == "$name"
                                    || (direction < 0 && ix <= 1)
                                    || (direction > 0 && ix + 1 == ordered.len()),
                            )
                            .on_click(cx.listener(move |settings, _, w, cx| {
                                let mut next = settings.snapshot(cx);
                                let mut order = order.clone();
                                let target = (ix as isize + direction) as usize;
                                if target < order.len() {
                                    order.swap(ix, target);
                                }
                                next.column_order = order;
                                settings.edit(next, w, cx);
                            })),
                    );
                }
            }
            body = body.child(row);
        }
        if matching == 0 {
            body = body.child(
                div()
                    .id("map-columns-empty")
                    .role(Role::Status)
                    .child("No matching columns"),
            );
        }
        body.into_any_element()
    }
    fn grouping(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.snapshot(cx);
        let style = w.text_style();
        let font_size = w.rem_size() * 0.875;
        let measure = |text: &str| {
            w.text_system()
                .shape_line(
                    text.to_owned().into(),
                    font_size,
                    &[style.to_run(text.len())],
                    None,
                )
                .width
                + px(34.)
        };
        let group_width = self
            .columns(cx)
            .iter()
            .filter(|column| column.kind == ColumnKind::Status)
            .map(|column| measure(&column.title))
            .fold(
                measure("Board groups").max(measure("No grouping")),
                |width, next| width.max(next),
            );
        let sort_width = [
            "Order of labels",
            "Reverse order of labels",
            "A → Z",
            "Z → A",
        ]
        .into_iter()
        .map(measure)
        .fold(px(0.), |width, next| width.max(next));
        let mut body = div().flex().flex_col().gap_3().child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.625))
                .py_3()
                .child("Group by")
                .child(div().w(group_width).min_w_0().child(self.select_element(
                    "map-group-by",
                    "Group by".into(),
                    cx,
                ))),
        );
        if snapshot.group_by_column_id.is_some() {
            body = body
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.625))
                        .py_3()
                        .child("Sorting")
                        .child(div().w(sort_width).min_w_0().child(self.select_element(
                            "map-group-sort",
                            "Group sorting".into(),
                            cx,
                        ))),
                )
                .child(
                    self.checkbox("map-show-empty-groups", cx)
                        .label("Show empty groups")
                        .checked(snapshot.show_empty_groups)
                        .disabled(!self.editable())
                        .on_click(cx.listener(|settings, checked: &bool, w, cx| {
                            let mut next = settings.snapshot(cx);
                            next.show_empty_groups = *checked;
                            settings.edit(next, w, cx);
                        })),
                );
        }
        body = body.child(
            div()
                .font_semibold()
                .text_sm()
                .my(rems(0.875))
                .child("Groups"),
        );
        let groups = self.group_choices(cx);
        let all = snapshot.group_ids.is_empty();
        body = body.child(
            self.checkbox("map-all-groups", cx)
                .label("All groups")
                .checked(all)
                .disabled(!self.editable())
                .on_click(cx.listener(|settings, checked: &bool, w, cx| {
                    let mut next = settings.snapshot(cx);
                    next.group_ids = if *checked {
                        vec![]
                    } else {
                        settings
                            .group_choices(cx)
                            .into_iter()
                            .map(|(id, _)| id)
                            .collect()
                    };
                    settings.edit(next, w, cx);
                })),
        );
        for (id, title) in &groups {
            let color = self
                .owner
                .upgrade()
                .and_then(|map| map.read(cx).owner.upgrade())
                .and_then(|table| {
                    table
                        .read(cx)
                        .read
                        .groups()
                        .iter()
                        .find(|group| group.id() == id)
                        .and_then(|group| gpui_kit::Hsla::parse_hex(group.colour()).ok())
                });
            let id = id.clone();
            body = body.child(
                self.checkbox(format!("map-group-{id}"), cx)
                    .accessibility_label(title.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.4375))
                            .when_some(color, |label, color| {
                                label.child(div().size(rems(0.625)).rounded_full().bg(color))
                            })
                            .child(title.clone()),
                    )
                    .checked(all || snapshot.group_ids.contains(&id))
                    .disabled(
                        !self.editable()
                            || (!all
                                && snapshot.group_ids.len() == 1
                                && snapshot.group_ids[0] == id),
                    )
                    .on_click(cx.listener(move |settings, checked: &bool, w, cx| {
                        let mut next = settings.snapshot(cx);
                        if next.group_ids.is_empty() {
                            next.group_ids = settings
                                .group_choices(cx)
                                .into_iter()
                                .map(|(id, _)| id)
                                .collect();
                        }
                        next.group_ids.retain(|v| v != &id);
                        if *checked {
                            next.group_ids.push(id.clone());
                        }
                        settings.edit(next, w, cx);
                    })),
            );
        }
        for id in snapshot
            .group_ids
            .iter()
            .filter(|id| !groups.iter().any(|(value, _)| value == *id))
        {
            let id = id.clone();
            body = body.child(
                self.checkbox(format!("map-unavailable-group-{id}"), cx)
                    .label(format!("Unavailable group ({id})"))
                    .checked(true)
                    .disabled(!self.editable())
                    .on_click(cx.listener(move |settings, _, w, cx| {
                        let mut next = settings.snapshot(cx);
                        next.group_ids.retain(|v| v != &id);
                        settings.edit(next, w, cx);
                    })),
            );
        }
        body.into_any_element()
    }
}
