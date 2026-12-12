//! Saved board views shared by the connected clients.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ChartPoint {
    pub key: String,
    pub label: String,
    pub value: f64,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ChartSeries {
    pub id: String,
    pub name: String,
    pub color: String,
    pub points: Vec<ChartPoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ChartWidgetResult {
    pub id: String,
    pub name: String,
    pub kind: ChartWidgetKind,
    pub total: f64,
    pub matched_items: usize,
    pub plotted_items: usize,
    pub series: Vec<ChartSeries>,
    pub issues: Vec<String>,
    pub map_points: Option<Vec<MapPoint>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ChartReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i64,
    pub saved_view: SavedView,
    pub board_revision: i64,
    pub evaluated_at: String,
    pub time_zone: String,
    pub policy: String,
    pub widgets: Vec<ChartWidgetResult>,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewKind {
    #[default]
    Table,
    Map,
    Kanban,
    Calendar,
    Timeline,
    Gantt,
    Charts,
    Form,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormHeaderAlignment {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormSubmitAgainMode {
    None,
    #[default]
    Button,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardFormQuestionKind {
    #[default]
    Column,
    Files,
    Signature,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct BoardFormCondition {
    pub column_id: String,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct BoardFormQuestion {
    pub column_id: String,
    pub kind: BoardFormQuestionKind,
    pub title: String,
    pub description: String,
    pub visible: bool,
    pub required: bool,
    pub show_when: Option<BoardFormCondition>,
}

impl Default for BoardFormQuestion {
    fn default() -> Self {
        Self {
            column_id: String::new(),
            kind: BoardFormQuestionKind::Column,
            title: String::new(),
            description: String::new(),
            visible: true,
            required: false,
            show_when: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct BoardFormDefinition {
    pub title: String,
    pub description: String,
    pub accent_color: String,
    pub background_color: String,
    pub header_alignment: FormHeaderAlignment,
    pub destination_group_id: String,
    pub accept_responses: bool,
    pub submit_button_text: String,
    pub success_title: String,
    pub success_message: String,
    pub submit_again: FormSubmitAgainMode,
    pub import_issues: Vec<String>,
    pub questions: Vec<BoardFormQuestion>,
}

impl Default for BoardFormDefinition {
    fn default() -> Self {
        Self {
            title: String::new(),
            description: String::new(),
            accent_color: "#0073ea".into(),
            background_color: "#f5f6f8".into(),
            header_alignment: FormHeaderAlignment::Left,
            destination_group_id: String::new(),
            accept_responses: true,
            submit_button_text: "Submit".into(),
            success_title: "Thank you!".into(),
            success_message: "Thank you! Your response has been submitted.".into(),
            submit_again: FormSubmitAgainMode::Button,
            import_issues: Vec::new(),
            questions: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct FormAnswerInput {
    pub column_id: String,
    pub text: Option<String>,
    pub label_id: Option<String>,
    pub people: Option<Vec<String>>,
    pub date: Option<String>,
    pub checked: Option<bool>,
    pub number_text: Option<String>,
    pub label_ids: Option<Vec<String>>,
    pub attachment_ids: Option<Vec<Uuid>>,
    pub timeline_start: Option<String>,
    pub timeline_end: Option<String>,
}

impl FormAnswerInput {
    pub fn new(column_id: String) -> Self {
        Self {
            column_id,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SubmitBoardForm {
    pub expected_revision: i64,
    pub submission_id: Uuid,
    pub answers: Vec<FormAnswerInput>,
}

impl SubmitBoardForm {
    pub fn new(expected_revision: i64, submission_id: Uuid, answers: Vec<FormAnswerInput>) -> Self {
        Self {
            expected_revision,
            submission_id,
            answers,
        }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct BoardFormUpload {
    pub id: Uuid,
    pub name: String,
    pub content: Vec<u8>,
}

impl BoardFormUpload {
    pub fn new(id: Uuid, name: String, content: Vec<u8>) -> Self {
        Self { id, name, content }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct BoardFormResult {
    pub submission_id: Uuid,
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub item_id: Uuid,
    pub form_revision: i64,
    pub success_title: String,
    pub success_message: String,
    pub submit_again: FormSubmitAgainMode,
}

impl BoardFormResult {
    pub fn checked(
        self,
        board: Uuid,
        view: Uuid,
        input: &SubmitBoardForm,
    ) -> Result<Self, crate::EditError> {
        if self.submission_id != input.submission_id
            || self.board_id != board
            || self.view_id != view
            || self.item_id.is_nil()
            || self.form_revision != input.expected_revision
            || self.form_revision < 1
        {
            return Err(crate::EditError::Transport);
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoardFormError {
    Edit(crate::EditError),
    Rejected { code: String, message: String },
}

impl From<crate::EditError> for BoardFormError {
    fn from(error: crate::EditError) -> Self {
        Self::Edit(error)
    }
}

impl BoardFormError {
    pub fn message(&self) -> &str {
        match self {
            Self::Rejected { message, .. } => message,
            Self::Edit(crate::EditError::PermissionDenied) => {
                "You do not have access to submit this form."
            }
            Self::Edit(crate::EditError::SessionRejected) => {
                "Reconnect before submitting this form."
            }
            Self::Edit(crate::EditError::Conflict) => {
                "This form changed. Review the latest form before submitting."
            }
            Self::Edit(crate::EditError::InvalidDraft) => {
                "Review the form answers and selected files before submitting."
            }
            Self::Edit(crate::EditError::Missing) => "This form is no longer available.",
            Self::Edit(_) => {
                "The response result could not be confirmed. Retry the saved response to recover its result."
            }
        }
    }
    pub fn edit_error(&self) -> Option<crate::EditError> {
        match self {
            Self::Edit(error) => Some(*error),
            Self::Rejected { code, .. } => match code.as_str() {
                "ACCESS" => Some(crate::EditError::PermissionDenied),
                "NOT_FOUND" => Some(crate::EditError::Missing),
                "CONFLICT" => Some(crate::EditError::Conflict),
                _ => None,
            },
        }
    }
    pub fn uncertain(&self) -> bool {
        matches!(
            self,
            Self::Edit(
                crate::EditError::Transport
                    | crate::EditError::HostFault
                    | crate::EditError::AccessUnavailable
            )
        )
    }
    pub fn from_http(status: u16, body: &[u8]) -> Self {
        if matches!(status, 400 | 403 | 404 | 409 | 413 | 422)
            && let Ok(value) = serde_json::from_slice::<serde_json::Value>(body)
            && let (Some(code), Some(message)) = (value["code"].as_str(), value["message"].as_str())
            && matches!(
                code,
                "VALIDATION" | "CONFLICT" | "INACTIVE" | "NOT_FOUND" | "ACCESS"
            )
        {
            return Self::Rejected {
                code: code.into(),
                message: message.into(),
            };
        }
        if status == 413 {
            return Self::Rejected { code: "VALIDATION".into(), message: "The response files exceed the upload limit. Use up to 10 files, 10 MiB each and 20 MiB total.".into() };
        }
        Self::Edit(match status {
            401 => crate::EditError::SessionRejected,
            403 => crate::EditError::PermissionDenied,
            400 | 404 | 409 | 422 => crate::EditError::Transport,
            503 => crate::EditError::AccessUnavailable,
            _ => crate::EditError::HostFault,
        })
    }
}

pub const MAXIMUM_FORM_FILES: usize = 10;
pub const MAXIMUM_FORM_UPLOAD_BYTES: usize = 20 * 1024 * 1024;

/// Encode the source multipart contract once for native and browser transports.
pub fn form_submission_multipart(
    input: &SubmitBoardForm,
    uploads: &[BoardFormUpload],
) -> Result<(String, Vec<u8>), crate::EditError> {
    let referenced: std::collections::HashSet<_> = input
        .answers
        .iter()
        .flat_map(|answer| answer.attachment_ids.iter().flatten().copied())
        .collect();
    let files: Vec<_> = uploads
        .iter()
        .filter(|upload| referenced.contains(&upload.id))
        .collect();
    let mut ids = std::collections::HashSet::new();
    let mut total = 0usize;
    for file in &files {
        total = total
            .checked_add(file.content.len())
            .ok_or(crate::EditError::InvalidDraft)?;
        if file.id.is_nil()
            || !ids.insert(file.id)
            || file.name.trim().is_empty()
            || file.name.contains(['\r', '\n', '\0'])
            || file.content.is_empty()
            || file.content.len() as u64 > crate::MAXIMUM_FILE_BYTES
        {
            return Err(crate::EditError::InvalidDraft);
        }
    }
    if files.len() > MAXIMUM_FORM_FILES || total > MAXIMUM_FORM_UPLOAD_BYTES {
        return Err(crate::EditError::InvalidDraft);
    }
    let mut candidate = 0u64;
    let boundary = loop {
        let boundary = format!("boardcraft-form-{}-{candidate:x}", input.submission_id);
        let delimiter = format!("\r\n--{boundary}");
        if !files.iter().any(|file| {
            file.content
                .windows(delimiter.len())
                .any(|part| part == delimiter.as_bytes())
        }) {
            break boundary;
        }
        candidate = candidate
            .checked_add(1)
            .ok_or(crate::EditError::InvalidDraft)?;
    };
    let mut bytes = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"input\"\r\nContent-Type: application/json\r\n\r\n").into_bytes();
    serde_json::to_writer(&mut bytes, input).map_err(|_| crate::EditError::InvalidDraft)?;
    for file in files {
        let name = file.name.replace('\\', "\\\\").replace('"', "\\\"");
        bytes.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n", file.id).as_bytes());
        bytes.extend_from_slice(&file.content);
    }
    bytes.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok((format!("multipart/form-data; boundary={boundary}"), bytes))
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
    pub form: Option<BoardFormDefinition>,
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
    #[serde(default)]
    pub avatar_data_url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewValidation {
    CatalogLimit,
    MainKind,
    MainDelete,
    LegacySettings,
    TableLimit,
    SelectionLimit,
    SettingsRequired,
    Limits,
    TreeLimits,
    FilterTotal,
    TreeGroup,
    FilterValues,
    Column,
    Resources,
    Resource,
    FilterMirror,
    FilterButton,
    FilterFormula,
    FilterFiles,
    GroupFilter,
    CurrentUser,
    RelativeDate,
    EmptyComparison,
    FilterValue,
    FilterNonempty,
    Operator,
    SingleValue,
    TextContains,
    Number,
    Checkbox,
    WeekPreset,
    DateWindow,
    Date,
    Label,
    People,
    GroupBy,
    Location,
    Kanban,
    DateColumn,
    EndDate,
    CollapsedGroups,
    CollapsedUnique,
    Widths,
    Width,
    SortMirror,
    SortButton,
    SortFormula,
    SortFiles,
    SortDirection,
    Facets,
    Principals,
    ChartWidget,
    ChartLocation,
    ChartMap,
    ChartValue,
    ChartAxis,
    ChartDate,
    ChartStack,
}

impl ViewValidation {
    pub fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "view_catalog_limit" => Self::CatalogLimit,
            "view_main_kind" => Self::MainKind,
            "view_main_delete" => Self::MainDelete,
            "view_legacy_settings" => Self::LegacySettings,
            "view_table_limit" => Self::TableLimit,
            "view_selection_limit" => Self::SelectionLimit,
            "view_settings_required" => Self::SettingsRequired,
            "view_limits" => Self::Limits,
            "view_tree_limits" => Self::TreeLimits,
            "view_filter_total" => Self::FilterTotal,
            "view_tree_group" => Self::TreeGroup,
            "view_filter_values" => Self::FilterValues,
            "view_column" => Self::Column,
            "view_resources" => Self::Resources,
            "view_resource" => Self::Resource,
            "view_filter_mirror" => Self::FilterMirror,
            "view_filter_button" => Self::FilterButton,
            "view_filter_formula" => Self::FilterFormula,
            "view_filter_files" => Self::FilterFiles,
            "view_group_filter" => Self::GroupFilter,
            "view_current_user" => Self::CurrentUser,
            "view_relative_date" => Self::RelativeDate,
            "view_empty_comparison" => Self::EmptyComparison,
            "view_filter_value" => Self::FilterValue,
            "view_filter_nonempty" => Self::FilterNonempty,
            "view_operator" => Self::Operator,
            "view_single_value" => Self::SingleValue,
            "view_text_contains" => Self::TextContains,
            "view_number" => Self::Number,
            "view_checkbox" => Self::Checkbox,
            "view_week_preset" => Self::WeekPreset,
            "view_date_window" => Self::DateWindow,
            "view_date" => Self::Date,
            "view_label" => Self::Label,
            "view_people" => Self::People,
            "view_group_by" => Self::GroupBy,
            "view_location" => Self::Location,
            "view_kanban" => Self::Kanban,
            "view_date_column" => Self::DateColumn,
            "view_end_date" => Self::EndDate,
            "view_collapsed_groups" => Self::CollapsedGroups,
            "view_collapsed_unique" => Self::CollapsedUnique,
            "view_widths" => Self::Widths,
            "view_width" => Self::Width,
            "view_sort_mirror" => Self::SortMirror,
            "view_sort_button" => Self::SortButton,
            "view_sort_formula" => Self::SortFormula,
            "view_sort_files" => Self::SortFiles,
            "view_sort_direction" => Self::SortDirection,
            "view_facets" => Self::Facets,
            "view_principals" => Self::Principals,
            "view_chart_widget" => Self::ChartWidget,
            "view_chart_location" => Self::ChartLocation,
            "view_chart_map" => Self::ChartMap,
            "view_chart_value" => Self::ChartValue,
            "view_chart_axis" => Self::ChartAxis,
            "view_chart_date" => Self::ChartDate,
            "view_chart_stack" => Self::ChartStack,
            _ => return None,
        })
    }

    fn description(self) -> (&'static str, &'static str) {
        match self {
            Self::CatalogLimit => (
                "view_catalog_limit",
                "A board supports up to 100 saved views.",
            ),
            Self::MainKind => ("view_main_kind", "The main table must remain a table."),
            Self::MainDelete => ("view_main_delete", "The main table cannot be deleted."),
            Self::LegacySettings => (
                "view_legacy_settings",
                "This legacy view retains its original filters and privacy. Its settings are read-only until an explicit conversion is reviewed.",
            ),
            Self::TableLimit => (
                "view_table_limit",
                "This table has more than 100,000 rows or 500 groups. Narrow the view before displaying it; no partial table is shown.",
            ),
            Self::SelectionLimit => (
                "view_selection_limit",
                "Select up to 10,000 items at a time.",
            ),
            Self::ChartWidget => (
                "view_chart_widget",
                "Use distinct widget identities and valid chart names.",
            ),
            Self::ChartLocation => (
                "view_chart_location",
                "Choose a Location column for the map.",
            ),
            Self::ChartMap => (
                "view_chart_map",
                "Maps use stored coordinates without numeric calculations, date axes, stacks or empty locations.",
            ),
            Self::ChartValue => (
                "view_chart_value",
                "Choose a Number or numeric Formula column for the chart calculation.",
            ),
            Self::ChartAxis => ("view_chart_axis", "Choose a stored chart breakdown column."),
            Self::ChartDate => (
                "view_chart_date",
                "Date buckets require a Date or Timeline column.",
            ),
            Self::ChartStack => (
                "view_chart_stack",
                "Stacks require People, Status, Dropdown, Text or Checkbox values.",
            ),
            Self::SettingsRequired => (
                "view_settings_required",
                "View settings and collections are required.",
            ),
            Self::Limits => (
                "view_limits",
                "Use at most 30 filters, 10 sorts, 30 widgets and 240 search characters.",
            ),
            Self::TreeLimits => (
                "view_tree_limits",
                "Use up to four filter-group levels and 30 distinct filter groups.",
            ),
            Self::FilterTotal => ("view_filter_total", "Use up to 30 total filter conditions."),
            Self::TreeGroup => (
                "view_tree_group",
                "Each filter group needs a valid All/Any mode and at least one condition or group.",
            ),
            Self::FilterValues => ("view_filter_values", "Invalid filter values."),
            Self::Column => (
                "view_column",
                "A referenced column does not belong to this board.",
            ),
            Self::Resources => (
                "view_resources",
                "View resource lists must contain unique identities.",
            ),
            Self::Resource => (
                "view_resource",
                "A referenced resource does not belong to this board.",
            ),
            Self::FilterMirror => (
                "view_filter_mirror",
                "Mirror filters are unavailable for connected-board values.",
            ),
            Self::FilterButton => (
                "view_filter_button",
                "Choose a column with item values to filter.",
            ),
            Self::FilterFormula => (
                "view_filter_formula",
                "Formula filters are unavailable in the supported numeric subset. Choose a stored numeric column.",
            ),
            Self::FilterFiles => (
                "view_filter_files",
                "Files and document filters are unavailable. Choose a stored text or numeric column.",
            ),
            Self::GroupFilter => (
                "view_group_filter",
                "Group filters use this board's group identities with is or is not.",
            ),
            Self::CurrentUser => (
                "view_current_user",
                "Current user applies only to People columns.",
            ),
            Self::RelativeDate => (
                "view_relative_date",
                "Relative dates apply only to Date columns.",
            ),
            Self::EmptyComparison => (
                "view_empty_comparison",
                "Empty comparisons do not take values, current user or a date preset.",
            ),
            Self::FilterValue => ("view_filter_value", "Choose a filter value."),
            Self::FilterNonempty => (
                "view_filter_nonempty",
                "Choose a non-empty filter value, or use is empty.",
            ),
            Self::Operator => (
                "view_operator",
                "This operator does not apply to the chosen column.",
            ),
            Self::SingleValue => (
                "view_single_value",
                "Choose exactly one value for this comparison.",
            ),
            Self::TextContains => (
                "view_text_contains",
                "Text contains comparisons use one value.",
            ),
            Self::Number => (
                "view_number",
                "Use a plain decimal number with a dot separator, or preserve the value in a Text column.",
            ),
            Self::Checkbox => ("view_checkbox", "Checkbox filters use true or false."),
            Self::WeekPreset => (
                "view_week_preset",
                "Week presets support is or is not. Choose a calendar date for before or after comparisons.",
            ),
            Self::DateWindow => (
                "view_date_window",
                "Relative windows use one value of 0–36500 days, without another date preset.",
            ),
            Self::Date => (
                "view_date",
                "Date comparisons use one date in YYYY-MM-DD format.",
            ),
            Self::Label => (
                "view_label",
                "A filter label does not belong to this column.",
            ),
            Self::People => (
                "view_people",
                "Choose known people on this board, or use the current-user option.",
            ),
            Self::GroupBy => ("view_group_by", "Group by requires a Status column."),
            Self::Location => (
                "view_location",
                "Maps require a Location column with stored coordinates.",
            ),
            Self::Kanban => (
                "view_kanban",
                "Choose the same Status column for Kanban and Group by.",
            ),
            Self::DateColumn => (
                "view_date_column",
                "Choose a Date or Timeline column to configure this view.",
            ),
            Self::EndDate => (
                "view_end_date",
                "Choose a start-date column before an end-date column.",
            ),
            Self::CollapsedGroups => ("view_collapsed_groups", "Choose this view's status groups."),
            Self::CollapsedUnique => ("view_collapsed_unique", "Use distinct collapsed groups."),
            Self::Widths => ("view_widths", "Use one width per column."),
            Self::Width => ("view_width", "Column widths are 60–1200 pixels."),
            Self::SortMirror => (
                "view_sort_mirror",
                "Mirror sorting is unavailable for connected-board values.",
            ),
            Self::SortButton => (
                "view_sort_button",
                "Choose a column with item values to sort.",
            ),
            Self::SortFormula => (
                "view_sort_formula",
                "Formula sorting is unavailable in the supported numeric subset. Choose a stored numeric column.",
            ),
            Self::SortFiles => (
                "view_sort_files",
                "Files and document sorting is unavailable. Choose a stored text or numeric column.",
            ),
            Self::SortDirection => ("view_sort_direction", "Choose a supported sort direction."),
            Self::Facets => (
                "view_facets",
                "Request up to 12 distinct facet columns at once.",
            ),
            Self::Principals => (
                "view_principals",
                "Resolve at most 10,000 explicit principals at once.",
            ),
        }
    }

    pub fn code(self) -> &'static str {
        self.description().0
    }
    pub fn message(self) -> &'static str {
        self.description().1
    }
}

fn initial_revision() -> i64 {
    1
}

/// The quick-filter choices shared by native and browser saved views.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewFilters {
    pub status_values: Vec<String>,
    pub include_empty_status: bool,
    pub group_ids: Vec<String>,
}

impl ViewFilters {
    pub fn matches(&self, status: Option<&str>, group: &str) -> bool {
        (self.group_ids.is_empty() || self.group_ids.iter().any(|id| id == group))
            && self.matches_status(status)
    }

    pub fn matches_status(&self, status: Option<&str>) -> bool {
        if self.include_empty_status {
            return status.is_none();
        }
        self.status_values.is_empty()
            || status.is_some_and(|value| self.status_values.iter().any(|key| key == value))
    }
}

#[cfg(test)]
mod tests {
    use super::ViewFilters;

    #[test]
    fn quick_filters_replace_labels_with_empty_and_intersect_groups() {
        let mut filters = ViewFilters::default();
        assert!(filters.matches(None, "main"));
        assert!(filters.matches(Some("done"), "main"));
        filters.status_values.push("stuck".into());
        assert!(filters.matches(Some("stuck"), "main"));
        assert!(!filters.matches(None, "main"));
        filters.include_empty_status = true;
        filters.status_values.clear();
        assert!(filters.matches(None, "main"));
        assert!(!filters.matches(Some("stuck"), "main"));
        assert!(!filters.matches(Some("done"), "main"));
        filters.group_ids.push("main".into());
        assert!(!filters.matches(Some("stuck"), "other"));
        assert!(!filters.matches(None, "other"));
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedView {
    pub id: Uuid,
    #[serde(default)]
    pub board_id: Uuid,
    pub name: String,
    pub filter: String,
    pub shared: bool,
    pub owner: Uuid,
    #[serde(default)]
    pub filters: ViewFilters,
    #[serde(default)]
    pub kind: ViewKind,
    #[serde(default)]
    pub settings: Option<ViewSettings>,
    #[serde(default = "initial_revision")]
    pub revision: i64,
    #[serde(default)]
    pub issues: Vec<String>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub is_main: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct TableViewQuery {
    pub view_id: Option<Uuid>,
    pub settings: Option<ViewSettings>,
}
impl TableViewQuery {
    pub fn saved(view_id: Option<Uuid>) -> Self {
        Self {
            view_id,
            settings: None,
        }
    }
    pub fn preview(view_id: Option<Uuid>, settings: ViewSettings) -> Self {
        Self {
            view_id,
            settings: Some(settings),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct TableViewGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub total_count: usize,
    pub subitem_count: usize,
    pub source_group_id: Option<String>,
    pub status_column_id: Option<Uuid>,
    pub status_label_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ViewCatalog {
    pub views: Vec<SavedView>,
    pub selected_view_id: Uuid,
    pub board_revision: i64,
    pub selection_revision: i64,
}
impl ViewCatalog {
    pub fn checked(self, board: Uuid) -> Result<Self, crate::EditError> {
        let mut ids = std::collections::HashSet::new();
        if board.is_nil()
            || self.board_revision < 1
            || self.selection_revision < 0
            || self.views.iter().filter(|view| view.is_main).count() != 1
            || !self
                .views
                .iter()
                .any(|view| view.id == self.selected_view_id)
            || self.views.iter().any(|view| {
                view.id.is_nil()
                    || view.board_id != board
                    || view.revision < 1
                    || !ids.insert(view.id)
            })
        {
            return Err(crate::EditError::Transport);
        }
        Ok(self)
    }
}

pub type SaveBoardView = SaveVisualView;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct DuplicateView {
    pub expected_revision: i64,
    pub new_id: Uuid,
    pub name: String,
}
impl DuplicateView {
    pub fn new(expected_revision: i64, new_id: Uuid, name: String) -> Self {
        Self {
            expected_revision,
            new_id,
            name,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct DeleteView {
    pub expected_revision: i64,
}
impl DeleteView {
    pub fn new(expected_revision: i64) -> Self {
        Self { expected_revision }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ReorderViews {
    pub expected_board_revision: i64,
    pub expected_selection_revision: Option<i64>,
    pub ids: Vec<Uuid>,
}
impl ReorderViews {
    pub fn new(
        expected_board_revision: i64,
        expected_selection_revision: Option<i64>,
        ids: Vec<Uuid>,
    ) -> Self {
        Self {
            expected_board_revision,
            expected_selection_revision,
            ids,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SaveMapView {
    pub id: Uuid,
    pub name: String,
    pub expected_revision: i64,
    pub settings: ViewSettings,
}

impl SaveMapView {
    pub fn new(id: Uuid, name: String, expected_revision: i64, settings: ViewSettings) -> Self {
        Self {
            id,
            name,
            expected_revision,
            settings,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct MapQuery {
    pub settings: Option<ViewSettings>,
}

impl MapQuery {
    pub fn saved() -> Self {
        Self { settings: None }
    }
    pub fn preview(settings: ViewSettings) -> Self {
        Self {
            settings: Some(settings),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct VisualQuery {
    pub settings: Option<ViewSettings>,
}

impl VisualQuery {
    pub fn saved() -> Self {
        Self { settings: None }
    }
    pub fn preview(settings: ViewSettings) -> Self {
        Self {
            settings: Some(settings),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SaveVisualView {
    pub id: Uuid,
    pub name: String,
    pub expected_revision: i64,
    pub kind: ViewKind,
    pub settings: ViewSettings,
}

impl SaveVisualView {
    pub fn new(
        id: Uuid,
        name: String,
        expected_revision: i64,
        kind: ViewKind,
        settings: ViewSettings,
    ) -> Self {
        Self {
            id,
            name,
            expected_revision,
            kind,
            settings,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserWeekStart {
    #[default]
    Monday,
    Sunday,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct MapPoint {
    pub id: Uuid,
    pub name: String,
    pub address: String,
    pub latitude: String,
    pub longitude: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct MapReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i64,
    pub matched_items: usize,
    pub points: Vec<MapPoint>,
    pub issues: Vec<String>,
    #[serde(default)]
    pub evaluated_at: String,
    #[serde(default)]
    pub time_zone: String,
}

impl MapReport {
    pub fn from_chart(report: &ChartReport, widget: &ChartWidgetResult) -> Self {
        Self {
            board_id: report.board_id,
            view_id: report.view_id,
            view_revision: report.view_revision,
            matched_items: widget.matched_items,
            points: widget.map_points.clone().unwrap_or_default(),
            issues: widget.issues.clone(),
            evaluated_at: report.evaluated_at.clone(),
            time_zone: report.time_zone.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct KanbanLane {
    pub id: String,
    pub name: String,
    pub color: String,
    pub total: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct VisualItem {
    pub id: Uuid,
    pub name: String,
    pub revision: i64,
    pub group_id: String,
    pub status_label_id: Option<String>,
    pub people: Vec<String>,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default)]
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct VisualReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i64,
    pub saved_view: SavedView,
    pub board_revision: i64,
    pub matched_items: usize,
    pub lanes: Vec<KanbanLane>,
    pub cards: Vec<VisualItem>,
    pub issues: Vec<String>,
    pub people_column_id: Option<Uuid>,
    pub people_column_name: Option<String>,
    #[serde(default)]
    pub today: String,
    #[serde(default)]
    pub time_zone: String,
    #[serde(default)]
    pub week_start: UserWeekStart,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CreateKanbanItem {
    pub id: Uuid,
    pub expected_view_revision: i64,
    pub name: String,
    pub status_label_id: Option<String>,
}
impl CreateKanbanItem {
    pub fn new(
        id: Uuid,
        expected_view_revision: i64,
        name: String,
        status_label_id: Option<String>,
    ) -> Self {
        Self {
            id,
            expected_view_revision,
            name,
            status_label_id,
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn read_view_catalog(&self, board: Uuid) -> Result<ViewCatalog, crate::EditError> {
        let (catalog, _): (ViewCatalog, _) = self.gql_as(
            "GET",
            &format!("/navigation/boards/{board}/views/catalogue"),
            None,
        )?;
        catalog.checked(board)
    }
    pub fn save_board_view(
        &self,
        board: Uuid,
        input: &SaveBoardView,
    ) -> Result<SavedView, crate::EditError> {
        let (saved, _): (SavedView, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/views"),
            Some(serde_json::to_value(input).map_err(|_| crate::EditError::InvalidDraft)?),
        )?;
        if saved.board_id != board
            || saved.id != input.id
            || (input.expected_revision != 0 && saved.kind != input.kind)
            || saved.revision < 1
        {
            return Err(crate::EditError::Transport);
        }
        Ok(saved)
    }
    pub fn duplicate_board_view(
        &self,
        board: Uuid,
        view: Uuid,
        input: &DuplicateView,
    ) -> Result<SavedView, crate::EditError> {
        let (saved, _): (SavedView, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/duplicate"),
            Some(serde_json::to_value(input).map_err(|_| crate::EditError::InvalidDraft)?),
        )?;
        if saved.board_id != board
            || saved.id != input.new_id
            || saved.id == view
            || saved.revision < 1
        {
            return Err(crate::EditError::Transport);
        }
        Ok(saved)
    }
    pub fn delete_board_view(
        &self,
        board: Uuid,
        view: Uuid,
        input: &DeleteView,
    ) -> Result<bool, crate::EditError> {
        let (removed, _): (bool, _) = self.gql_as(
            "DELETE",
            &format!("/navigation/boards/{board}/views/{view}"),
            Some(serde_json::to_value(input).map_err(|_| crate::EditError::InvalidDraft)?),
        )?;
        Ok(removed)
    }
    pub fn select_board_view(
        &self,
        board: Uuid,
        view: Uuid,
    ) -> Result<ViewCatalog, crate::EditError> {
        let (catalog, _): (ViewCatalog, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/select"),
            None,
        )?;
        let catalog = catalog.checked(board)?;
        if catalog.selected_view_id != view {
            return Err(crate::EditError::Transport);
        }
        Ok(catalog)
    }
    pub fn reorder_board_views(
        &self,
        board: Uuid,
        input: &ReorderViews,
    ) -> Result<ViewCatalog, crate::EditError> {
        let (catalog, _): (ViewCatalog, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/views/reorder"),
            Some(serde_json::to_value(input).map_err(|_| crate::EditError::InvalidDraft)?),
        )?;
        let catalog = catalog.checked(board)?;
        if catalog
            .views
            .iter()
            .map(|view| view.id)
            .ne(input.ids.iter().copied())
        {
            return Err(crate::EditError::Transport);
        }
        Ok(catalog)
    }
    pub fn save_board_form(
        &self,
        board: Uuid,
        input: &SaveVisualView,
    ) -> Result<SavedView, BoardFormError> {
        let (saved, _): (SavedView, _) = self.gql_with_decoder(
            "PUT",
            &format!("/navigation/boards/{board}/visual-views"),
            Some(serde_json::to_value(input).map_err(|_| crate::EditError::InvalidDraft)?),
            crate::gql::decode_board_form,
        )?;
        if saved.id != input.id
            || saved.revision < 1
            || saved.kind != ViewKind::Form
            || saved
                .settings
                .as_ref()
                .and_then(|settings| settings.form.as_ref())
                .is_none()
        {
            return Err(crate::EditError::Transport.into());
        }
        Ok(saved)
    }

    pub fn submit_board_form(
        &self,
        board: Uuid,
        view: Uuid,
        input: &SubmitBoardForm,
        uploads: &[BoardFormUpload],
    ) -> Result<BoardFormResult, BoardFormError> {
        if input.submission_id.is_nil() || input.expected_revision < 1 {
            return Err(crate::EditError::InvalidDraft.into());
        }
        let path = format!("/navigation/boards/{board}/views/{view}/form-submissions");
        let result = if uploads.is_empty() {
            let (result, _): (BoardFormResult, _) = self.gql_with_decoder(
                "POST",
                &path,
                Some(serde_json::to_value(input).map_err(|_| crate::EditError::InvalidDraft)?),
                crate::gql::decode_board_form,
            )?;
            result
        } else {
            let (content_type, bytes) = form_submission_multipart(input, uploads)?;
            let request = self
                .http
                .post(format!("{}{path}", self.origin()))
                .config()
                .http_status_as_error(false)
                .build();
            let mut response = self
                .authorize(request)
                .header("Content-Type", content_type)
                .send(bytes.as_slice())
                .map_err(|_| crate::EditError::Transport)?;
            let status = response.status().as_u16();
            if status != 200 {
                let body = response
                    .body_mut()
                    .with_config()
                    .limit(4096)
                    .read_to_vec()
                    .unwrap_or_default();
                return Err(BoardFormError::from_http(status, &body));
            }
            let bytes = response
                .body_mut()
                .with_config()
                .limit(64 * 1024)
                .read_to_vec()
                .map_err(|_| crate::EditError::Transport)?;
            serde_json::from_slice(&bytes).map_err(|_| crate::EditError::Transport)?
        };
        result
            .checked(board, view, input)
            .map_err(BoardFormError::from)
    }
    pub fn read_view_facets(
        &self,
        board: Uuid,
        query: &ViewFacetsQuery,
    ) -> Result<ViewFacets, super::EditError> {
        let (facets, _): (ViewFacets, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/view-facets"),
            Some(serde_json::to_value(query).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(facets)
    }

    pub fn read_view_principals(
        &self,
        board: Uuid,
        retained: &[String],
    ) -> Result<Vec<ViewPrincipal>, super::EditError> {
        let (principals, _): (Vec<ViewPrincipal>, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/view-principals"),
            Some(serde_json::json!({"retained_ids": retained})),
        )?;
        Ok(principals)
    }

    pub fn read_map_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: &MapQuery,
    ) -> Result<MapReport, super::EditError> {
        let (report, _): (MapReport, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/map"),
            Some(serde_json::to_value(query).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        if report.board_id != board || report.view_id != view || report.view_revision < 1 {
            return Err(super::EditError::Transport);
        }
        Ok(report)
    }

    pub fn save_map_view(
        &self,
        board: Uuid,
        input: &SaveMapView,
    ) -> Result<SavedView, super::EditError> {
        let (saved, _): (SavedView, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/map-views"),
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        if saved.id != input.id
            || saved.kind != ViewKind::Map
            || !saved.shared
            || saved.revision < 1
        {
            return Err(super::EditError::Transport);
        }
        Ok(saved)
    }

    pub fn read_chart_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: &VisualQuery,
    ) -> Result<ChartReport, super::EditError> {
        let (report, _): (ChartReport, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/charts"),
            Some(serde_json::to_value(query).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        if report.board_id != board
            || report.view_id != view
            || report.view_revision < 1
            || report.board_revision < 1
            || report.saved_view.id != view
            || report.saved_view.revision != report.view_revision
            || report.saved_view.kind != ViewKind::Charts
            || report.saved_view.settings.is_none()
        {
            return Err(super::EditError::Transport);
        }
        Ok(report)
    }

    pub fn read_visual_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: &VisualQuery,
    ) -> Result<VisualReport, super::EditError> {
        let (report, _): (VisualReport, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/visual"),
            Some(serde_json::to_value(query).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        if report.board_id != board
            || report.view_id != view
            || report.view_revision < 1
            || report.board_revision < 1
            || report.saved_view.id != view
            || report.saved_view.revision != report.view_revision
            || !matches!(
                report.saved_view.kind,
                ViewKind::Kanban | ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt
            )
            || report.saved_view.settings.is_none()
        {
            return Err(super::EditError::Transport);
        }
        Ok(report)
    }

    pub fn save_visual_view(
        &self,
        board: Uuid,
        input: &SaveVisualView,
    ) -> Result<SavedView, super::EditError> {
        let (saved, _): (SavedView, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/visual-views"),
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        if saved.id != input.id || saved.kind != input.kind || !saved.shared || saved.revision < 1 {
            return Err(super::EditError::Transport);
        }
        Ok(saved)
    }

    pub fn create_kanban_item(
        &self,
        board: Uuid,
        view: Uuid,
        input: &CreateKanbanItem,
    ) -> Result<super::SavedItem, super::EditError> {
        let (saved, _): (super::SavedItem, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/views/{view}/kanban/items"),
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        if saved.id != input.id || saved.revision < 1 {
            return Err(super::EditError::Transport);
        }
        Ok(saved)
    }
}

#[cfg(test)]
mod form_transport_tests {
    use super::*;
    #[test]
    fn multipart_keeps_binary_bytes_and_only_referenced_file_identities() {
        let file = Uuid::from_u128(501);
        let mut answer = FormAnswerInput::new("$files".into());
        answer.attachment_ids = Some(vec![file]);
        let input = SubmitBoardForm::new(2, Uuid::from_u128(502), vec![answer]);
        let upload = BoardFormUpload::new(file, "signature.png".into(), vec![0, 255, 13, 10, 0]);
        let (kind, body) = form_submission_multipart(
            &input,
            &[
                upload.clone(),
                BoardFormUpload::new(Uuid::from_u128(503), "unused".into(), vec![9]),
            ],
        )
        .unwrap();
        assert!(kind.starts_with("multipart/form-data; boundary="));
        let header = String::from_utf8_lossy(&body);
        assert!(header.contains(&format!("name=\"{file}\"; filename=\"signature.png\"")));
        assert!(header.contains("name=\"input\""));
        assert!(!header.contains("unused"));
        assert!(
            body.windows(upload.content.len())
                .any(|bytes| bytes == upload.content)
        );
        let collision = BoardFormUpload::new(
            file,
            "boundary.txt".into(),
            format!("\r\n--boardcraft-form-{}-0", input.submission_id).into_bytes(),
        );
        let (collision_type, _) = form_submission_multipart(&input, &[collision]).unwrap();
        assert!(collision_type.ends_with("-1"));
        assert!(
            collision_type
                .strip_prefix("multipart/form-data; boundary=")
                .unwrap()
                .len()
                <= 70
        );
        let mut unsafe_file = upload.clone();
        unsafe_file.name = "bad\r\nInjected: x".into();
        assert!(form_submission_multipart(&input, &[unsafe_file]).is_err());
        assert!(form_submission_multipart(&input, &[upload.clone(), upload]).is_err());
        let known = BoardFormError::from_http(
            409,
            br#"{"code":"CONFLICT","message":"Your response changed."}"#,
        );
        assert_eq!(known.message(), "Your response changed.");
        assert!(!known.uncertain());
        assert!(BoardFormError::from_http(500, b"partial").uncertain());
        assert!(BoardFormError::from_http(422, b"partial").uncertain());
        let call = crate::gql::translate(
            "POST",
            &format!("/navigation/boards/{file}/views/{file}/form-submissions"),
            Some(&serde_json::to_value(&input).unwrap()),
        )
        .unwrap();
        for (status, expected) in [
            (401, crate::EditError::SessionRejected),
            (403, crate::EditError::PermissionDenied),
        ] {
            let response = serde_json::json!({"errors":[{"message":"Reconnect","extensions":{"http":status,"code":"session_rejected"}}]});
            let error =
                crate::gql::decode_board_form::<BoardFormResult>(&call, &response).unwrap_err();
            assert_eq!(error.edit_error(), Some(expected));
            assert!(!error.uncertain());
        }
    }
}
