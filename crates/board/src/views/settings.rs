//! Saved view settings and their query inputs.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartWidgetKind {
    #[default]
    Bar,
    Pie,
    Number,
    StackedBar,
    Line,
    Area,
    Donut,
    Map,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartAggregationKind {
    #[default]
    Count,
    Sum,
    Average,
    Min,
    Max,
    Median,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartDateBucket {
    #[default]
    Week,
    Day,
    Month,
    Quarter,
    Year,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ChartWidgetDefinition {
    pub id: String,
    pub name: String,
    pub kind: ChartWidgetKind,
    pub group_ids: Vec<String>,
    pub filters: Vec<ViewFilter>,
    pub filter_mode: ViewFilterMode,
    pub filter_group: Option<ViewFilterGroup>,
    pub breakdown_column_id: Option<String>,
    pub date_column_id: Option<String>,
    pub stack_column_id: Option<String>,
    pub aggregation: ChartAggregationKind,
    pub value_column_id: Option<String>,
    pub date_bucket: ChartDateBucket,
    pub include_empty: bool,
    pub include_subitems: bool,
    pub configuration_note: Option<String>,
}

impl ChartWidgetDefinition {
    pub(super) fn query_settings(&self) -> ViewSettings {
        ViewSettings {
            group_ids: self.group_ids.clone(),
            filters: self.filters.clone(),
            filter_mode: self.filter_mode,
            filter_group: self.filter_group.clone(),
            ..ViewSettings::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewFilterMode {
    #[default]
    All,
    Any,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewFilterOperator {
    #[default]
    Equals,
    NotEquals,
    Contains,
    NotContains,
    ContainsAll,
    IsEmpty,
    IsNotEmpty,
    LessThan,
    LessOrEqual,
    GreaterThan,
    GreaterOrEqual,
    Before,
    After,
    OnOrBefore,
    OnOrAfter,
    InLastDays,
    InNextDays,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewRelativeDate {
    Today,
    Yesterday,
    Tomorrow,
    ThisWeek,
    LastWeek,
    NextWeek,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewSortDirection {
    #[default]
    Asc,
    Desc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewStatusSort {
    #[default]
    LabelOrder,
    Alphabetical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewPresentation {
    #[default]
    Grouped,
    Flat,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewFilter {
    pub column_id: String,
    pub operator: ViewFilterOperator,
    pub values: Vec<String>,
    pub current_user: bool,
    pub relative_date: Option<ViewRelativeDate>,
}

impl ViewFilter {
    pub fn new(column: impl Into<String>, operator: ViewFilterOperator) -> Self {
        Self {
            column_id: column.into(),
            operator,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewFilterGroup {
    pub mode: ViewFilterMode,
    pub filters: Vec<ViewFilter>,
    pub groups: Vec<ViewFilterGroup>,
}

impl ViewFilterGroup {
    pub fn new(mode: ViewFilterMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewSort {
    pub column_id: String,
    pub direction: ViewSortDirection,
    pub status_sort: ViewStatusSort,
}

impl ViewSort {
    pub fn new(column: impl Into<String>) -> Self {
        Self {
            column_id: column.into(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewColumnWidth {
    pub column_id: String,
    pub width: i32,
}

impl ViewColumnWidth {
    pub fn new(column: impl Into<String>, width: i32) -> Self {
        Self {
            column_id: column.into(),
            width,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewSettings {
    pub chart_widgets: Vec<ChartWidgetDefinition>,
    pub search: String,
    pub location_column_id: Option<Uuid>,
    pub status_column_id: Option<Uuid>,
    pub date_column_id: Option<Uuid>,
    pub end_date_column_id: Option<Uuid>,
    pub configuration_note: Option<String>,
    pub filters: Vec<ViewFilter>,
    pub filter_mode: ViewFilterMode,
    pub filter_group: Option<ViewFilterGroup>,
    pub sorts: Vec<ViewSort>,
    pub group_ids: Vec<String>,
    pub hidden_column_ids: Vec<String>,
    pub column_order: Vec<String>,
    pub column_widths: Vec<ViewColumnWidth>,
    pub collapsed_group_ids: Vec<String>,
    pub presentation: ViewPresentation,
    pub group_by_column_id: Option<Uuid>,
    pub show_empty_groups: bool,
    pub group_by_status_sort: ViewStatusSort,
    pub group_by_direction: ViewSortDirection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewFacetsQuery {
    pub settings: ViewSettings,
    pub column_ids: Vec<String>,
}

impl ViewFacetsQuery {
    pub fn new(settings: ViewSettings, column_ids: Vec<String>) -> Self {
        Self {
            settings,
            column_ids,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewFacets {
    pub matched_items: usize,
    pub columns: Vec<ViewFacetColumn>,
    pub issues: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewFacetColumn {
    pub column_id: String,
    pub values: Vec<ViewFacetValue>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewFacetValue {
    pub value: String,
    pub label: String,
    pub count: i64,
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewPrincipal {
    pub id: String,
    pub name: String,
    pub label: String,
    pub kind: String,
    pub eligible: bool,
}
