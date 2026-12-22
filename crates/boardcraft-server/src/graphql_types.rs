//! Typed GraphQL output objects for the Boardcraft server.

use juniper::{GraphQLEnum, GraphQLInputObject, GraphQLObject, GraphQLUnion};
use serde::{Deserialize, Deserializer, Serialize, de, de::DeserializeOwned};
use serde_json::Value;
use uuid::Uuid;

fn plugin_ui_json<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let entries = Vec::<boardcraft_api::plugins::ui::Installed>::deserialize(d)?;
    serde_json::to_string(&entries)
        .map(Some)
        .map_err(de::Error::custom)
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ColumnKind")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlColumnKind {
    #[graphql(name = "files")]
    Files,
    #[graphql(name = "text")]
    Text,
    #[graphql(name = "long_text")]
    LongText,
    #[graphql(name = "status")]
    Status,
    #[graphql(name = "number")]
    Number,
    #[graphql(name = "rating")]
    Rating,
    #[graphql(name = "color_picker")]
    ColorPicker,
    #[graphql(name = "checkbox")]
    Checkbox,
    #[graphql(name = "date")]
    Date,
    #[graphql(name = "link")]
    Link,
    #[graphql(name = "email")]
    Email,
    #[graphql(name = "phone")]
    Phone,
    #[graphql(name = "hour")]
    Hour,
    #[graphql(name = "country")]
    Country,
    #[graphql(name = "week")]
    Week,
    #[graphql(name = "location")]
    Location,
    #[graphql(name = "timeline")]
    Timeline,
    #[graphql(name = "world_clock")]
    WorldClock,
    #[graphql(name = "doc")]
    Doc,
    #[graphql(name = "vote")]
    Vote,
    #[graphql(name = "item_id")]
    ItemId,
    #[graphql(name = "creation_log")]
    CreationLog,
    #[graphql(name = "last_updated")]
    LastUpdated,
    #[graphql(name = "auto_number")]
    AutoNumber,
    #[graphql(name = "progress_tracking")]
    ProgressTracking,
    #[graphql(name = "formula")]
    Formula,
    #[graphql(name = "mirror")]
    Mirror,
    #[graphql(name = "time_tracking")]
    TimeTracking,
    #[graphql(name = "EXTRACT_INFO")]
    ExtractInfo,
    #[graphql(name = "button")]
    Button,
    #[graphql(name = "people")]
    People,
    #[graphql(name = "dropdown")]
    Dropdown,
    #[graphql(name = "tags")]
    Tags,
    #[graphql(name = "connect_boards")]
    ConnectBoards,
    #[graphql(name = "DEPENDENCY")]
    Dependency,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "SavedItem")]
pub(crate) struct GqlSavedItem {
    pub id: Uuid,
    pub title: String,
    pub revision: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_item_id: Option<Uuid>,
    #[serde(default)]
    pub update_count: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ResourceState")]
#[serde(rename_all = "lowercase")]
pub(crate) enum GqlResourceState {
    #[graphql(name = "ACTIVE")]
    Active,
    #[graphql(name = "ARCHIVED")]
    Archived,
    #[graphql(name = "DELETED")]
    Deleted,
    #[graphql(name = "STAGING")]
    Staging,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "BoardRecord")]
pub(crate) struct GqlBoardRecord {
    #[serde(default)]
    pub plugin_ui_json: Option<String>,
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub position: i32,
    pub revision: i32,
    pub state: GqlResourceState,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(rename = "type", default)]
    pub access_type: String,
    #[serde(default)]
    pub is_template: bool,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub subscriber_ids: Vec<Uuid>,
}

#[derive(Debug, GraphQLInputObject, Serialize)]
#[graphql(name = "CreateBoardInput")]
pub(crate) struct GqlCreateBoard {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
}

#[derive(Debug, Deserialize, GraphQLObject)]
#[graphql(name = "CreatedBoard")]
pub(crate) struct GqlCreatedBoard {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
}

/// One saved board integration, as the shared Integrate surface reads it.
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "BoardIntegration")]
pub(crate) struct GqlBoardIntegration {
    pub id: Uuid,
    pub board_id: Uuid,
    pub revision: i32,
    pub name: String,
    pub kind: String,
    pub group_id: String,
    pub phone_column_id: Option<Uuid>,
    pub reported_by_column_id: Option<Uuid>,
    pub message_column_id: Option<Uuid>,
    pub enabled: bool,
    pub has_token: bool,
    pub actor_id: Uuid,
    pub created_by: Uuid,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "GroupColumnSummary")]
pub(crate) struct GqlGroupColumnSummary {
    pub group_id: Option<String>,
    pub column_id: Uuid,
    pub label_id: Option<String>,
    pub count: i32,
    pub start: Option<String>,
    pub end: Option<String>,
    pub value: Option<String>,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "SubitemCount")]
pub(crate) struct GqlSubitemCount {
    pub item_id: Uuid,
    pub count: i32,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "BoardGroup")]
pub(crate) struct GqlBoardGroup {
    pub id: String,
    pub board_id: Uuid,
    pub revision: i32,
    pub state: GqlResourceState,
    pub collapsed: bool,
    pub name: String,
    pub position: i32,
    pub color: String,
    pub item_count: i32,
    pub subitem_count: i32,
    pub subitem_counts: Vec<GqlSubitemCount>,
    pub summaries: Option<Vec<GqlGroupColumnSummary>>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct GqlWorkItem {
    pub fields: super::search_items::Fields,
    pub id: Uuid,
    pub board_id: Uuid,
    pub name: String,
    pub group_id: String,
    pub revision: i32,
    pub parent_item_id: Option<Uuid>,
    pub update_count: i32,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "TablePreviewParent")]
pub(crate) struct GqlTablePreviewParent {
    pub ordinal: i32,
    pub parent: Uuid,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "BoardSnapshot")]
pub(crate) struct GqlBoardSnapshot {
    pub preview_titles: Vec<String>,
    pub preview_parents: Vec<GqlTablePreviewParent>,
    pub column_summaries: Vec<GqlGroupColumnSummary>,
    pub saved_view: Option<GqlSavedView>,
    pub view_groups: Vec<GqlTableViewGroup>,
    pub issues: Vec<String>,
    pub board: GqlBoardRecord,
    pub groups: Vec<GqlBoardGroup>,
    pub items: Vec<GqlWorkItem>,
    pub search_revision: Option<Uuid>,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "DevelopmentPerson")]
pub(crate) struct GqlDevelopmentPerson {
    pub id: String,
    pub name: String,
    pub role: String,
    pub can_assign: bool,
    pub can_mention: bool,
    pub can_edit_board: bool,
    pub profile_label: Option<String>,
    pub avatar_data_url: Option<String>,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "WorkspaceRecord")]
pub(crate) struct GqlWorkspaceRecord {
    pub id: Uuid,
    pub name: String,
    pub position: i32,
    pub revision: i32,
    pub state: GqlResourceState,
    pub is_closed: bool,
    pub folders: Vec<String>,
    pub member_ids: Vec<String>,
    pub created_by: String,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "BoardNavigation")]
pub(crate) struct GqlBoardNavigation {
    pub me: Option<GqlDevelopmentPerson>,
    pub people: Vec<GqlDevelopmentPerson>,
    pub workspaces: Vec<GqlWorkspaceRecord>,
    pub boards: Vec<GqlBoardRecord>,
    pub recent_workspace_ids: Vec<Uuid>,
    pub favorite_board_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "WorkspaceDetails")]
pub(crate) struct GqlWorkspaceDetails {
    pub assets: Vec<GqlWorkspaceAsset>,
    pub collaborators: Option<Vec<GqlWorkspaceCollaborator>>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "WorkspaceAsset")]
pub(crate) struct GqlWorkspaceAsset {
    pub board_id: Uuid,
    pub creator: Option<String>,
    pub created_at: Option<String>,
    pub modified_at: Option<String>,
    pub folder: Option<String>,
    pub is_template: bool,
    pub favorite: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "WorkspaceCollaborator")]
pub(crate) struct GqlWorkspaceCollaborator {
    pub name: String,
    pub title: Option<String>,
    pub email: Option<String>,
    pub owner: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "HomeWorkspace")]
pub(crate) struct GqlHomeWorkspace {
    pub id: Uuid,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "HomeDestination")]
pub(crate) struct GqlHomeDestination {
    pub board_id: Uuid,
    pub name: String,
    pub workspace_name: String,
    pub favorite: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ThemePalette")]
pub(crate) struct GqlThemePalette {
    pub mode: String,
    pub background: String,
    pub home_background: String,
    pub surface: String,
    pub raised: String,
    pub foreground: String,
    pub secondary: String,
    pub accent: String,
    pub selected: String,
    pub outline: String,
    pub link: String,
    pub favorites: String,
    pub favorite_star: String,
    pub art: String,
    pub art_panel: String,
    pub art_row: String,
    pub art_green: String,
    pub art_amber: String,
    pub art_red: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ThemeState")]
pub(crate) struct GqlThemeState {
    pub preference: String,
    pub palette: GqlThemePalette,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "PersonalProfile")]
pub(crate) struct GqlPersonalProfile {
    pub revision: i32,
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub role: String,
    pub title: Option<String>,
    pub phone: Option<String>,
    pub mobile_phone: Option<String>,
    pub location: Option<String>,
    pub birthday: Option<String>,
    pub work_anniversary: Option<String>,
    pub avatar_data_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "QuickSearchPage")]
pub(crate) struct GqlQuickSearchPage {
    pub rows: Vec<GqlQuickSearchRow>,
    pub recents: Vec<String>,
    pub total: i32,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "QuickSearchRow")]
pub(crate) struct GqlQuickSearchRow {
    pub kind: String,
    pub id: Uuid,
    pub board_id: Option<Uuid>,
    pub title: String,
    pub subtitle: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "NotificationSettings")]
pub(crate) struct GqlNotificationSettings {
    pub revision: i32,
    pub email: Option<String>,
    pub push_enabled: bool,
    pub email_enabled: bool,
    pub mentions: bool,
    pub assignments: bool,
    pub replies: bool,
    pub reactions: bool,
    pub automations: bool,
    pub delivery_status: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "Home")]
pub(crate) struct GqlHome {
    pub person_name: String,
    pub can_create_board: bool,
    pub unread: i32,
    pub favorites: Vec<GqlHomeDestination>,
    pub recent: Vec<GqlHomeDestination>,
    pub workspaces: Vec<GqlHomeWorkspace>,
    pub theme: GqlThemePalette,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWorkItem")]
pub(crate) struct GqlMyWorkItem {
    pub id: Uuid,
    pub name: String,
    pub board_id: Uuid,
    pub board_name: String,
    pub group_id: String,
    pub group_name: String,
    pub parent_item_id: Option<Uuid>,
    pub due: Option<String>,
    pub status: Option<GqlMyWorkStatus>,
    pub date_column: Option<GqlMyWorkColumn>,
    pub status_column: Option<GqlMyWorkColumn>,
    pub people: Vec<GqlMyWorkPerson>,
    pub is_done: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWorkStatus")]
pub(crate) struct GqlMyWorkStatus {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWorkColumn")]
pub(crate) struct GqlMyWorkColumn {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWorkBoard")]
pub(crate) struct GqlMyWorkBoard {
    pub id: Uuid,
    pub name: String,
    pub workspace_name: String,
    pub can_create: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWorkPerson")]
pub(crate) struct GqlMyWorkPerson {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWorkGroup")]
pub(crate) struct GqlMyWorkGroup {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, GraphQLEnum)]
#[graphql(name = "MyWorkBucketKind")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum GqlMyWorkBucketKind {
    PastDates,
    Today,
    ThisWeek,
    NextWeek,
    Later,
    NoDate,
}

#[derive(Clone, Debug, Serialize, GraphQLInputObject)]
#[graphql(name = "MyWorkInput")]
pub(crate) struct GqlMyWorkInput {
    bucket: Option<GqlMyWorkBucketKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    page_size: Option<i32>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWorkBucket")]
pub(crate) struct GqlMyWorkBucket {
    pub kind: GqlMyWorkBucketKind,
    pub total_count: i32,
    pub next_offset: Option<i32>,
    pub items: Vec<GqlMyWorkItem>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWorkPreferences")]
pub(crate) struct GqlMyWorkPreferences {
    pub revision: i32,
    pub board_ids: Vec<Uuid>,
    pub person_ids: Vec<String>,
    pub hide_done: bool,
}

#[derive(Clone, Debug, Serialize, GraphQLInputObject)]
#[graphql(name = "SaveMyWorkPreferencesInput")]
pub(crate) struct GqlSaveMyWorkPreferences {
    expected_revision: i32,
    board_ids: Vec<Uuid>,
    person_ids: Vec<String>,
    hide_done: bool,
}

#[derive(Clone, Debug, Serialize, GraphQLInputObject)]
#[graphql(name = "CreateMyWorkItemInput")]
pub(crate) struct GqlCreateMyWorkItem {
    id: Uuid,
    board_id: Uuid,
    group_id: String,
    name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "CreatedMyWorkItem")]
pub(crate) struct GqlCreatedMyWorkItem {
    pub id: Uuid,
    pub board_id: Uuid,
    pub group_id: String,
    pub name: String,
    pub revision: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MyWork")]
pub(crate) struct GqlMyWork {
    pub preferences: GqlMyWorkPreferences,
    pub boards: Vec<GqlMyWorkBoard>,
    pub people: Vec<GqlMyWorkPerson>,
    pub can_create: bool,
    pub buckets: Vec<GqlMyWorkBucket>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewFilters")]
pub(crate) struct GqlViewFilters {
    pub status_values: Vec<String>,
    pub include_empty_status: bool,
    pub group_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "SavedView")]
pub(crate) struct GqlSavedView {
    pub board_id: Uuid,
    pub position: i32,
    pub is_main: bool,
    #[serde(default)]
    pub issues: Vec<String>,
    pub id: Uuid,
    pub name: String,
    pub filter: String,
    pub shared: bool,
    pub owner: Uuid,
    pub filters: GqlViewFilters,
    pub kind: GqlViewKind,
    pub settings: Option<GqlViewSettings>,
    pub revision: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewCatalog")]
pub(crate) struct GqlViewCatalog {
    pub views: Vec<GqlSavedView>,
    pub selected_view_id: Uuid,
    pub board_revision: i32,
    pub selection_revision: i32,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "TableViewGroup")]
pub(crate) struct GqlTableViewGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub total_count: i32,
    pub subitem_count: i32,
    pub source_group_id: Option<String>,
    pub status_column_id: Option<Uuid>,
    pub status_label_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ViewKind")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlViewKind {
    #[graphql(name = "table")]
    Table,
    #[graphql(name = "map")]
    Map,
    #[graphql(name = "kanban")]
    Kanban,
    #[graphql(name = "calendar")]
    Calendar,
    #[graphql(name = "timeline")]
    Timeline,
    #[graphql(name = "gantt")]
    Gantt,
    #[graphql(name = "charts")]
    Charts,
    #[graphql(name = "form")]
    Form,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MapPoint")]
pub(crate) struct GqlMapPoint {
    pub id: Uuid,
    pub name: String,
    pub address: String,
    pub latitude: String,
    pub longitude: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "FormSubmitAgainMode")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlFormSubmitAgainMode {
    #[graphql(name = "none")]
    None,
    #[graphql(name = "button")]
    Button,
}
#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "FormHeaderAlignment")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlFormHeaderAlignment {
    #[graphql(name = "left")]
    Left,
    #[graphql(name = "center")]
    Center,
    #[graphql(name = "right")]
    Right,
}
#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "BoardFormQuestionKind")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlBoardFormQuestionKind {
    #[graphql(name = "column")]
    Column,
    #[graphql(name = "files")]
    Files,
    #[graphql(name = "signature")]
    Signature,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "BoardFormDefinition")]
pub(crate) struct GqlBoardFormDefinition {
    pub title: String,
    pub description: String,
    pub accent_color: String,
    pub background_color: String,
    pub header_alignment: GqlFormHeaderAlignment,
    pub destination_group_id: String,
    pub accept_responses: bool,
    pub submit_button_text: String,
    pub success_title: String,
    pub success_message: String,
    pub submit_again: GqlFormSubmitAgainMode,
    pub import_issues: Vec<String>,
    pub questions: Vec<GqlBoardFormQuestion>,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "BoardFormQuestion")]
pub(crate) struct GqlBoardFormQuestion {
    pub column_id: String,
    pub kind: GqlBoardFormQuestionKind,
    pub title: String,
    pub description: String,
    pub visible: bool,
    pub required: bool,
    pub show_when: Option<GqlBoardFormCondition>,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "BoardFormCondition")]
pub(crate) struct GqlBoardFormCondition {
    pub column_id: String,
    pub values: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "BoardFormResult")]
pub(crate) struct GqlBoardFormResult {
    pub submission_id: Uuid,
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub item_id: Uuid,
    pub form_revision: i32,
    pub success_title: String,
    pub success_message: String,
    pub submit_again: GqlFormSubmitAgainMode,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ChartWidgetKind")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlChartWidgetKind {
    #[graphql(name = "bar")]
    Bar,
    #[graphql(name = "pie")]
    Pie,
    #[graphql(name = "number")]
    Number,
    #[graphql(name = "stacked_bar")]
    StackedBar,
    #[graphql(name = "line")]
    Line,
    #[graphql(name = "area")]
    Area,
    #[graphql(name = "donut")]
    Donut,
    #[graphql(name = "map")]
    Map,
}
#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ChartAggregationKind")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlChartAggregationKind {
    #[graphql(name = "count")]
    Count,
    #[graphql(name = "sum")]
    Sum,
    #[graphql(name = "average")]
    Average,
    #[graphql(name = "min")]
    Min,
    #[graphql(name = "max")]
    Max,
    #[graphql(name = "median")]
    Median,
}
#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ChartDateBucket")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlChartDateBucket {
    #[graphql(name = "week")]
    Week,
    #[graphql(name = "day")]
    Day,
    #[graphql(name = "month")]
    Month,
    #[graphql(name = "quarter")]
    Quarter,
    #[graphql(name = "year")]
    Year,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ChartWidgetDefinition")]
pub(crate) struct GqlChartWidgetDefinition {
    pub id: String,
    pub name: String,
    pub kind: GqlChartWidgetKind,
    pub group_ids: Vec<String>,
    pub filters: Vec<GqlViewFilter>,
    pub filter_mode: GqlViewFilterMode,
    pub filter_group: Option<GqlViewFilterGroup>,
    pub breakdown_column_id: Option<String>,
    pub date_column_id: Option<String>,
    pub stack_column_id: Option<String>,
    pub aggregation: GqlChartAggregationKind,
    pub value_column_id: Option<String>,
    pub date_bucket: GqlChartDateBucket,
    pub include_empty: bool,
    pub include_subitems: bool,
    pub configuration_note: Option<String>,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ChartPoint")]
pub(crate) struct GqlChartPoint {
    pub key: String,
    pub label: String,
    pub value: f64,
    pub color: String,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ChartSeries")]
pub(crate) struct GqlChartSeries {
    pub id: String,
    pub name: String,
    pub color: String,
    pub points: Vec<GqlChartPoint>,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ChartWidgetResult")]
pub(crate) struct GqlChartWidgetResult {
    pub id: String,
    pub name: String,
    pub kind: GqlChartWidgetKind,
    pub total: f64,
    pub matched_items: i32,
    pub plotted_items: i32,
    pub series: Vec<GqlChartSeries>,
    pub issues: Vec<String>,
    pub map_points: Option<Vec<GqlMapPoint>>,
}
#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ChartReport")]
pub(crate) struct GqlChartReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i32,
    pub saved_view: GqlSavedView,
    pub board_revision: i32,
    pub evaluated_at: String,
    pub time_zone: String,
    pub policy: String,
    pub widgets: Vec<GqlChartWidgetResult>,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ViewFilterMode")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlViewFilterMode {
    #[graphql(name = "all")]
    All,
    #[graphql(name = "any")]
    Any,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ViewFilterOperator")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlViewFilterOperator {
    #[graphql(name = "equals")]
    Equals,
    #[graphql(name = "not_equals")]
    NotEquals,
    #[graphql(name = "contains")]
    Contains,
    #[graphql(name = "not_contains")]
    NotContains,
    #[graphql(name = "contains_all")]
    ContainsAll,
    #[graphql(name = "is_empty")]
    IsEmpty,
    #[graphql(name = "is_not_empty")]
    IsNotEmpty,
    #[graphql(name = "less_than")]
    LessThan,
    #[graphql(name = "less_or_equal")]
    LessOrEqual,
    #[graphql(name = "greater_than")]
    GreaterThan,
    #[graphql(name = "greater_or_equal")]
    GreaterOrEqual,
    #[graphql(name = "before")]
    Before,
    #[graphql(name = "after")]
    After,
    #[graphql(name = "on_or_before")]
    OnOrBefore,
    #[graphql(name = "on_or_after")]
    OnOrAfter,
    #[graphql(name = "in_last_days")]
    InLastDays,
    #[graphql(name = "in_next_days")]
    InNextDays,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ViewRelativeDate")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlViewRelativeDate {
    #[graphql(name = "today")]
    Today,
    #[graphql(name = "yesterday")]
    Yesterday,
    #[graphql(name = "tomorrow")]
    Tomorrow,
    #[graphql(name = "this_week")]
    ThisWeek,
    #[graphql(name = "last_week")]
    LastWeek,
    #[graphql(name = "next_week")]
    NextWeek,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ViewSortDirection")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlViewSortDirection {
    #[graphql(name = "asc")]
    Asc,
    #[graphql(name = "desc")]
    Desc,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ViewStatusSort")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlViewStatusSort {
    #[graphql(name = "label_order")]
    LabelOrder,
    #[graphql(name = "alphabetical")]
    Alphabetical,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ViewPresentation")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlViewPresentation {
    #[graphql(name = "grouped")]
    Grouped,
    #[graphql(name = "flat")]
    Flat,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewFilter")]
pub(crate) struct GqlViewFilter {
    pub column_id: String,
    pub operator: GqlViewFilterOperator,
    pub values: Vec<String>,
    pub current_user: bool,
    pub relative_date: Option<GqlViewRelativeDate>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewFilterGroup")]
pub(crate) struct GqlViewFilterGroup {
    pub mode: GqlViewFilterMode,
    pub filters: Vec<GqlViewFilter>,
    pub groups: Vec<GqlViewFilterGroup>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewSort")]
pub(crate) struct GqlViewSort {
    pub column_id: String,
    pub direction: GqlViewSortDirection,
    pub status_sort: GqlViewStatusSort,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewColumnWidth")]
pub(crate) struct GqlViewColumnWidth {
    pub column_id: String,
    pub width: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewSettings")]
pub(crate) struct GqlViewSettings {
    pub form: Option<GqlBoardFormDefinition>,
    #[serde(default)]
    pub chart_widgets: Vec<GqlChartWidgetDefinition>,
    pub search: String,
    pub location_column_id: Option<Uuid>,
    pub status_column_id: Option<Uuid>,
    pub date_column_id: Option<Uuid>,
    pub end_date_column_id: Option<Uuid>,
    pub configuration_note: Option<String>,
    pub filters: Vec<GqlViewFilter>,
    pub filter_mode: GqlViewFilterMode,
    pub filter_group: Option<GqlViewFilterGroup>,
    pub sorts: Vec<GqlViewSort>,
    pub group_ids: Vec<String>,
    pub hidden_column_ids: Vec<String>,
    pub column_order: Vec<String>,
    pub column_widths: Vec<GqlViewColumnWidth>,
    pub collapsed_group_ids: Vec<String>,
    pub presentation: GqlViewPresentation,
    pub group_by_column_id: Option<Uuid>,
    pub show_empty_groups: bool,
    pub group_by_status_sort: GqlViewStatusSort,
    pub group_by_direction: GqlViewSortDirection,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewFacetValue")]
pub(crate) struct GqlViewFacetValue {
    pub value: String,
    pub label: String,
    pub count: i32,
    pub color: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewFacetColumn")]
pub(crate) struct GqlViewFacetColumn {
    pub column_id: String,
    pub values: Vec<GqlViewFacetValue>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewFacets")]
pub(crate) struct GqlViewFacets {
    pub matched_items: i32,
    pub columns: Vec<GqlViewFacetColumn>,
    pub issues: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ViewPrincipal")]
pub(crate) struct GqlViewPrincipal {
    pub id: String,
    pub name: String,
    pub label: String,
    pub kind: String,
    pub eligible: bool,
    #[serde(default)]
    pub avatar_data_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MapReport")]
pub(crate) struct GqlMapReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i32,
    pub matched_items: i32,
    pub points: Vec<GqlMapPoint>,
    pub issues: Vec<String>,
    pub evaluated_at: String,
    pub time_zone: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "KanbanLane")]
pub(crate) struct GqlKanbanLane {
    pub id: String,
    pub name: String,
    pub color: String,
    pub total: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "VisualItem")]
pub(crate) struct GqlVisualItem {
    pub id: Uuid,
    pub name: String,
    pub revision: i32,
    pub group_id: String,
    pub status_label_id: Option<String>,
    pub people: Vec<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub color: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "VisualReport")]
pub(crate) struct GqlVisualReport {
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub view_revision: i32,
    pub saved_view: GqlSavedView,
    pub board_revision: i32,
    pub matched_items: i32,
    pub lanes: Vec<GqlKanbanLane>,
    pub cards: Vec<GqlVisualItem>,
    pub people_column_id: Option<Uuid>,
    pub people_column_name: Option<String>,
    pub issues: Vec<String>,
    pub today: String,
    pub time_zone: String,
    pub week_start: GqlUserWeekStart,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "TableWeekStart")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlUserWeekStart {
    #[graphql(name = "monday")]
    Monday,
    #[graphql(name = "sunday")]
    Sunday,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "DropdownOption")]
pub(crate) struct GqlDropdownOption {
    #[serde(default)]
    pub is_done: bool,
    #[serde(default = "active_resource")]
    pub state: GqlResourceState,
    pub id: String,
    pub name: String,
    pub color: String,
    pub position: i32,
    pub archived: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "TableDateFormat")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlUserDateFormat {
    #[graphql(name = "day_first")]
    DayFirst,
    #[graphql(name = "month_first")]
    MonthFirst,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "TableTimeFormat")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlUserTimeFormat {
    #[graphql(name = "twelve_hour")]
    TwelveHour,
    #[graphql(name = "twenty_four_hour")]
    TwentyFourHour,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "UserPresentation")]
pub(crate) struct GqlUserPresentation {
    pub revision: i32,
    pub date_format: GqlUserDateFormat,
    pub time_format: GqlUserTimeFormat,
    #[serde(default)]
    pub calendar_today: Option<String>,
    #[serde(default)]
    pub calendar_week_start: Option<GqlUserWeekStart>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ButtonColumnSettings")]
pub(crate) struct GqlButtonColumnSettings {
    pub text: String,
    pub color: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutoNumberSettings")]
pub(crate) struct GqlAutoNumberSettings {
    pub across_board: bool,
    pub descending: bool,
    pub prefix: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ProgressTrackingSettings")]
pub(crate) struct GqlProgressTrackingSettings {
    pub sources: Vec<GqlProgressWeight>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ProgressWeight")]
pub(crate) struct GqlProgressWeight {
    #[serde(default)]
    pub percent: f64,
    pub column_id: String,
    pub basis_points: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "StatusCompletionLabel")]
pub(crate) struct GqlStatusCompletionLabel {
    pub key: String,
    pub label: String,
    pub is_done: bool,
    /// 0 active, 1 archived, 2 deleted.
    #[serde(default)]
    pub state: i32,
}

#[derive(Clone, Copy, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "FormulaScope")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlFormulaScope {
    #[graphql(name = "all_items")]
    AllItems,
    #[graphql(name = "parent_items")]
    ParentItems,
    #[graphql(name = "subitems")]
    Subitems,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "FormulaSettings")]
pub(crate) struct GqlFormulaSettings {
    pub expression: String,
    pub scope: GqlFormulaScope,
}

#[derive(Clone, Copy, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "ExtractionMode")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlExtractionMode {
    #[graphql(name = "NAMED_FIELD")]
    NamedField,
    #[graphql(name = "EMAIL")]
    Email,
    #[graphql(name = "PHONE")]
    Phone,
    #[graphql(name = "URL")]
    Url,
    #[graphql(name = "NUMBER")]
    Number,
    #[graphql(name = "DATE")]
    Date,
    #[graphql(name = "AI")]
    Ai,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ColumnExtraction")]
pub(crate) struct GqlExtractionSettings {
    pub source_column_id: Uuid,
    pub mode: GqlExtractionMode,
    pub instructions: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ExtractionAvailability")]
pub(crate) struct GqlExtractionAvailability {
    pub ai_configured: bool,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ExtractionResult")]
pub(crate) struct GqlExtractionResult {
    pub text: String,
    pub found: bool,
    pub item_revision: i32,
    pub column_revision: i32,
    pub source_name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "MirrorNumbers")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlMirrorNumbers {
    #[graphql(name = "sum")]
    Sum,
    #[graphql(name = "average")]
    Average,
    #[graphql(name = "minimum")]
    Minimum,
    #[graphql(name = "maximum")]
    Maximum,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MirrorTarget")]
pub(crate) struct GqlMirrorTarget {
    pub board_id: Uuid,
    pub column_id: Uuid,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MirrorSettings")]
pub(crate) struct GqlMirrorSettings {
    pub connection_column_id: Uuid,
    pub targets: Vec<GqlMirrorTarget>,
    pub numbers: GqlMirrorNumbers,
    pub done_only: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MirrorBoardChoice")]
pub(crate) struct GqlMirrorBoardChoice {
    pub id: Uuid,
    pub name: String,
    pub columns: Vec<GqlMirrorColumnChoice>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MirrorColumnChoice")]
pub(crate) struct GqlMirrorColumnChoice {
    pub id: Uuid,
    pub name: String,
    pub kind: GqlColumnKind,
}

/// One typed payload from the shared `CellValue` union.
#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "TextCellValue")]
pub(crate) struct GqlTextCellValue {
    pub text: String,
    pub audit: Option<GqlItemAuditStamp>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ItemAuditStamp")]
pub(crate) struct GqlItemAuditStamp {
    #[serde(default)]
    pub actor: String,
    pub actor_id: Option<Uuid>,
    pub actor_name: String,
    pub at: String,
    pub local_date: String,
    pub local_time: String,
}

impl GqlItemAuditStamp {
    pub(crate) fn legacy_text(&self) -> String {
        if self.local_date.is_empty() {
            self.actor_name.clone()
        } else {
            format!(
                "{} · {} {}",
                self.actor_name, self.local_date, self.local_time
            )
        }
    }
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "FilesCellValue")]
pub(crate) struct GqlFilesCellValue {
    pub count: i32,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "ProgressTrackingCellValue")]
pub(crate) struct GqlProgressTrackingCellValue {
    pub basis_points: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "FormulaCellValue")]
pub(crate) struct GqlFormulaCellValue {
    pub number_text: Option<String>,
    pub error: Option<String>,
    pub applicable: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MirrorCellValue")]
pub(crate) struct GqlMirrorCellValue {
    pub kind: Option<GqlColumnKind>,
    pub values: Vec<GqlMirroredValue>,
    pub number_result: Option<String>,
    pub done_only: bool,
    pub issue: Option<String>,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "TimeTrackingCellValue")]
pub(crate) struct GqlTimeTrackingCellValue {
    /// Decimal text carries the exact total beyond GraphQL Int's range.
    pub completed_seconds: String,
    pub running_since: Option<String>,
    pub running_id: Option<Uuid>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "TrackedSession")]
pub(crate) struct GqlTrackedSession {
    pub id: Uuid,
    pub actor_id: Uuid,
    pub actor_name: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub revision: i32,
    pub edited: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "TrackedHistory")]
pub(crate) struct GqlTrackedHistory {
    pub sessions: Vec<GqlTrackedSession>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "MirroredValue")]
pub(crate) struct GqlMirroredValue {
    pub item_id: Uuid,
    pub board_id: Uuid,
    pub item_name: String,
    pub column_id: Uuid,
    pub text: Option<String>,
    pub color: Option<String>,
    pub done: bool,
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "CheckboxCellValue")]
pub(crate) struct GqlCheckboxCellValue {
    pub checked: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "DateCellValue")]
pub(crate) struct GqlDateCellValue {
    pub date: String,
    pub time: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "LinkCellValue")]
pub(crate) struct GqlLinkCellValue {
    pub url: String,
    pub label: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "EmailCellValue")]
pub(crate) struct GqlEmailCellValue {
    pub address: String,
    pub label: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "PhoneCellValue")]
pub(crate) struct GqlPhoneCellValue {
    pub number: String,
    pub country: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "CountryCellValue")]
pub(crate) struct GqlCountryCellValue {
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "LocationCellValue")]
pub(crate) struct GqlLocationCellValue {
    pub address: String,
    pub latitude: String,
    pub longitude: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "TimelineCellValue")]
pub(crate) struct GqlTimelineCellValue {
    pub start: String,
    pub end: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "DocCellValue")]
pub(crate) struct GqlDocCellValue {
    pub title: String,
    pub html: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "VoteCellValue")]
pub(crate) struct GqlVoteCellValue {
    pub voters: Vec<String>,
    pub checked: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "PeopleCellValue")]
pub(crate) struct GqlPeopleCellValue {
    pub people: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "DropdownCellValue")]
pub(crate) struct GqlDropdownCellValue {
    pub label_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "TagsCellValue")]
pub(crate) struct GqlTagsCellValue {
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, GraphQLUnion)]
#[graphql(name = "CellPayload")]
pub(crate) enum GqlCellPayload {
    Text(GqlTextCellValue),
    Files(GqlFilesCellValue),
    ProgressTracking(GqlProgressTrackingCellValue),
    Formula(GqlFormulaCellValue),
    Mirror(GqlMirrorCellValue),
    TimeTracking(GqlTimeTrackingCellValue),
    Checkbox(GqlCheckboxCellValue),
    Date(GqlDateCellValue),
    Link(GqlLinkCellValue),
    Email(GqlEmailCellValue),
    Phone(GqlPhoneCellValue),
    Country(GqlCountryCellValue),
    Location(GqlLocationCellValue),
    Timeline(GqlTimelineCellValue),
    Doc(GqlDocCellValue),
    Vote(GqlVoteCellValue),
    People(GqlPeopleCellValue),
    Dropdown(GqlDropdownCellValue),
    Tags(GqlTagsCellValue),
    ConnectBoards(GqlConnectionCell),
}

#[derive(Clone, Debug, GraphQLObject)]
#[graphql(name = "CellValue")]
pub(crate) struct GqlCellValue {
    pub kind: GqlColumnKind,
    pub value: Option<GqlCellPayload>,
}

impl<'de> Deserialize<'de> for GqlCellValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            kind: GqlColumnKind,
            #[serde(default)]
            value: Option<Value>,
        }
        let wire = Wire::deserialize(deserializer)?;
        let value = match wire.value {
            None | Some(Value::Null) => None,
            Some(value) => Some(payload(wire.kind.clone(), value).map_err(de::Error::custom)?),
        };
        Ok(Self {
            kind: wire.kind,
            value,
        })
    }
}

fn payload(kind: GqlColumnKind, value: Value) -> Result<GqlCellPayload, String> {
    fn text(value: Value) -> Result<GqlTextCellValue, String> {
        value
            .as_str()
            .map(|text| GqlTextCellValue {
                text: text.to_owned(),
                audit: None,
            })
            .ok_or_else(|| "text cell value".into())
    }
    fn read<T: DeserializeOwned>(value: Value, name: &str) -> Result<T, String> {
        serde_json::from_value(value).map_err(|_| format!("{name} cell value"))
    }
    Ok(match kind {
        GqlColumnKind::Text
        | GqlColumnKind::LongText
        | GqlColumnKind::ExtractInfo
        | GqlColumnKind::Status
        | GqlColumnKind::Number
        | GqlColumnKind::Rating
        | GqlColumnKind::ColorPicker
        | GqlColumnKind::Hour
        | GqlColumnKind::Week
        | GqlColumnKind::WorldClock
        | GqlColumnKind::ItemId
        | GqlColumnKind::AutoNumber
        | GqlColumnKind::Button => GqlCellPayload::Text(text(value)?),
        GqlColumnKind::CreationLog | GqlColumnKind::LastUpdated => {
            let audit: GqlItemAuditStamp = read(value, "audit")?;
            GqlCellPayload::Text(GqlTextCellValue {
                text: audit.legacy_text(),
                audit: Some(audit),
            })
        }
        GqlColumnKind::Files => GqlCellPayload::Files(GqlFilesCellValue {
            count: value
                .as_u64()
                .map(|count| i32::try_from(count).unwrap_or(i32::MAX))
                .ok_or_else(|| "files cell value".to_owned())?,
        }),
        GqlColumnKind::ProgressTracking => {
            GqlCellPayload::ProgressTracking(GqlProgressTrackingCellValue {
                basis_points: value
                    .as_i64()
                    .filter(|points| (0..=10_000).contains(points))
                    .map(|points| points as i32)
                    .ok_or_else(|| "progress tracking cell value".to_owned())?,
            })
        }
        GqlColumnKind::Formula => GqlCellPayload::Formula(read(value, "formula")?),
        GqlColumnKind::Mirror => GqlCellPayload::Mirror(read(value, "mirror")?),
        GqlColumnKind::TimeTracking => {
            let tracked: boardcraft_api::TimeTrackingValue = read(value, "time tracking")?;
            GqlCellPayload::TimeTracking(GqlTimeTrackingCellValue {
                completed_seconds: tracked.completed_seconds.to_string(),
                running_since: tracked.running_since,
                running_id: tracked.running_id,
            })
        }
        GqlColumnKind::Checkbox => GqlCellPayload::Checkbox(GqlCheckboxCellValue {
            checked: value
                .as_bool()
                .ok_or_else(|| "checkbox cell value".to_owned())?,
        }),
        GqlColumnKind::Date => GqlCellPayload::Date(read(value, "date")?),
        GqlColumnKind::Link => GqlCellPayload::Link(read(value, "link")?),
        GqlColumnKind::Email => GqlCellPayload::Email(read(value, "email")?),
        GqlColumnKind::Phone => GqlCellPayload::Phone(read(value, "phone")?),
        GqlColumnKind::Country => GqlCellPayload::Country(read(value, "country")?),
        GqlColumnKind::Location => GqlCellPayload::Location(read(value, "location")?),
        GqlColumnKind::Timeline => GqlCellPayload::Timeline(read(value, "timeline")?),
        GqlColumnKind::Doc => GqlCellPayload::Doc(read(value, "doc")?),
        GqlColumnKind::Vote => GqlCellPayload::Vote(read(value, "vote")?),
        GqlColumnKind::People => GqlCellPayload::People(read(value, "people")?),
        GqlColumnKind::Dropdown => GqlCellPayload::Dropdown(read(value, "dropdown")?),
        GqlColumnKind::Tags => GqlCellPayload::Tags(read(value, "tags")?),
        GqlColumnKind::ConnectBoards | GqlColumnKind::Dependency => {
            GqlCellPayload::ConnectBoards(read(value, "connection")?)
        }
    })
}

fn active_resource() -> GqlResourceState {
    GqlResourceState::Active
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "BoardColumn")]
pub(crate) struct GqlBoardColumn {
    #[serde(default)]
    pub board_id: Option<Uuid>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mirror_settings: Option<GqlMirrorSettings>,
    #[serde(default)]
    pub connected_board_ids: Vec<Uuid>,
    #[serde(default)]
    pub allow_multiple_connections: bool,
    #[serde(default)]
    pub formula_expression: Option<String>,
    #[serde(default)]
    pub formula_item_scope: Option<GqlFormulaScope>,
    #[serde(default)]
    pub is_system: bool,
    #[serde(default)]
    pub default_label_id: Option<String>,
    #[serde(default = "active_resource")]
    pub state: GqlResourceState,
    #[serde(default)]
    pub legacy_field: Option<String>,
    #[serde(default)]
    pub is_imported_connection: bool,
    pub id: Uuid,
    pub title: String,
    pub kind: GqlColumnKind,
    pub position: i32,
    pub width: i32,
    pub revision: i32,
    #[serde(default)]
    pub labels: Vec<GqlDropdownOption>,
    #[serde(default)]
    pub connection_config: Option<GqlConnectionConfig>,
    #[serde(default)]
    pub connected_boards: Vec<GqlConnectionBoardChoice>,
    #[serde(default)]
    pub button: Option<GqlButtonColumnSettings>,
    #[serde(default)]
    pub auto_number: Option<GqlAutoNumberSettings>,
    #[serde(default)]
    pub progress_tracking: Option<GqlProgressTrackingSettings>,
    #[serde(default)]
    pub status_completion: Vec<GqlStatusCompletionLabel>,
    #[serde(default)]
    pub formula: Option<GqlFormulaSettings>,
    #[serde(default)]
    pub mirror: Option<GqlMirrorSettings>,
    #[serde(default)]
    pub extraction: Option<GqlExtractionSettings>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "TypedCell")]
pub(crate) struct GqlTypedCell {
    pub column_id: Uuid,
    pub item_id: Uuid,
    pub revision: i32,
    pub value: GqlCellValue,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ColumnTable")]
pub(crate) struct GqlColumnTable {
    pub actor_id: Uuid,
    pub user_presentation: GqlUserPresentation,
    pub board_revision: i32,
    pub can_manage: bool,
    pub columns: Vec<GqlBoardColumn>,
    pub hidden_columns: Vec<GqlBoardColumn>,
    pub cells: Vec<GqlTypedCell>,
}

#[derive(GraphQLObject)]
#[graphql(name = "MainTableWindow")]
pub(crate) struct GqlMainTableWindow {
    pub total_matches: Option<i32>,
    pub view_issues: Vec<String>,
    pub offset: i32,
    pub board_revision: i32,
    pub view_revision: i32,
    pub search_revision: Option<Uuid>,
    pub items: Vec<GqlSavedItem>,
    pub columns: GqlColumnTable,
    pub status: Option<GqlStatusTable>,
}

#[derive(GraphQLObject)]
#[graphql(name = "GroupSelection")]
pub(crate) struct GqlGroupSelection {
    pub group_id: String,
    pub board_revision: i32,
    pub view_revision: i32,
    pub search_revision: Option<Uuid>,
    pub items: Vec<GqlSavedItem>,
}

#[derive(GraphQLObject)]
#[graphql(name = "RangeSelection")]
pub(crate) struct GqlRangeSelection {
    pub anchor_id: Uuid,
    pub target_id: Uuid,
    pub board_revision: i32,
    pub view_revision: i32,
    pub search_revision: Option<Uuid>,
    pub items: Vec<GqlSavedItem>,
    pub groups: Vec<GqlRangeSelectionGroup>,
}

#[derive(GraphQLObject)]
#[graphql(name = "RangeSelectionGroup")]
pub(crate) struct GqlRangeSelectionGroup {
    pub group_id: String,
    pub item_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "StatusChoice")]
pub(crate) struct GqlStatusChoice {
    pub key: String,
    pub label: String,
    pub color: String,
    /// 0 active, 1 archived, 2 deleted.
    #[serde(default)]
    pub state: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "StatusCell")]
pub(crate) struct GqlStatusCell {
    pub item_id: Uuid,
    pub revision: i32,
    pub value: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "StatusTable")]
pub(crate) struct GqlStatusTable {
    pub column_id: Uuid,
    pub title: String,
    pub choices: Vec<GqlStatusChoice>,
    pub cells: Vec<GqlStatusCell>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "StatusLabels")]
pub(crate) struct GqlStatusLabels {
    pub actor_id: Uuid,
    pub column_id: Uuid,
    pub choices: Vec<GqlStatusChoice>,
    pub can_edit: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "StatusDefaultLabel")]
pub(crate) struct GqlStatusDefaultLabel {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "StatusDefaults")]
pub(crate) struct GqlStatusDefaults {
    pub revision: i32,
    pub labels: Vec<GqlStatusDefaultLabel>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ConnectionConfig")]
pub(crate) struct GqlConnectionConfig {
    pub board_ids: Vec<Uuid>,
    pub allow_multiple: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ConnectionBoardChoice")]
pub(crate) struct GqlConnectionBoardChoice {
    pub id: Uuid,
    pub name: String,
    pub workspace_name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ConnectionBoardPage")]
pub(crate) struct GqlConnectionBoardPage {
    pub items: Vec<GqlConnectionBoardChoice>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ConnectionItemChoice")]
pub(crate) struct GqlConnectionItemChoice {
    pub id: Uuid,
    pub board_id: Uuid,
    pub name: String,
    pub board_name: String,
    pub group_id: String,
    pub group_name: String,
    pub group_color: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ConnectionItemPage")]
pub(crate) struct GqlConnectionItemPage {
    pub items: Vec<GqlConnectionItemChoice>,
    pub has_more: bool,
    pub offset: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ConnectionLink")]
pub(crate) struct GqlConnectionLink {
    pub item_id: Uuid,
    pub board_id: Uuid,
    pub item_name: String,
    pub available: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ConnectionCell")]
pub(crate) struct GqlConnectionCell {
    pub item_revision: i32,
    pub column_revision: i32,
    pub links: Vec<GqlConnectionLink>,
    pub total_count: i32,
    pub has_more: bool,
    pub original_text: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "TeamName")]
pub(crate) struct GqlTeamName {
    pub id: Uuid,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ConnectionPreview")]
pub(crate) struct GqlConnectionPreview {
    #[serde(default, rename = "extensions", deserialize_with = "plugin_ui_json")]
    pub plugin_ui_json: Option<String>,
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub board_name: String,
    pub item_name: String,
    pub group_id: String,
    pub group_name: String,
    pub group_color: String,
    #[serde(default)]
    pub can_edit: bool,
    #[serde(default)]
    pub can_approve: bool,
    pub columns: GqlColumnTable,
    pub status_labels: Vec<GqlStatusLabels>,
    pub people: Vec<GqlDirectoryUser>,
    #[serde(default)]
    pub team_names: Vec<GqlTeamName>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "FileEntry")]
pub(crate) struct GqlFileEntry {
    pub id: Uuid,
    pub name: String,
    pub size: i32,
    pub content_type: String,
    pub owner_id: Uuid,
    pub created_at: String,
    pub post_id: Option<Uuid>,
    pub can_remove: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "FilePage")]
pub(crate) struct GqlFilePage {
    pub board_id: Uuid,
    pub column_id: Option<Uuid>,
    pub item_id: Uuid,
    pub item_revision: i32,
    pub column_revision: Option<i32>,
    pub total_count: i32,
    pub files: Vec<GqlFileEntry>,
    pub has_more: bool,
    pub offset: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "AutomationTriggerKind")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlAutomationTriggerKind {
    #[graphql(name = "item_created")]
    ItemCreated,
    #[graphql(name = "button_clicked")]
    ButtonClicked,
    #[graphql(name = "column_changed")]
    ColumnChanged,
    #[graphql(name = "person_assigned")]
    PersonAssigned,
    #[graphql(name = "person_mentioned")]
    PersonMentioned,
    #[graphql(name = "update_posted")]
    UpdatePosted,
    #[graphql(name = "reply_posted")]
    ReplyPosted,
    #[graphql(name = "reaction_added")]
    ReactionAdded,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "AutomationConditionOperator")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlAutomationConditionOperator {
    #[graphql(name = "is")]
    Is,
    #[graphql(name = "is_not")]
    IsNot,
    #[graphql(name = "is_empty")]
    IsEmpty,
    #[graphql(name = "is_not_empty")]
    IsNotEmpty,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "AutomationActionKind")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlAutomationActionKind {
    #[graphql(name = "assign_people")]
    AssignPeople,
    #[graphql(name = "assign_creator")]
    AssignCreator,
    #[graphql(name = "set_date")]
    SetDate,
    #[graphql(name = "push_date")]
    PushDate,
    #[graphql(name = "move_to_group")]
    MoveToGroup,
    #[graphql(name = "change_status")]
    ChangeStatus,
    #[graphql(name = "notify")]
    Notify,
    #[graphql(name = "replace_people")]
    ReplacePeople,
    #[graphql(name = "clear_people")]
    ClearPeople,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "AutomationRecipient")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlAutomationRecipient {
    #[graphql(name = "people")]
    People,
    #[graphql(name = "assigned")]
    Assigned,
    #[graphql(name = "creator")]
    Creator,
    #[graphql(name = "trigger_people")]
    TriggerPeople,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "AutomationDateBasis")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlAutomationDateBasis {
    #[graphql(name = "today")]
    Today,
    #[graphql(name = "item_creation")]
    ItemCreation,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "AutomationConditionMode")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlAutomationConditionMode {
    #[graphql(name = "all")]
    All,
    #[graphql(name = "any")]
    Any,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationTrigger")]
pub(crate) struct GqlAutomationTrigger {
    pub kind: GqlAutomationTriggerKind,
    pub column_id: Option<String>,
    pub value: Option<String>,
    pub previous_value: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationCondition")]
pub(crate) struct GqlAutomationCondition {
    pub column_id: String,
    pub operator: GqlAutomationConditionOperator,
    pub value: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationAction")]
pub(crate) struct GqlAutomationAction {
    pub kind: GqlAutomationActionKind,
    pub column_id: Option<String>,
    pub value: Option<String>,
    pub person_ids: Vec<String>,
    pub days: i32,
    pub recipient: Option<GqlAutomationRecipient>,
    pub title: Option<String>,
    pub message: Option<String>,
    pub date_basis: Option<GqlAutomationDateBasis>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationActionGroup")]
pub(crate) struct GqlAutomationActionGroup {
    pub conditions: Vec<GqlAutomationCondition>,
    pub actions: Vec<GqlAutomationAction>,
    pub mode: GqlAutomationConditionMode,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationDefinition")]
pub(crate) struct GqlAutomationDefinition {
    pub trigger: GqlAutomationTrigger,
    pub conditions: Vec<GqlAutomationCondition>,
    pub actions: Vec<GqlAutomationAction>,
    pub conditions_mode: GqlAutomationConditionMode,
    pub action_groups: Vec<GqlAutomationActionGroup>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationChoice")]
pub(crate) struct GqlAutomationChoice {
    pub value: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationColumn")]
pub(crate) struct GqlAutomationColumn {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub choices: Vec<GqlAutomationChoice>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationPerson")]
pub(crate) struct GqlAutomationPerson {
    pub id: String,
    pub name: String,
    pub can_assign: bool,
    pub can_mention: bool,
    pub team: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationItem")]
pub(crate) struct GqlAutomationItem {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationExtension")]
pub(crate) struct GqlAutomationExtension {
    pub plugin_id: String,
    pub name: String,
    pub trigger: Option<GqlAutomationTrigger>,
    pub condition: Option<GqlAutomationCondition>,
    pub action: Option<GqlAutomationAction>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationCatalog")]
pub(crate) struct GqlAutomationCatalog {
    pub automations: Vec<GqlAutomationExtension>,
    pub board_name: String,
    pub columns: Vec<GqlAutomationColumn>,
    pub triggers: Vec<GqlAutomationTriggerKind>,
    pub actions: Vec<GqlAutomationActionKind>,
    pub maximum_conditions: i32,
    pub maximum_actions: i32,
    pub maximum_rules: i32,
    pub people: Vec<GqlAutomationPerson>,
    pub items: Vec<GqlAutomationItem>,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "RuleDisposition")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlRuleDisposition {
    #[graphql(name = "ready")]
    Ready,
    #[graphql(name = "review_required")]
    ReviewRequired,
    #[graphql(name = "obsolete")]
    Obsolete,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationRule")]
pub(crate) struct GqlAutomationRule {
    pub id: String,
    pub name: String,
    pub trigger: String,
    pub conditions: Vec<String>,
    pub actions: Vec<String>,
    pub enabled: bool,
    pub revision: i32,
    pub disposition: GqlRuleDisposition,
    pub dependency_issue: Option<String>,
    pub product_column_id: Option<String>,
    pub assignee_ids: Vec<String>,
    pub source_recipes: Vec<String>,
    pub evidence: Vec<String>,
    pub decision: String,
    pub canonical_rule_id: Option<String>,
    pub definition: Option<GqlAutomationDefinition>,
    pub position: i32,
    pub archived: bool,
    pub created_by: String,
    pub created_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLEnum)]
#[graphql(name = "AutomationOutcome")]
#[serde(rename_all = "snake_case")]
pub(crate) enum GqlAutomationOutcome {
    #[graphql(name = "succeeded")]
    Succeeded,
    #[graphql(name = "skipped_disabled")]
    SkippedDisabled,
    #[graphql(name = "condition_not_met")]
    ConditionNotMet,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationRun")]
pub(crate) struct GqlAutomationRun {
    pub id: String,
    pub idempotency_key: String,
    pub rule_id: String,
    pub rule_name: String,
    pub rule_revision: i32,
    pub item_id: String,
    pub item_revision: i32,
    pub actor_id: String,
    pub outcome: GqlAutomationOutcome,
    pub trigger_snapshot: String,
    pub action_snapshot: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "AutomationHistory")]
pub(crate) struct GqlAutomationHistory {
    pub runs: Vec<GqlAutomationRun>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "InboxNotification")]
pub(crate) struct GqlInboxNotification {
    pub id: Uuid,
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub automation_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub message: String,
    #[serde(default)]
    pub sender_name: String,
    #[serde(default)]
    pub push_eligible: bool,
    pub dont_miss_root: Option<Uuid>,
    #[serde(default)]
    pub excerpt: Option<String>,
    pub board_name: String,
    pub item_name: String,
    pub automation_name: Option<String>,
    pub created_at: String,
    pub created_at_iso: String,
    pub read_at: Option<String>,
    pub seen_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "NotificationInbox")]
pub(crate) struct GqlNotificationInbox {
    pub unread: i32,
    #[serde(default)]
    pub has_more: bool,
    pub notifications: Vec<GqlInboxNotification>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ArchivedItem")]
pub(crate) struct GqlArchivedItem {
    pub id: Uuid,
    pub title: String,
    pub group_name: String,
    pub revision: i32,
    pub state: i32,
    pub effective_state: i32,
    pub restorable: bool,
    pub group_active: bool,
    #[serde(default)]
    pub parent_name: Option<String>,
    #[serde(default)]
    pub restore_block_reason: Option<String>,
    #[serde(default)]
    pub source_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ArchivedGroup")]
pub(crate) struct GqlArchivedGroup {
    pub id: String,
    pub name: String,
    pub revision: i32,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "RecoveryColumn")]
pub(crate) struct GqlRecoveryColumn {
    pub id: Uuid,
    pub title: String,
    pub kind: String,
    /// 1 = archived/hidden, 2 = deleted.
    pub state: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ArchiveRead")]
pub(crate) struct GqlArchiveRead {
    pub board_revision: i32,
    pub can_manage: bool,
    pub total: i32,
    pub has_more: bool,
    pub items: Vec<GqlArchivedItem>,
    pub groups: Vec<GqlArchivedGroup>,
    pub next_group_offset: Option<i32>,
    #[serde(default)]
    pub item_offset: i32,
    #[serde(default)]
    pub columns: Vec<GqlRecoveryColumn>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ActivityEntry")]
pub(crate) struct GqlActivityEntry {
    pub id: Uuid,
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub actor_id: Uuid,
    pub actor_name: String,
    pub occurred_at: String,
    pub field: String,
    pub before: String,
    pub after: String,
    pub revision: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "CapturedActivityEntry")]
pub(crate) struct GqlCapturedActivityEntry {
    pub id: String,
    pub actor_name: String,
    pub occurred_at: Option<String>,
    pub local_date: Option<String>,
    pub local_time: Option<String>,
    pub description: String,
    pub column_name: String,
    pub previous_value: String,
    pub current_value: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "CapturedActivityPage")]
pub(crate) struct GqlCapturedActivityPage {
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub offset: i32,
    pub search: String,
    pub entries: Vec<GqlCapturedActivityEntry>,
    pub has_more: bool,
    pub total_count: i32,
    pub captured_at: Option<String>,
    pub notice: String,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "DirectoryUser")]
pub(crate) struct GqlDirectoryUser {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: String,
    pub active: bool,
    pub teams: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "GroupReceipt")]
pub(crate) struct GqlGroupReceipt {
    pub board_id: Uuid,
    pub group_id: String,
    pub board_revision: Option<i32>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "FoldReceipt")]
pub(crate) struct GqlFoldReceipt {
    pub board_id: Uuid,
    pub view_revision: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "GroupOrderReceipt")]
pub(crate) struct GqlGroupOrderReceipt {
    pub board_id: Uuid,
    pub board_revision: i32,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "LifecycleReceipt")]
pub(crate) struct GqlLifecycleReceipt {
    pub operation_id: Uuid,
    pub item_id: Uuid,
    pub board_id: Uuid,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "SelectionReceipt")]
pub(crate) struct GqlSelectionReceipt {
    pub board_id: Uuid,
    pub operation_id: Uuid,
    pub affected_ids: Vec<Uuid>,
    pub destination_board_id: Option<Uuid>,
}

#[derive(Clone, Debug, Deserialize, GraphQLObject)]
#[graphql(name = "ReorderReceipt")]
pub(crate) struct GqlReorderReceipt {
    pub operation_id: Uuid,
    pub item_id: Uuid,
    pub board_id: Uuid,
}

#[derive(GraphQLObject)]
#[graphql(name = "WorkspaceChatChannel")]
pub(super) struct ChatChannel {
    pub workspace_id: Uuid,
    pub name: String,
    pub can_send: bool,
    pub latest_message_text: Option<String>,
    pub latest_message_at: Option<String>,
}
#[derive(GraphQLObject)]
#[graphql(name = "WorkspaceChatMessage")]
pub(super) struct ChatMessage {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub sequence: i32,
    pub author_id: String,
    pub author_name: String,
    pub text: String,
    pub created_at: String,
    pub deleted_at: Option<String>,
    pub can_delete: bool,
}
#[derive(GraphQLObject)]
#[graphql(name = "WorkspaceChatPage")]
pub(super) struct ChatPage {
    pub channels: Vec<ChatChannel>,
    pub has_more: bool,
    pub next_skip: Option<i32>,
}
#[derive(GraphQLObject)]
#[graphql(name = "WorkspaceChatDetail")]
pub(super) struct ChatDetail {
    pub channel: ChatChannel,
    pub messages: Vec<ChatMessage>,
    pub has_more: bool,
    pub next_before_sequence: Option<i32>,
}
#[derive(GraphQLInputObject)]
#[graphql(name = "SendWorkspaceChatMessageInput")]
pub(super) struct ChatSend {
    pub workspace_id: Uuid,
    pub client_message_id: Uuid,
    pub text: String,
}

#[derive(GraphQLObject)]
pub(super) struct PostReader {
    pub person_id: Uuid,
    pub display_name: String,
    pub seen_at: String,
}
#[derive(GraphQLObject)]
pub(super) struct PostSeenPage {
    pub count: i32,
    pub readers: Vec<PostReader>,
    pub has_more: bool,
}

#[derive(GraphQLObject)]
pub(crate) struct ItemSelectionSummary {
    pub id: Uuid,
    pub board_id: Uuid,
    pub group_id: String,
    pub parent_item_id: Option<Uuid>,
    pub name: String,
    pub revision: i32,
    pub state: GqlResourceState,
}

#[derive(GraphQLObject)]
pub(crate) struct SubitemPage {
    pub items: Vec<GqlWorkItem>,
    pub has_more: bool,
}

#[derive(GraphQLObject)]
pub(crate) struct GroupItemPage {
    pub board_id: Uuid,
    pub group_id: String,
    pub offset: i32,
    pub items: Vec<GqlWorkItem>,
    pub has_more: bool,
    pub total_count: i32,
    pub view_issues: Vec<String>,
}
