use crate::{BoardId, ItemId};
use postgres::GenericClient;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

mod email;
mod extraction;
pub use extraction::{
    EXTRACTION_NOT_CONFIGURED_MESSAGE, ExtractionError, ExtractionMode, ExtractionResult,
    ExtractionSettings, run_extraction, save_extracted_value,
};
mod formula;
pub(crate) use formula::chart_values;
pub use formula::{FormulaScope, FormulaSettings, FormulaValue};
mod mirror;
pub use mirror::{
    MirrorColumnChoice, MirrorNumbers, MirrorSettings, MirrorTarget, MirrorValue, MirroredValue,
    hydrate_mirror_cells, read_mirror_column_choices, read_mirror_connection_boards,
};
mod time_tracking;
pub use time_tracking::{
    ChangeTimeSession, TimeSessionAction, TimeTrackingError, TimeTrackingValue, TrackedHistory,
    TrackedSession, change_time_session, read_time_tracking_history,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnState {
    Active,
    Hidden,
    Deleted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnKind {
    ConnectBoards,
    Dependency,
    Files,
    Text,
    LongText,
    ExtractInfo,
    ColorPicker,
    Link,
    Email,
    Phone,
    Hour,
    Country,
    Week,
    Location,
    Timeline,
    WorldClock,
    Doc,
    Vote,
    ItemId,
    CreationLog,
    LastUpdated,
    AutoNumber,
    ProgressTracking,
    Formula,
    Mirror,
    TimeTracking,
    Button,
    People,
    Dropdown,
    Tags,
    Number,
    Rating,
    Checkbox,
    Date,
    Status,
}

impl ColumnKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConnectBoards => "connect_boards",
            Self::Dependency => "dependency",
            Self::Files => "files",
            Self::Text => "text",
            Self::LongText => "long_text",
            Self::ExtractInfo => "extract_info",
            Self::ColorPicker => "color_picker",
            Self::Link => "link",
            Self::Email => "email",
            Self::Phone => "phone",
            Self::Hour => "hour",
            Self::Country => "country",
            Self::Week => "week",
            Self::Location => "location",
            Self::Timeline => "timeline",
            Self::WorldClock => "world_clock",
            Self::Doc => "doc",
            Self::Vote => "vote",
            Self::ItemId => "item_id",
            Self::CreationLog => "creation_log",
            Self::LastUpdated => "last_updated",
            Self::AutoNumber => "auto_number",
            Self::ProgressTracking => "progress_tracking",
            Self::Formula => "formula",
            Self::Mirror => "mirror",
            Self::TimeTracking => "time_tracking",
            Self::Button => "button",
            Self::People => "people",
            Self::Dropdown => "dropdown",
            Self::Tags => "tags",
            Self::Number => "number",
            Self::Rating => "rating",
            Self::Checkbox => "checkbox",
            Self::Date => "date",
            Self::Status => "status",
        }
    }

    pub(super) fn read(value: &str) -> Result<Self, ColumnError> {
        match value {
            "connect_boards" => Ok(Self::ConnectBoards),
            "dependency" => Ok(Self::Dependency),
            "files" => Ok(Self::Files),
            "text" => Ok(Self::Text),
            "long_text" => Ok(Self::LongText),
            "extract_info" => Ok(Self::ExtractInfo),
            "color_picker" => Ok(Self::ColorPicker),
            "link" => Ok(Self::Link),
            "email" => Ok(Self::Email),
            "phone" => Ok(Self::Phone),
            "hour" => Ok(Self::Hour),
            "country" => Ok(Self::Country),
            "week" => Ok(Self::Week),
            "location" => Ok(Self::Location),
            "timeline" => Ok(Self::Timeline),
            "world_clock" => Ok(Self::WorldClock),
            "doc" => Ok(Self::Doc),
            "vote" => Ok(Self::Vote),
            "item_id" => Ok(Self::ItemId),
            "creation_log" => Ok(Self::CreationLog),
            "last_updated" => Ok(Self::LastUpdated),
            "auto_number" => Ok(Self::AutoNumber),
            "progress_tracking" => Ok(Self::ProgressTracking),
            "formula" => Ok(Self::Formula),
            "mirror" => Ok(Self::Mirror),
            "time_tracking" => Ok(Self::TimeTracking),
            "button" => Ok(Self::Button),
            "people" => Ok(Self::People),
            "dropdown" => Ok(Self::Dropdown),
            "tags" => Ok(Self::Tags),
            "number" => Ok(Self::Number),
            "rating" => Ok(Self::Rating),
            "checkbox" => Ok(Self::Checkbox),
            "date" => Ok(Self::Date),
            "status" => Ok(Self::Status),
            _ => Err(ColumnError::Invalid),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CellValue {
    ConnectBoards(super::connections::ConnectionCell),
    Dependency(super::connections::ConnectionCell),
    Files(u64),
    Text(Option<String>),
    LongText(Option<String>),
    ExtractInfo(Option<String>),
    ColorPicker(Option<String>),
    Link(Option<LinkValue>),
    Email(Option<EmailValue>),
    Phone(Option<PhoneValue>),
    Hour(Option<String>),
    Country(Option<CountryValue>),
    Week(Option<String>),
    Location(Option<LocationValue>),
    Timeline(Option<TimelineValue>),
    WorldClock(Option<String>),
    Doc(Option<DocValue>),
    Vote(Option<VoteValue>),
    ItemId(String),
    CreationLog(ItemAuditStamp),
    LastUpdated(ItemAuditStamp),
    AutoNumber(String),
    ProgressTracking(u16),
    Formula(FormulaValue),
    Mirror(MirrorValue),
    TimeTracking(TimeTrackingValue),
    Button(String),
    People(Option<PeopleValue>),
    Dropdown(Option<DropdownValue>),
    Tags(Option<TagsValue>),
    Number(Option<String>),
    Rating(Option<String>),
    Checkbox(Option<bool>),
    Date(Option<DateValue>),
    Status(Option<String>),
}

impl CellValue {
    pub fn kind(&self) -> ColumnKind {
        match self {
            Self::ConnectBoards(_) => ColumnKind::ConnectBoards,
            Self::Dependency(_) => ColumnKind::Dependency,
            Self::Files(_) => ColumnKind::Files,
            Self::Text(_) => ColumnKind::Text,
            Self::LongText(_) => ColumnKind::LongText,
            Self::ExtractInfo(_) => ColumnKind::ExtractInfo,
            Self::ColorPicker(_) => ColumnKind::ColorPicker,
            Self::Link(_) => ColumnKind::Link,
            Self::Email(_) => ColumnKind::Email,
            Self::Phone(_) => ColumnKind::Phone,
            Self::Hour(_) => ColumnKind::Hour,
            Self::Country(_) => ColumnKind::Country,
            Self::Week(_) => ColumnKind::Week,
            Self::Location(_) => ColumnKind::Location,
            Self::Timeline(_) => ColumnKind::Timeline,
            Self::WorldClock(_) => ColumnKind::WorldClock,
            Self::Doc(_) => ColumnKind::Doc,
            Self::Vote(_) => ColumnKind::Vote,
            Self::ItemId(_) => ColumnKind::ItemId,
            Self::CreationLog(_) => ColumnKind::CreationLog,
            Self::LastUpdated(_) => ColumnKind::LastUpdated,
            Self::AutoNumber(_) => ColumnKind::AutoNumber,
            Self::ProgressTracking(_) => ColumnKind::ProgressTracking,
            Self::Formula(_) => ColumnKind::Formula,
            Self::Mirror(_) => ColumnKind::Mirror,
            Self::TimeTracking(_) => ColumnKind::TimeTracking,
            Self::Button(_) => ColumnKind::Button,
            Self::People(_) => ColumnKind::People,
            Self::Dropdown(_) => ColumnKind::Dropdown,
            Self::Tags(_) => ColumnKind::Tags,
            Self::Number(_) => ColumnKind::Number,
            Self::Rating(_) => ColumnKind::Rating,
            Self::Checkbox(_) => ColumnKind::Checkbox,
            Self::Date(_) => ColumnKind::Date,
            Self::Status(_) => ColumnKind::Status,
        }
    }

    pub fn content(&self) -> Option<&str> {
        match self {
            Self::ConnectBoards(value) | Self::Dependency(value) => {
                value.links.first().map(|link| link.item_name.as_str())
            }
            Self::Files(count) => (*count > 0).then_some("files"),
            Self::Text(value)
            | Self::LongText(value)
            | Self::ExtractInfo(value)
            | Self::ColorPicker(value)
            | Self::Hour(value)
            | Self::Number(value)
            | Self::Rating(value)
            | Self::Status(value) => value.as_deref(),
            Self::Checkbox(Some(true)) => Some("true"),
            Self::Checkbox(Some(false)) => Some("false"),
            Self::Checkbox(None) => None,
            Self::Date(value) => value.as_ref().map(|value| value.date.as_str()),
            Self::Link(value) => value.as_ref().map(LinkValue::url),
            Self::Email(value) => value.as_ref().map(EmailValue::address),
            Self::Phone(value) => value.as_ref().map(PhoneValue::number),
            Self::Country(value) => value.as_ref().map(CountryValue::code),
            Self::Week(value) => value.as_deref(),
            Self::Location(value) => value.as_ref().map(LocationValue::address),
            Self::Timeline(value) => value.as_ref().map(TimelineValue::start),
            Self::WorldClock(value) => value.as_deref(),
            Self::Doc(value) => value.as_ref().map(DocValue::title),
            Self::Vote(value) => value
                .as_ref()
                .and_then(|value| value.voters().first().map(String::as_str)),
            Self::ItemId(value) => Some(value),
            Self::CreationLog(value) | Self::LastUpdated(value) => Some(&value.at),
            Self::AutoNumber(value) => Some(value),
            Self::ProgressTracking(_) => None,
            Self::Formula(value) => value.number_text.as_deref(),
            Self::Mirror(_) | Self::TimeTracking(_) => None,
            Self::Button(value) => Some(value),
            Self::People(value) => value
                .as_ref()
                .and_then(|value| value.people().first().map(String::as_str)),
            Self::Dropdown(value) => value
                .as_ref()
                .and_then(|value| value.label_ids().first().map(String::as_str)),
            Self::Tags(value) => value
                .as_ref()
                .and_then(|value| value.tags().first().map(String::as_str)),
        }
    }
}

/// Exact destination and optional display text. Opening a URL never rewrites this pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkValue {
    url: String,
    label: Option<String>,
}

impl LinkValue {
    pub fn new(url: String, label: Option<String>) -> Self {
        Self { url, label }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
}

/// Exact email address and optional display text, tracked as separate properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailValue {
    address: String,
    label: Option<String>,
}

impl EmailValue {
    pub fn new(address: String, label: Option<String>) -> Self {
        Self { address, label }
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
}

/// Exact phone number and optional uppercase country, tracked as separate properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneValue {
    number: String,
    country: Option<String>,
}

impl PhoneValue {
    pub fn new(number: String, country: Option<String>) -> Self {
        Self { number, country }
    }

    pub fn number(&self) -> &str {
        &self.number
    }

    pub fn country(&self) -> Option<&str> {
        self.country.as_deref()
    }
}

/// Exact uppercase country code and required display name, tracked as separate properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountryValue {
    code: String,
    name: String,
}

impl CountryValue {
    pub fn new(code: String, name: String) -> Self {
        Self { code, name }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Exact address and latitude/longitude coordinate strings, tracked as separate properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocationValue {
    address: String,
    latitude: String,
    longitude: String,
}

impl LocationValue {
    pub fn new(address: String, latitude: String, longitude: String) -> Self {
        Self {
            address,
            latitude,
            longitude,
        }
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn latitude(&self) -> &str {
        &self.latitude
    }

    pub fn longitude(&self) -> &str {
        &self.longitude
    }
}

/// Optional civil start/end date pair; both present with end on or after start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimelineValue {
    start: String,
    end: String,
}

impl TimelineValue {
    pub fn new(start: String, end: String) -> Self {
        Self { start, end }
    }

    pub fn start(&self) -> &str {
        &self.start
    }

    pub fn end(&self) -> &str {
        &self.end
    }
}

/// Optional document title and HTML content; title up to 240 and content up to 100,000 UTF-16 units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocValue {
    title: String,
    html: String,
}

impl DocValue {
    pub fn new(title: String, html: String) -> Self {
        Self { title, html }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn html(&self) -> &str {
        &self.html
    }
}

/// Ordered voter ids; checked is projected per actor by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoteValue {
    voters: Vec<String>,
}

impl VoteValue {
    pub fn new(voters: Vec<String>) -> Self {
        Self { voters }
    }

    pub fn voters(&self) -> &[String] {
        &self.voters
    }
}

/// Ordered assigned member ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeopleValue {
    people: Vec<String>,
}

impl PeopleValue {
    pub fn new(people: Vec<String>) -> Self {
        Self { people }
    }

    pub fn people(&self) -> &[String] {
        &self.people
    }
}

/// Selected Dropdown option ids. The ids reference this column's options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropdownValue {
    label_ids: Vec<String>,
}

impl DropdownValue {
    pub fn new(label_ids: Vec<String>) -> Self {
        Self { label_ids }
    }

    pub fn label_ids(&self) -> &[String] {
        &self.label_ids
    }
}

/// Ordered freeform tag spellings, not configured option identities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagsValue {
    tags: Vec<String>,
}

impl TagsValue {
    pub fn new(tags: Vec<String>) -> Self {
        Self { tags }
    }

    pub fn tags(&self) -> &[String] {
        &self.tags
    }
}

/// One configured Dropdown option. Archived options stay readable but are not offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropdownOption {
    pub id: String,
    pub name: String,
    pub color: String,
    pub position: i64,
    pub archived: bool,
}

/// Brisbane civil date and optional whole-second clock. Date-only values have no zone.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DateValue {
    pub date: String,
    pub time: Option<String>,
}

impl DateValue {
    pub fn new(date: String, time: Option<String>) -> Self {
        Self { date, time }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UserDateFormat {
    #[default]
    DayFirst,
    MonthFirst,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UserTimeFormat {
    TwelveHour,
    #[default]
    TwentyFourHour,
}

/// Accepted personal settings format captions; they never reinterpret board dates or clocks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct UserPresentation {
    pub revision: i64,
    pub date_format: UserDateFormat,
    pub time_format: UserTimeFormat,
}

impl UserPresentation {
    pub fn new(revision: i64, date_format: UserDateFormat, time_format: UserTimeFormat) -> Self {
        Self {
            revision,
            date_format,
            time_format,
        }
    }
}

pub fn read_user_presentation(
    db: &mut impl GenericClient,
    actor: Uuid,
) -> Result<UserPresentation, ColumnError> {
    let Some(row) = db.query_opt(
        "SELECT revision,date_format,time_format FROM personal_users WHERE id=$1",
        &[&actor],
    )?
    else {
        return Ok(UserPresentation::default());
    };
    Ok(UserPresentation::new(
        i64::from(row.get::<_, i32>(0)),
        match row.get::<_, &str>(1) {
            "day_first" => UserDateFormat::DayFirst,
            "month_first" => UserDateFormat::MonthFirst,
            _ => return Err(ColumnError::Invalid),
        },
        match row.get::<_, &str>(2) {
            "twelve_hour" => UserTimeFormat::TwelveHour,
            "twenty_four_hour" => UserTimeFormat::TwentyFourHour,
            _ => return Err(ColumnError::Invalid),
        },
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardColumn {
    pub legacy_field: Option<String>,
    pub is_imported_connection: bool,
    pub id: Uuid,
    pub title: String,
    pub kind: ColumnKind,
    pub position: i64,
    pub width: i64,
    pub revision: i64,
    /// Configured options for Dropdown columns; empty for other kinds.
    pub labels: Vec<DropdownOption>,
    pub connection_config: Option<super::connections::ConnectionConfig>,
    pub button: Option<ButtonColumnSettings>,
    pub auto_number: Option<AutoNumberSettings>,
    pub progress_tracking: Option<ProgressTrackingSettings>,
    pub formula: Option<FormulaSettings>,
    pub mirror: Option<MirrorSettings>,
    pub extraction: Option<ExtractionSettings>,
    pub status_completion: Vec<StatusCompletionLabel>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusCompletionLabel {
    pub key: String,
    pub label: String,
    pub is_done: bool,
    /// 0 active, 1 archived, 2 deleted.
    pub state: i16,
}

/// One label supplied when a Status column is created or its labels are saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnLabelInput {
    pub id: String,
    pub name: String,
    pub color: String,
    pub position: i64,
    pub state: i16,
    pub is_done: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoNumberSettings {
    pub across_board: bool,
    pub descending: bool,
    pub prefix: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgressTrackingSettings {
    pub sources: Vec<ProgressWeight>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgressWeight {
    pub column_id: Uuid,
    pub basis_points: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemAuditStamp {
    pub actor_id: Option<Uuid>,
    pub actor_name: Option<String>,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ButtonColumnSettings {
    pub text: String,
    pub color: String,
}

impl ButtonColumnSettings {
    pub fn new(text: String, color: String) -> Self {
        Self { text, color }
    }
}

impl Default for ButtonColumnSettings {
    fn default() -> Self {
        Self::new("Click me".into(), "#0073ea".into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedCell {
    pub column_id: Uuid,
    pub item_id: Uuid,
    pub revision: i64,
    pub value: CellValue,
    stored_revision: Option<i64>,
    created: bool,
}

impl TypedCell {
    /// Whether this accepted write added the cell under the owning item lock.
    /// A read of an existing or absent cell is never a creation event.
    pub fn was_created(&self) -> bool {
        self.created
    }

    /// A scale-only decimal edit is accepted in memory even when the numeric
    /// property remains unchanged durably. A later cell write takes precedence.
    /// Ordinary reads and captured history continue to use the durable value.
    pub fn with_accepted_scale(mut self, accepted: &Self) -> Self {
        if self.column_id == accepted.column_id
            && self.item_id == accepted.item_id
            && self.revision >= accepted.revision
            && self
                .stored_revision
                .is_some_and(|revision| revision < accepted.revision)
            && matches!(
                (&self.value, &accepted.value),
                (CellValue::Number(Some(_)), CellValue::Number(Some(_)))
                    | (CellValue::Rating(Some(_)), CellValue::Rating(Some(_)))
            )
        {
            self.value = accepted.value.clone();
        }
        self
    }
}

pub struct ColumnTable {
    pub board_revision: i64,
    pub columns: Vec<BoardColumn>,
    /// Columns hidden for the whole board; their cells and history stay in place.
    pub hidden_columns: Vec<BoardColumn>,
    pub cells: Vec<TypedCell>,
}

pub struct CreateColumn {
    pub id: Uuid,
    pub board_revision: i64,
    pub column_revision: i64,
    pub title: String,
    pub kind: ColumnKind,
    pub position: i64,
    pub width: i64,
    pub button: Option<ButtonColumnSettings>,
    pub auto_number: Option<AutoNumberSettings>,
    pub progress_tracking: Option<ProgressTrackingSettings>,
    pub formula: Option<FormulaSettings>,
    pub mirror: Option<MirrorSettings>,
    pub extraction: Option<ExtractionSettings>,
    pub done_status_labels: Option<Vec<String>>,
    /// Labels for a new Status column. `None` uses the product defaults.
    pub labels: Option<Vec<ColumnLabelInput>>,
}

impl CreateColumn {
    pub fn with_button(mut self, button: ButtonColumnSettings) -> Self {
        self.button = Some(button);
        self
    }
}

#[derive(Debug)]
pub enum ColumnError {
    Missing,
    Invalid,
    ConnectionTextConfirmation,
    DependencyExists,
    Formula(String),
    Mirror(String),
    Extraction(&'static str),
    NumberFormat,
    NumberInexact,
    RatingRange,
    ColorHex,
    LinkFormat,
    EmailFormat,
    PhoneFormat,
    PhoneCountry,
    HourFormat,
    CountryFormat,
    WeekStart,
    LocationFormat,
    LocationCoordinate,
    TimelineRange,
    WorldClockZone,
    DocFormat,
    VoteVoters,
    PeopleVoters,
    DropdownOptions,
    TagsFormat,
    TextLimit,
    DateClock,
    DateRange,
    HistoryEncoding,
    Conflict,
    Database(postgres::Error),
}

impl From<postgres::Error> for ColumnError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

fn board_revision(db: &mut impl GenericClient, board: BoardId) -> Result<i64, ColumnError> {
    Ok(db
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR SHARE",
            &[&board.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?
        .get(0))
}

/// Definitions and cells use one schema. The read lock keeps schema writers out until commit.
pub fn read_columns(
    db: &mut impl GenericClient,
    board: BoardId,
) -> Result<ColumnTable, ColumnError> {
    read_column_table(db, board, ColumnRows::All)
}

/// Read the saved column geometry without querying cell values.
pub fn read_column_structure(
    db: &mut impl GenericClient,
    board: BoardId,
) -> Result<ColumnTable, ColumnError> {
    read_column_table(db, board, ColumnRows::Structure)
}

/// The move dialog needs all retained definitions, including soft-deleted columns.
pub fn read_selection_columns(
    db: &mut impl GenericClient,
    board: BoardId,
) -> Result<ColumnTable, ColumnError> {
    let mut table = read_column_structure(db, board)?;
    table
        .hidden_columns
        .extend(read_column_definitions(db, board, 2, false)?);
    table
        .hidden_columns
        .sort_by_key(|column| (column.position, column.id));
    Ok(table)
}

pub(super) fn append_export_calculations(
    db: &mut impl GenericClient,
    board: BoardId,
    ids: &[Uuid],
    values: &mut HashMap<(Uuid, Uuid), String>,
) -> Result<(), super::selection_tools::SelectionToolError> {
    use super::selection_tools::SelectionToolError;
    if !db
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM board_columns
         WHERE board_id=$1 AND state=0 AND kind IN ('formula','progress_tracking'))",
            &[&board.as_uuid()],
        )?
        .get::<_, bool>(0)
    {
        return Ok(());
    }
    let row_scope = "i.id=ANY($2)";
    let board_id = board.as_uuid();
    let params: &[&(dyn postgres::types::ToSql + Sync)] = &[&board_id, &ids];
    let mut cells = db.query(
        &format!("SELECT c.id,i.id,i.revision,c.kind,v.text_value,v.value,v.number_value::text,v.revision,v.checked_value,
         to_char(v.date_value,'YYYY-MM-DD'),to_char(v.time_value,'HH24:MI:SS'),v.link_url,v.link_text,
         v.location_address,v.location_latitude,v.location_longitude,
         to_char(v.timeline_start,'YYYY-MM-DD'),to_char(v.timeline_end,'YYYY-MM-DD'),v.people,v.label_ids,{PROGRESS_VALUE}
         FROM board_columns c JOIN board_items i ON i.board_id=c.board_id
         LEFT JOIN item_cells v ON v.column_id=c.id AND v.item_id=i.id
         WHERE c.board_id=$1 AND c.state=0 AND c.kind IN ('number','date','progress_tracking') AND {row_scope}"),
        params,
    )?.into_iter().map(typed_cell).collect::<Result<Vec<_>, _>>().map_err(|_| {
        SelectionToolError::Rejected("The selected items could not be exported. Reload and retry.")
    })?;
    formula::append_results(db, board, row_scope, params, &mut cells).map_err(
        |error| match error {
            ColumnError::Database(error) => error.into(),
            _ => SelectionToolError::Rejected(
                "The selected items could not be exported. Reload and retry.",
            ),
        },
    )?;
    for cell in cells {
        let value = match cell.value {
            CellValue::Formula(formula) => formula
                .error
                .map(|error| format!("Formula error: {error}"))
                .or(formula.number_text),
            CellValue::ProgressTracking(value) => Some((f64::from(value) / 100.0).to_string()),
            _ => None,
        };
        if let Some(value) = value {
            values.insert((cell.item_id, cell.column_id), value);
        }
    }
    Ok(())
}

/// Project the main table's ordinary values for the resolved item window.
pub fn read_column_window(
    db: &mut impl GenericClient,
    board: BoardId,
    item_ids: &[Uuid],
) -> Result<ColumnTable, ColumnError> {
    read_column_table(db, board, ColumnRows::Window(item_ids))
}

/// Keep every definition, but hydrate values only for the current table presentation.
/// Formula inputs from hidden columns are read internally and never sent as cells.
pub fn read_visible_column_window(
    db: &mut impl GenericClient,
    board: BoardId,
    item_ids: &[Uuid],
    hidden_column_ids: &[String],
) -> Result<ColumnTable, ColumnError> {
    read_column_table(
        db,
        board,
        ColumnRows::VisibleWindow(item_ids, hidden_column_ids),
    )
}

/// Project active columns for the search page's already authorized item identities.
pub fn read_search_columns(
    db: &mut impl GenericClient,
    board: BoardId,
    item_ids: &[Uuid],
) -> Result<ColumnTable, ColumnError> {
    read_column_table(db, board, ColumnRows::Search(item_ids))
}

pub fn read_inactive_column_window(
    db: &mut impl GenericClient,
    board: BoardId,
    ids: &[Uuid],
) -> Result<ColumnTable, ColumnError> {
    read_column_table(db, board, ColumnRows::WithInactive(ids))
}

enum ColumnRows<'a> {
    WithInactive(&'a [Uuid]),
    All,
    Structure,
    Window(&'a [Uuid]),
    VisibleWindow(&'a [Uuid], &'a [String]),
    Search(&'a [Uuid]),
}

fn read_column_table(
    db: &mut impl GenericClient,
    board: BoardId,
    rows: ColumnRows<'_>,
) -> Result<ColumnTable, ColumnError> {
    let board_revision = board_revision(db, board)?;
    let columns = read_column_definitions(db, board, 0, !matches!(rows, ColumnRows::Search(_)))?;
    let hidden_columns = if matches!(rows, ColumnRows::Search(_)) {
        Vec::new()
    } else {
        read_column_definitions(db, board, 1, false)?
    };
    if matches!(
        rows,
        ColumnRows::Structure | ColumnRows::Window([]) | ColumnRows::VisibleWindow([], _)
    ) {
        return Ok(ColumnTable {
            board_revision,
            columns,
            hidden_columns,
            cells: Vec::new(),
        });
    }
    let hidden_ids: Vec<Uuid> = match &rows {
        ColumnRows::VisibleWindow(_, hidden) => {
            hidden.iter().filter_map(|id| id.parse().ok()).collect()
        }
        _ => Vec::new(),
    };
    let cell_columns: Vec<_> = columns
        .iter()
        .filter(|column| !hidden_ids.contains(&column.id))
        .collect();
    let (row_scope, item_ids, link_limit) = match rows {
        ColumnRows::WithInactive(ids) => ("i.id=ANY($2) AND g.active", Some(ids), 5),
        ColumnRows::Search(ids) => (
            "i.id=ANY($2) AND i.state IN (0,1) AND NOT g.deleted",
            Some(ids),
            100,
        ),
        ColumnRows::Window(ids) | ColumnRows::VisibleWindow(ids, _) => {
            ("i.id=ANY($2) AND i.state=0 AND g.active", Some(ids), 5)
        }
        ColumnRows::All | ColumnRows::Structure => ("i.state=0 AND g.active", None, 5),
    };
    let board_id = board.as_uuid();
    let grid_params: &[&(dyn postgres::types::ToSql + Sync)] = &[&board_id];
    let item_params: &[&(dyn postgres::types::ToSql + Sync)] = &[&board_id, &item_ids];
    let row_params = if item_ids.is_some() {
        item_params
    } else {
        grid_params
    };
    let visible_scope = format!("{row_scope} AND NOT(c.id=ANY($3::uuid[]))");
    let visible_params: &[&(dyn postgres::types::ToSql + Sync)] =
        &[&board_id, &item_ids, &hidden_ids];
    let (cell_scope, cell_params) = if hidden_ids.is_empty() {
        (row_scope, row_params)
    } else {
        (visible_scope.as_str(), visible_params)
    };
    let cells = if !cell_columns.iter().any(|column| {
        !matches!(
            column.kind,
            ColumnKind::ConnectBoards
                | ColumnKind::Dependency
                | ColumnKind::Files
                | ColumnKind::ItemId
                | ColumnKind::CreationLog
                | ColumnKind::LastUpdated
                | ColumnKind::AutoNumber
                | ColumnKind::Button
                | ColumnKind::Formula
                | ColumnKind::TimeTracking
        )
    }) {
        Vec::new()
    } else {
        db
        .query(
            &format!("SELECT c.id,i.id,i.revision,c.kind,v.text_value,v.value,v.number_value::text,v.revision,v.checked_value,
            to_char(v.date_value,'YYYY-MM-DD'),to_char(v.time_value,'HH24:MI:SS'),v.link_url,v.link_text,
            v.location_address,v.location_latitude,v.location_longitude,
            to_char(v.timeline_start,'YYYY-MM-DD'),to_char(v.timeline_end,'YYYY-MM-DD'),v.people,v.label_ids,{PROGRESS_VALUE}
        FROM board_columns c JOIN board_items i ON i.board_id=c.board_id
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        LEFT JOIN item_cells v ON v.column_id=c.id AND v.item_id=i.id
        WHERE c.board_id=$1 AND c.state=0 AND c.kind NOT IN ('connect_boards','dependency','files','item_id','creation_log','last_updated','auto_number','button','formula','time_tracking') AND {cell_scope}
        ORDER BY c.position,c.id,g.position,g.id,i.position,i.id"),
            cell_params,
        )?
        .into_iter()
        .map(typed_cell)
        .collect::<Result<Vec<_>, _>>()?
    };
    let mut cells = cells;
    if cell_columns
        .iter()
        .any(|column| column.kind == ColumnKind::Formula)
    {
        let formulas: Vec<_> = cell_columns
            .iter()
            .filter(|column| column.kind == ColumnKind::Formula)
            .map(|column| column.id)
            .collect();
        formula::append_visible_results(
            db,
            board,
            row_scope,
            row_params,
            &mut cells,
            Some(&formulas),
        )?;
    }
    if cell_columns
        .iter()
        .any(|column| column.kind == ColumnKind::TimeTracking)
    {
        time_tracking::append_values(db, cell_scope, cell_params, &mut cells)?;
    }
    if cell_columns.iter().any(|column| {
        matches!(
            column.kind,
            ColumnKind::ConnectBoards | ColumnKind::Dependency
        )
    }) {
        for (column_id, item_id, dependency, value) in
            super::connections::grid_connection_cells(db, cell_scope, cell_params, link_limit)?
        {
            cells.push(TypedCell {
                column_id,
                item_id,
                revision: value.item_revision,
                value: if dependency {
                    CellValue::Dependency(value)
                } else {
                    CellValue::ConnectBoards(value)
                },
                stored_revision: None,
                created: false,
            });
        }
    }
    if cell_columns
        .iter()
        .any(|column| column.kind == ColumnKind::Files)
    {
        for row in db.query(
            &format!(
                "SELECT c.id,i.id,i.revision,count(f.id) FROM board_columns c
             JOIN board_items i ON i.board_id=c.board_id
             JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
             LEFT JOIN column_files f ON f.item_id=i.id AND f.column_id=c.id AND NOT f.deleted
             WHERE c.board_id=$1 AND c.state=0 AND c.kind='files' AND {cell_scope}
             GROUP BY c.id,i.id ORDER BY c.id,i.id"
            ),
            cell_params,
        )? {
            cells.push(TypedCell {
                column_id: row.get(0),
                item_id: row.get(1),
                revision: row.get(2),
                value: CellValue::Files(row.get::<_, i64>(3) as u64),
                stored_revision: None,
                created: false,
            });
        }
    }
    if cell_columns
        .iter()
        .any(|column| column.kind == ColumnKind::ItemId)
    {
        let items: Vec<(Uuid, i64)> = db
            .query(
                &format!(
                    "SELECT i.id,i.revision FROM board_items i JOIN board_groups g
                 ON (g.board_id,g.id)=(i.board_id,i.group_id)
                 WHERE i.board_id=$1 AND {row_scope}"
                ),
                row_params,
            )?
            .into_iter()
            .map(|row| (row.get(0), row.get(1)))
            .collect();
        for column in cell_columns
            .iter()
            .filter(|column| column.kind == ColumnKind::ItemId)
        {
            for (item_id, revision) in &items {
                cells.push(TypedCell {
                    column_id: column.id,
                    item_id: *item_id,
                    revision: *revision,
                    value: CellValue::ItemId(item_id.to_string()),
                    stored_revision: None,
                    created: false,
                });
            }
        }
    }
    let audit_columns: Vec<_> = cell_columns
        .iter()
        .filter(|column| {
            matches!(
                column.kind,
                ColumnKind::CreationLog | ColumnKind::LastUpdated
            )
        })
        .collect();
    if !audit_columns.is_empty() {
        let include_updates = audit_columns
            .iter()
            .any(|column| column.kind == ColumnKind::LastUpdated);
        let items = db.query(
                &format!("SELECT i.id,i.revision,
                        i.created_by,
                        to_char(i.created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
                        latest.actor_id,latest.actor_name,
                        to_char(latest.occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
                 FROM board_items i
                 JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
                 LEFT JOIN LATERAL (
                     SELECT l.actor_id,l.actor_name,l.occurred_at
                     FROM item_activity l
                     WHERE {include_updates} AND (l.board_id,l.item_id)=(i.board_id,i.id)
                       AND l.field <> '' AND (i.created_at IS NULL OR l.occurred_at >= i.created_at)
                     ORDER BY l.occurred_at DESC,l.id DESC LIMIT 1
                 ) latest ON true
                 WHERE i.board_id=$1 AND {row_scope}"),
                row_params,
            )?;
        for row in items {
            let created = ItemAuditStamp {
                actor_id: row.get(2),
                actor_name: None,
                at: row.get::<_, Option<String>>(3).unwrap_or_default(),
            };
            let updated = row.get::<_, Option<String>>(6).map(|at| ItemAuditStamp {
                actor_id: row.get(4),
                actor_name: row.get(5),
                at,
            });
            for column in &audit_columns {
                let value = match column.kind {
                    ColumnKind::CreationLog => CellValue::CreationLog(created.clone()),
                    ColumnKind::LastUpdated => {
                        CellValue::LastUpdated(updated.as_ref().unwrap_or(&created).clone())
                    }
                    _ => continue,
                };
                cells.push(TypedCell {
                    column_id: column.id,
                    item_id: row.get(0),
                    revision: row.get(1),
                    value,
                    stored_revision: None,
                    created: false,
                });
            }
        }
    }
    let mut auto_numbers = cell_columns
        .iter()
        .filter_map(|column| Some((column.id, column.auto_number.as_ref()?)))
        .peekable();
    if auto_numbers.peek().is_some() {
        let ranked_scope = if item_ids.is_some() {
            "AND id=ANY($2)"
        } else {
            ""
        };
        let ranked: Vec<(Uuid, i64, i64, i64, i64, i64)> = db
            .query(
                &format!("SELECT * FROM (SELECT i.id,i.revision,
                        row_number() over (partition by i.group_id, i.parent_item_id order by i.position, i.created_at, i.id),
                        count(*) over (partition by i.group_id, i.parent_item_id),
                        row_number() over (partition by i.parent_item_id order by g.position, g.id, i.position, i.created_at, i.id),
                        count(*) over (partition by i.parent_item_id) AS board_size
                 FROM board_items i
                 JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
                 WHERE i.board_id=$1 AND i.state=0 AND g.active
                   AND (i.parent_item_id IS NULL OR EXISTS (
                       SELECT 1 FROM board_items parent
                       WHERE (parent.board_id,parent.id)=(i.board_id,i.parent_item_id)
                         AND parent.state=0))) ranked WHERE board_size <= 20000 {ranked_scope}"),
                row_params,
            )?
            .into_iter()
            .map(|row| {
                (
                    row.get(0),
                    row.get(1),
                    row.get(2),
                    row.get(3),
                    row.get(4),
                    row.get(5),
                )
            })
            .collect();
        for (column_id, settings) in auto_numbers {
            for (item_id, revision, group_number, group_size, board_number, board_size) in &ranked {
                let (index, total) = if settings.across_board {
                    (*board_number, *board_size)
                } else {
                    (*group_number, *group_size)
                };
                let number = if settings.descending {
                    total + 1 - index
                } else {
                    index
                };
                cells.push(TypedCell {
                    column_id,
                    item_id: *item_id,
                    revision: *revision,
                    value: CellValue::AutoNumber(format!("{}{number}", settings.prefix)),
                    stored_revision: None,
                    created: false,
                });
            }
        }
    }
    if cell_columns
        .iter()
        .any(|column| column.kind == ColumnKind::Button)
    {
        let settings: Vec<_> = cell_columns
            .iter()
            .filter_map(|column| Some((column.id, column.button.as_ref()?.text.clone())))
            .collect();
        let items: Vec<(Uuid, i64)> = db
            .query(
                &format!(
                    "SELECT i.id,i.revision FROM board_items i JOIN board_groups g
                 ON (g.board_id,g.id)=(i.board_id,i.group_id)
                 WHERE i.board_id=$1 AND {row_scope}"
                ),
                row_params,
            )?
            .into_iter()
            .map(|row| (row.get(0), row.get(1)))
            .collect();
        for (column_id, text) in settings {
            for (item_id, revision) in &items {
                cells.push(TypedCell {
                    column_id,
                    item_id: *item_id,
                    revision: *revision,
                    value: CellValue::Button(text.clone()),
                    stored_revision: None,
                    created: false,
                });
            }
        }
    }
    Ok(ColumnTable {
        board_revision,
        columns,
        hidden_columns,
        cells,
    })
}

/// Replace or merge the user labels of one Status column. The synthetic
/// `empty` label describes a cleared cell and is never shown in this editor;
/// removed labels are archived so existing cells keep their name and colour.
fn write_status_labels(
    db: &mut impl GenericClient,
    column: Uuid,
    labels: &[ColumnLabelInput],
    replace: bool,
) -> Result<(), ColumnError> {
    if replace {
        db.execute(
            "DELETE FROM status_labels WHERE column_id=$1 AND key<>'empty'",
            &[&column],
        )?;
        db.execute(
            "UPDATE status_labels SET position=32767 WHERE column_id=$1 AND key='empty'",
            &[&column],
        )?;
    } else {
        db.execute(
            "UPDATE status_labels SET position=position+20000
             WHERE column_id=$1 AND key<>'empty' AND position<32767",
            &[&column],
        )?;
        db.execute(
            "UPDATE status_labels SET position=32767 WHERE column_id=$1 AND key='empty'",
            &[&column],
        )?;
    }
    for (index, label) in labels.iter().enumerate() {
        let position = i16::try_from(index).map_err(|_| ColumnError::Invalid)?;
        db.execute(
            "INSERT INTO status_labels(column_id,key,label,color,position,is_done,state)
             VALUES ($1,$2,$3,$4,$5,COALESCE($6,false),$7)
             ON CONFLICT(column_id,key) DO UPDATE SET label=excluded.label,color=excluded.color,
               position=excluded.position,is_done=excluded.is_done,state=excluded.state",
            &[
                &column,
                &label.id,
                &label.name,
                &label.color,
                &position,
                &label.is_done,
                &label.state,
            ],
        )?;
    }
    if !replace {
        let keys: Vec<&str> = labels.iter().map(|label| label.id.as_str()).collect();
        db.execute(
            "UPDATE status_labels SET state=2
             WHERE column_id=$1 AND key<>'empty' AND state=0 AND NOT (key=ANY($2))",
            &[&column, &keys],
        )?;
    }
    Ok(())
}

fn write_dropdown_labels(
    db: &mut impl GenericClient,
    column: Uuid,
    labels: &[ColumnLabelInput],
) -> Result<(), ColumnError> {
    for (index, label) in labels.iter().enumerate() {
        let position = i16::try_from(index).map_err(|_| ColumnError::Invalid)?;
        db.execute(
            "INSERT INTO dropdown_options(column_id,id,name,color,position,archived)
             VALUES($1,$2,$3,$4,$5,$6)",
            &[
                &column,
                &label.id,
                &label.name,
                &label.color,
                &position,
                &(label.state != 0),
            ],
        )?;
    }
    Ok(())
}

fn valid_column_labels(kind: ColumnKind, labels: &[ColumnLabelInput]) -> bool {
    matches!(kind, ColumnKind::Status | ColumnKind::Dropdown)
        && labels.len() <= 250
        && labels.iter().all(|label| {
            !label.id.is_empty()
                && label.id.len() <= 128
                && label.id != "empty"
                && label
                    .id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && label.name.encode_utf16().count() <= 160
                && label.color.len() == 7
                && label.color.starts_with('#')
                && label.color[1..]
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
                && (0..=2).contains(&label.state)
        })
        && labels
            .iter()
            .map(|label| label.id.as_str())
            .collect::<HashSet<_>>()
            .len()
            == labels.len()
}

fn valid_button_settings(button: &ButtonColumnSettings) -> bool {
    let text = button.text.trim();
    !text.is_empty()
        && text.encode_utf16().count() <= 160
        && button.color.len() == 7
        && button.color.starts_with('#')
        && button.color.as_bytes()[1..]
            .iter()
            .all(u8::is_ascii_hexdigit)
}

fn progress_settings(
    db: &mut impl GenericClient,
    board: BoardId,
    settings: Option<&ProgressTrackingSettings>,
) -> Result<(Vec<Uuid>, Vec<i16>), ColumnError> {
    let status_columns = db
        .query(
            "SELECT id FROM board_columns WHERE board_id=$1 AND state=0 AND kind='status' ORDER BY position,id",
            &[&board.as_uuid()],
        )?
        .into_iter()
        .map(|row| row.get::<_, Uuid>(0))
        .collect::<Vec<_>>();
    let Some(settings) = settings else {
        let count = status_columns.len();
        let weights = (0..count)
            .map(|index| (10_000 / count + usize::from(index < 10_000 % count)) as i16)
            .collect();
        return Ok((status_columns, weights));
    };

    let mut seen = HashSet::new();
    if settings.sources.len() > status_columns.len()
        || settings.sources.iter().any(|source| {
            !status_columns.contains(&source.column_id)
                || !seen.insert(source.column_id)
                || source.basis_points > 10_000
        })
        || (!settings.sources.is_empty()
            && settings
                .sources
                .iter()
                .map(|source| u32::from(source.basis_points))
                .sum::<u32>()
                != 10_000)
    {
        return Err(ColumnError::Invalid);
    }
    Ok(settings
        .sources
        .iter()
        .map(|source| (source.column_id, source.basis_points as i16))
        .unzip())
}

fn require_single_dependency(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    column: Uuid,
) -> Result<(), ColumnError> {
    if db
        .query_opt(
            "SELECT id FROM board_columns WHERE board_id=$1 AND id<>$2
             AND kind='dependency' AND state IN (0,1)",
            &[&board.as_uuid(), &column],
        )?
        .is_some()
    {
        return Err(ColumnError::DependencyExists);
    }
    Ok(())
}

/// Repeated client identity is a read of the original creation, never a second column.
pub fn create_column(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    input: &CreateColumn,
) -> Result<(), ColumnError> {
    let title = input.title.trim();
    if input.id.is_nil()
        || title.is_empty()
        || title.encode_utf16().count() > 160
        || !(48..=800).contains(&input.width)
        || i32::try_from(input.position).is_err()
        || !(matches!(
            input.kind,
            ColumnKind::Text
                | ColumnKind::ConnectBoards
                | ColumnKind::Dependency
                | ColumnKind::Files
                | ColumnKind::LongText
                | ColumnKind::ExtractInfo
                | ColumnKind::ColorPicker
                | ColumnKind::Link
                | ColumnKind::Email
                | ColumnKind::Phone
                | ColumnKind::Hour
                | ColumnKind::Country
                | ColumnKind::Week
                | ColumnKind::Location
                | ColumnKind::Timeline
                | ColumnKind::WorldClock
                | ColumnKind::Doc
                | ColumnKind::Vote
                | ColumnKind::ItemId
                | ColumnKind::CreationLog
                | ColumnKind::LastUpdated
                | ColumnKind::AutoNumber
                | ColumnKind::ProgressTracking
                | ColumnKind::Formula
                | ColumnKind::Mirror
                | ColumnKind::TimeTracking
                | ColumnKind::Button
                | ColumnKind::People
                | ColumnKind::Dropdown
                | ColumnKind::Tags
                | ColumnKind::Number
                | ColumnKind::Rating
                | ColumnKind::Checkbox
                | ColumnKind::Date
                | ColumnKind::Status
        ))
        || input.column_revision < 0
        || input.button.as_ref().is_some_and(|button| {
            input.kind != ColumnKind::Button || !valid_button_settings(button)
        })
        || input.auto_number.as_ref().is_some_and(|settings| {
            input.kind != ColumnKind::AutoNumber
                || settings.prefix.contains('\0')
                || settings.prefix.encode_utf16().count() > 160
        })
        || (input.progress_tracking.is_some() && input.kind != ColumnKind::ProgressTracking)
        || (input.formula.is_some() && input.kind != ColumnKind::Formula)
        || (input.mirror.is_some() && input.kind != ColumnKind::Mirror)
        || (input.extraction.is_some() && input.kind != ColumnKind::ExtractInfo)
        || input
            .done_status_labels
            .as_ref()
            .is_some_and(|labels| input.kind != ColumnKind::Status || labels.len() > 250)
        || input
            .labels
            .as_ref()
            .is_some_and(|labels| !valid_column_labels(input.kind, labels))
    {
        return Err(ColumnError::Invalid);
    }
    let revision: i64 = db
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR UPDATE",
            &[&board.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?
        .get(0);
    let auto_number_prefix = input
        .auto_number
        .as_ref()
        .map(|settings| settings.prefix.as_str());
    let auto_number_across_board = input
        .auto_number
        .as_ref()
        .map(|settings| settings.across_board);
    let auto_number_descending = input
        .auto_number
        .as_ref()
        .map(|settings| settings.descending);
    if let Some(existing) = db.query_opt(
        "SELECT board_id,revision,kind,state FROM board_columns WHERE id=$1",
        &[&input.id],
    )? {
        if existing.get::<_, Uuid>(0) != board.as_uuid() {
            return Err(ColumnError::Invalid);
        }
        if input.column_revision == 0 {
            return Ok(());
        }
        if input.board_revision != revision || input.column_revision != existing.get::<_, i64>(1) {
            return Err(ColumnError::Conflict);
        }
        if existing.get::<_, &str>(2) != input.kind.as_str() || existing.get::<_, i16>(3) != 0 {
            return Err(ColumnError::Missing);
        }
        let progress = input
            .progress_tracking
            .as_ref()
            .map(|settings| progress_settings(db, board, Some(settings)))
            .transpose()?;
        if let Some(settings) = &input.formula {
            formula::validate_settings(db, board, input.id, title, settings)?;
        }
        if let Some(settings) = &input.mirror {
            mirror::validate_settings(db, board, settings)?;
            mirror::write_settings(db, board, input.id, settings)?;
        }
        if let Some(settings) = &input.extraction {
            extraction::validate_settings(db, board, input.id, settings)?;
            extraction::write_settings(db, board, input.id, settings)?;
        }
        if let Some(labels) = &input.labels {
            match input.kind {
                ColumnKind::Status => {
                    let active: Vec<_> = labels
                        .iter()
                        .filter(|l| l.state == 0)
                        .map(|l| l.id.as_str())
                        .collect();
                    if db.query_one("SELECT EXISTS(SELECT 1 FROM status_labels WHERE column_id=$1 AND key<>'empty' AND state=0 AND NOT(key=ANY($2)))", &[&input.id,&active])?.get::<_,bool>(0) {
                        disable_column_rules(db, board, input.id,
                            "A label was removed. Stored values are retained; review this automation before enabling.")?;
                    }
                    write_status_labels(db, input.id, labels, false)?;
                }
                ColumnKind::Dropdown => {
                    db.execute(
                        "UPDATE dropdown_options SET archived=true WHERE column_id=$1",
                        &[&input.id],
                    )?;
                    for (index, label) in labels.iter().enumerate() {
                        db.execute(
                            "INSERT INTO dropdown_options(column_id,id,name,color,position,archived)
                             VALUES($1,$2,$3,$4,$5,$6)
                             ON CONFLICT(column_id,id) DO UPDATE SET name=excluded.name,
                               color=excluded.color,position=excluded.position,
                               archived=excluded.archived",
                            &[
                                &input.id,
                                &label.id,
                                &label.name,
                                &label.color,
                                &(i16::try_from(index).map_err(|_| ColumnError::Invalid)?),
                                &(label.state != 0),
                            ],
                        )?;
                    }
                }
                _ => {}
            }
        }
        if let Some(done) = &input.done_status_labels {
            let valid: i64 = db
                .query_one(
                    "SELECT count(*) FROM status_labels WHERE column_id=$1 AND key=ANY($2)",
                    &[&input.id, done],
                )?
                .get(0);
            if valid as usize != done.len() {
                return Err(ColumnError::Invalid);
            }
            db.execute(
                "UPDATE status_labels SET is_done=(key=ANY($2)) WHERE column_id=$1
                 AND is_done IS DISTINCT FROM (key=ANY($2))",
                &[&input.id, done],
            )?;
        }
        db.execute(
            "UPDATE board_columns SET title=$3,position=$4,width=$5,revision=revision+1,
            auto_number_prefix=COALESCE($6,auto_number_prefix),
            auto_number_across_board=COALESCE($7,auto_number_across_board),
            auto_number_descending=COALESCE($8,auto_number_descending),
            progress_sources=COALESCE($9,progress_sources),
            progress_weights=COALESCE($10,progress_weights),
            formula_expression=COALESCE($11,formula_expression),
            formula_scope=COALESCE($12,formula_scope) WHERE board_id=$1 AND id=$2",
            &[
                &board.as_uuid(),
                &input.id,
                &title,
                &input.position,
                &input.width,
                &auto_number_prefix,
                &auto_number_across_board,
                &auto_number_descending,
                &progress.as_ref().map(|(sources, _)| sources),
                &progress.as_ref().map(|(_, weights)| weights),
                &input
                    .formula
                    .as_ref()
                    .map(|settings| settings.expression.as_str()),
                &input.formula.as_ref().map(|settings| settings.scope.key()),
            ],
        )?;
        if let Some(button) = &input.button {
            db.execute(
                "UPDATE board_columns SET button_text=$3,button_color=$4 WHERE board_id=$1 AND id=$2",
                &[&board.as_uuid(), &input.id, &button.text.trim(), &button.color],
            )?;
        }
        db.execute(
            "UPDATE boards SET revision=revision+1 WHERE id=$1",
            &[&board.as_uuid()],
        )?;
        return Ok(());
    }
    if input.board_revision != revision || input.column_revision != 0 {
        return Err(ColumnError::Conflict);
    }
    if input.kind == ColumnKind::Dependency {
        require_single_dependency(db, board, input.id)?;
    }
    // Name is already the fixed system column; include it in the product's 200-column budget.
    let count: i64 = db
        .query_one(
            "SELECT count(*)+1 FROM board_columns WHERE board_id=$1 AND state=0",
            &[&board.as_uuid()],
        )?
        .get(0);
    if count >= 200 {
        return Err(ColumnError::Invalid);
    }
    let button_text = input.button.as_ref().map(|button| button.text.trim());
    let button_color = input.button.as_ref().map(|button| button.color.as_str());
    let (progress_sources, progress_weights) = if input.kind == ColumnKind::ProgressTracking {
        progress_settings(db, board, input.progress_tracking.as_ref())?
    } else {
        (Vec::new(), Vec::new())
    };
    if input.kind == ColumnKind::Formula {
        let settings = input.formula.as_ref().ok_or_else(|| {
            ColumnError::Formula("Enter a numeric formula of 1–2,000 characters.".into())
        })?;
        formula::validate_settings(db, board, input.id, title, settings)?;
    }
    if let Some(settings) = &input.mirror {
        mirror::validate_settings(db, board, settings)?;
    }
    if input.kind == ColumnKind::ExtractInfo {
        extraction::validate_settings(
            db,
            board,
            input.id,
            input.extraction.as_ref().ok_or(ColumnError::Extraction(
                "Choose an extraction source and mode.",
            ))?,
        )?;
    }
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position,width,button_text,button_color,
        auto_number_prefix,auto_number_across_board,auto_number_descending,progress_sources,progress_weights,formula_expression,formula_scope,connected_board_ids)
        VALUES($1,$2,$3,$4,$5,$6,COALESCE($7,'Click me'),COALESCE($8,'#0073ea'),COALESCE($9,''),COALESCE($10,false),COALESCE($11,false),$12,$13,$14,COALESCE($15,0::smallint),
          CASE WHEN $4='dependency' THEN ARRAY[$1::uuid] ELSE '{}'::uuid[] END)",
        &[&board.as_uuid(),&input.id,&title,&input.kind.as_str(),&input.position,&input.width,
          &button_text,&button_color,&auto_number_prefix,&auto_number_across_board,&auto_number_descending,
          &progress_sources,&progress_weights,
          &input.formula.as_ref().map(|settings| settings.expression.as_str()),
          &input.formula.as_ref().map(|settings| settings.scope.key())])?;
    if let Some(labels) = &input.labels {
        match input.kind {
            ColumnKind::Status => write_status_labels(db, input.id, labels, true)?,
            ColumnKind::Dropdown => write_dropdown_labels(db, input.id, labels)?,
            _ => {}
        }
    }
    if let Some(settings) = &input.mirror {
        mirror::write_settings(db, board, input.id, settings)?;
    }
    if let Some(settings) = &input.extraction {
        extraction::write_settings(db, board, input.id, settings)?;
    }
    db.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(())
}

/// Reorder every visible column as one owner operation under the board lock.
pub fn reorder_columns(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    baseline: i64,
    ids: &[Uuid],
) -> Result<(), ColumnError> {
    let revision: i64 = db
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR UPDATE",
            &[&board.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?
        .get(0);
    if baseline < 1 {
        return Err(ColumnError::Invalid);
    }
    if baseline != revision {
        return Err(ColumnError::Conflict);
    }
    let current = db
        .query(
            "SELECT id FROM board_columns WHERE board_id=$1 AND state=0 ORDER BY position,id",
            &[&board.as_uuid()],
        )?
        .into_iter()
        .map(|row| row.get::<_, Uuid>(0))
        .collect::<Vec<_>>();
    let mut remaining: HashSet<Uuid> = current.into_iter().collect();
    if ids.len() != remaining.len() || !ids.iter().all(|id| remaining.remove(id)) {
        return Err(ColumnError::Conflict);
    }
    db.execute(
        "UPDATE board_columns c SET position=o.n-1, revision=c.revision+1
         FROM unnest($2::uuid[]) WITH ORDINALITY o(id,n)
         WHERE c.board_id=$1 AND c.id=o.id",
        &[&board.as_uuid(), &ids],
    )?;
    db.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(())
}

/// Replace a Dropdown column's configured options at the accepted revisions.
/// Removed options are archived instead of deleted so existing cells stay readable.
pub fn save_dropdown_options(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    column: Uuid,
    baseline_board: i64,
    baseline_column: i64,
    labels: &[DropdownOption],
) -> Result<(), ColumnError> {
    let revision: i64 = db
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR UPDATE",
            &[&board.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?
        .get(0);
    if baseline_board < 1 || baseline_column < 1 {
        return Err(ColumnError::Invalid);
    }
    if baseline_board != revision {
        return Err(ColumnError::Conflict);
    }
    let row = db
        .query_opt(
            "SELECT kind,state,revision FROM board_columns WHERE board_id=$1 AND id=$2 FOR UPDATE",
            &[&board.as_uuid(), &column],
        )?
        .ok_or(ColumnError::Missing)?;
    if ColumnKind::read(row.get(0))? != ColumnKind::Dropdown || row.get::<_, i16>(1) != 0 {
        return Err(ColumnError::Missing);
    }
    if row.get::<_, i64>(2) != baseline_column {
        return Err(ColumnError::Conflict);
    }
    if labels.len() > 250 {
        return Err(ColumnError::Invalid);
    }
    let mut seen = HashSet::new();
    for (position, label) in labels.iter().enumerate() {
        if label.id.is_empty()
            || label.id.len() > 80
            || !seen.insert(label.id.clone())
            || label.name.encode_utf16().count() > 160
            || label.color.len() != 7
            || !label.color.starts_with('#')
            || !label.color[1..]
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(ColumnError::Invalid);
        }
        db.execute(
            "INSERT INTO dropdown_options(column_id,id,name,color,position,archived)
             VALUES($1,$2,$3,$4,$5,$6)
             ON CONFLICT(column_id,id) DO UPDATE SET name=excluded.name,color=excluded.color,
             position=excluded.position,archived=excluded.archived",
            &[
                &column,
                &label.id,
                &label.name,
                &label.color,
                &(position as i16),
                &label.archived,
            ],
        )?;
    }
    let ids = labels
        .iter()
        .map(|label| label.id.clone())
        .collect::<Vec<_>>();
    db.execute(
        "WITH ranked AS (
            SELECT id, row_number() OVER (ORDER BY position, id) AS rn
            FROM dropdown_options WHERE column_id=$1 AND NOT (id = ANY($2))
         )
         UPDATE dropdown_options o SET archived=true, position=30000 - ranked.rn
         FROM ranked WHERE o.column_id=$1 AND o.id=ranked.id",
        &[&column, &ids],
    )?;
    db.execute(
        "UPDATE board_columns SET revision=revision+1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &column],
    )?;
    db.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(())
}

/// Soft delete, hide or restore one column; its cells and history stay in place.
pub fn change_column_state(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    column: Uuid,
    baseline: i64,
    target: ColumnState,
) -> Result<(), ColumnError> {
    let revision: i64 = db
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR UPDATE",
            &[&board.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?
        .get(0);
    if baseline < 1 {
        return Err(ColumnError::Invalid);
    }
    if baseline != revision {
        return Err(ColumnError::Conflict);
    }
    let column_row = db
        .query_opt(
            "SELECT state,kind='dependency' FROM board_columns WHERE board_id=$1 AND id=$2 FOR UPDATE",
            &[&board.as_uuid(), &column],
        )?
        .ok_or(ColumnError::Missing)?;
    let state = column_row.get::<_, i16>(0);
    let (allowed, next): (bool, i16) = match target {
        ColumnState::Active => ((1..=2).contains(&state), 0),
        ColumnState::Hidden => (state == 0, 1),
        ColumnState::Deleted => (state == 0, 2),
    };
    if !allowed {
        return Err(ColumnError::Missing);
    }
    if target == ColumnState::Active && column_row.get::<_, bool>(1) {
        require_single_dependency(db, board, column)?;
    }
    if target != ColumnState::Active {
        disable_column_rules(
            db,
            board,
            column,
            "Column removed or archived. Values are retained; restore the column and review this automation before enabling.",
        )?;
    }
    db.execute(
        "UPDATE board_columns SET state=$3, revision=revision+1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &column, &next],
    )?;
    db.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(())
}

fn read_column_definitions(
    db: &mut impl GenericClient,
    board: BoardId,
    state: i16,
    include_status_completion: bool,
) -> Result<Vec<BoardColumn>, ColumnError> {
    let definitions = db
        .query(
            "SELECT id,title,kind,position,width,revision,connected_board_ids,allow_multiple_connections,button_text,button_color,
                    auto_number_prefix,auto_number_across_board,auto_number_descending,progress_sources,progress_weights,
                    formula_expression,formula_scope,mirror_connection_column_id,mirror_board_ids,mirror_column_ids,
                    mirror_numbers,mirror_done_only,extraction_source_column_id,extraction_mode,
                    extraction_instructions,legacy_field,is_imported_connection FROM board_columns
        WHERE board_id=$1 AND state=$2 ORDER BY position,id",
            &[&board.as_uuid(), &state],
        )?
        .into_iter()
        .map(|row| {
            let kind = ColumnKind::read(row.get(2))?;
            Ok(BoardColumn {
                legacy_field: row.get(25),
                is_imported_connection: row.get(26),
                id: row.get(0),
                title: row.get(1),
                kind,
                position: row.get(3),
                width: row.get(4),
                revision: row.get(5),
                labels: Vec::new(),
                connection_config: matches!(kind, ColumnKind::ConnectBoards | ColumnKind::Dependency)
                    .then(|| super::connections::ConnectionConfig::new(row.get(6),row.get(7))),
                button: (kind == ColumnKind::Button)
                    .then(|| ButtonColumnSettings::new(row.get(8), row.get(9))),
                auto_number: (kind == ColumnKind::AutoNumber).then(|| AutoNumberSettings {
                    prefix: row.get(10),
                    across_board: row.get(11),
                    descending: row.get(12),
                }),
                formula: (kind == ColumnKind::Formula).then(|| FormulaSettings {
                    expression: row.get(15),
                    scope: FormulaScope::read(row.get(16)),
                }),
                mirror: mirror::read_settings(&row),
                extraction: extraction::read_settings(&row),
                progress_tracking: (kind == ColumnKind::ProgressTracking).then(|| ProgressTrackingSettings {
                    sources: row.get::<_, Vec<Uuid>>(13).into_iter()
                        .zip(row.get::<_, Vec<i16>>(14))
                        .map(|(column_id, weight)| ProgressWeight { column_id, basis_points: weight as u16 })
                        .collect(),
                }),
                status_completion: Vec::new(),
            })
        })
        .collect::<Result<Vec<_>, ColumnError>>()?;
    let mut definitions = definitions;
    let dropdown_ids = definitions
        .iter()
        .filter(|column| column.kind == ColumnKind::Dropdown)
        .map(|column| column.id)
        .collect::<Vec<_>>();
    if !dropdown_ids.is_empty() {
        let options: Vec<(Uuid, String, String, String, i64, bool)> = db
            .query(
                "SELECT column_id,id,name,color,position::bigint,archived FROM dropdown_options
                 WHERE column_id=ANY($1) ORDER BY column_id,position,id",
                &[&dropdown_ids],
            )?
            .into_iter()
            .map(|row| {
                (
                    row.get(0),
                    row.get(1),
                    row.get(2),
                    row.get(3),
                    row.get(4),
                    row.get(5),
                )
            })
            .collect();
        for column in &mut definitions {
            column.labels = options
                .iter()
                .filter(|(column_id, ..)| *column_id == column.id)
                .map(|(_, id, name, color, position, archived)| DropdownOption {
                    id: id.clone(),
                    name: name.clone(),
                    color: color.clone(),
                    position: *position,
                    archived: *archived,
                })
                .collect();
        }
    }
    if include_status_completion {
        let status_ids = definitions
            .iter()
            .filter(|column| column.kind == ColumnKind::Status)
            .map(|column| column.id)
            .collect::<Vec<_>>();
        if !status_ids.is_empty() {
            let mut choices = HashMap::<Uuid, Vec<StatusCompletionLabel>>::new();
            for row in db.query(
                "SELECT column_id,key,label,is_done,state FROM status_labels
                 WHERE column_id=ANY($1) ORDER BY column_id,position",
                &[&status_ids],
            )? {
                choices
                    .entry(row.get(0))
                    .or_default()
                    .push(StatusCompletionLabel {
                        key: row.get(1),
                        label: row.get(2),
                        is_done: row.get(3),
                        state: row.get(4),
                    });
            }
            for column in &mut definitions {
                if let Some(labels) = choices.remove(&column.id) {
                    column.status_completion = labels;
                }
            }
        }
    }
    Ok(definitions)
}

pub(crate) const PROGRESS_VALUE: &str = "CASE WHEN c.kind='progress_tracking' THEN (
    SELECT COALESCE(sum(weight.basis_points),0)::integer
    FROM unnest(c.progress_sources,c.progress_weights) AS weight(column_id,basis_points)
    JOIN board_columns source ON source.id=weight.column_id
        AND source.board_id=c.board_id AND source.kind='status' AND source.state=0
    LEFT JOIN item_cells status ON status.column_id=source.id AND status.item_id=i.id
    JOIN status_labels label ON label.column_id=source.id
        AND label.key=COALESCE(status.value,'empty') AND label.is_done
) END";

fn typed_cell(row: postgres::Row) -> Result<TypedCell, ColumnError> {
    let value = match ColumnKind::read(row.get(3))? {
        ColumnKind::Files | ColumnKind::ConnectBoards | ColumnKind::Dependency => {
            return Err(ColumnError::Invalid);
        }
        ColumnKind::Text => CellValue::Text(row.get(4)),
        ColumnKind::LongText => CellValue::LongText(row.get(4)),
        ColumnKind::ExtractInfo => CellValue::ExtractInfo(row.get(4)),
        ColumnKind::ColorPicker => CellValue::ColorPicker(row.get(4)),
        ColumnKind::Hour => CellValue::Hour(row.get(4)),
        ColumnKind::Link => CellValue::Link(
            row.get::<_, Option<String>>(11)
                .map(|url| LinkValue::new(url, row.get(12))),
        ),
        ColumnKind::Email => CellValue::Email(
            row.get::<_, Option<String>>(4)
                .map(|address| EmailValue::new(address, row.get(12))),
        ),
        ColumnKind::Phone => CellValue::Phone(
            row.get::<_, Option<String>>(4)
                .map(|number| PhoneValue::new(number, row.get(12))),
        ),
        ColumnKind::Country => CellValue::Country(
            row.get::<_, Option<String>>(4)
                .zip(row.get(12))
                .map(|(code, name)| CountryValue::new(code, name)),
        ),
        ColumnKind::Number => CellValue::Number(row.get(6)),
        ColumnKind::Rating => CellValue::Rating(row.get(6)),
        ColumnKind::Checkbox => CellValue::Checkbox(row.get(8)),
        ColumnKind::Date => CellValue::Date(
            row.get::<_, Option<String>>(9)
                .map(|date| DateValue::new(date, row.get(10))),
        ),
        ColumnKind::Week => CellValue::Week(row.get(9)),
        ColumnKind::Location => CellValue::Location(
            row.get::<_, Option<String>>(13)
                .zip(row.get::<_, Option<String>>(14))
                .zip(row.get::<_, Option<String>>(15))
                .map(|((address, latitude), longitude)| {
                    LocationValue::new(address, latitude, longitude)
                }),
        ),
        ColumnKind::Timeline => CellValue::Timeline(
            row.get::<_, Option<String>>(16)
                .zip(row.get::<_, Option<String>>(17))
                .map(|(start, end)| TimelineValue::new(start, end)),
        ),
        ColumnKind::WorldClock => CellValue::WorldClock(row.get(4)),
        ColumnKind::Doc => {
            let html = row.get::<_, Option<String>>(4);
            let title = row.get::<_, Option<String>>(12);
            if html.is_some() || title.is_some() {
                CellValue::Doc(Some(DocValue::new(
                    title.unwrap_or_default(),
                    html.unwrap_or_default(),
                )))
            } else {
                CellValue::Doc(None)
            }
        }
        ColumnKind::Vote => {
            CellValue::Vote(row.get::<_, Option<Vec<String>>>(18).map(VoteValue::new))
        }
        ColumnKind::People => {
            CellValue::People(row.get::<_, Option<Vec<String>>>(18).map(PeopleValue::new))
        }
        ColumnKind::Dropdown => CellValue::Dropdown(
            row.get::<_, Option<Vec<String>>>(19)
                .filter(|ids| !ids.is_empty())
                .map(DropdownValue::new),
        ),
        ColumnKind::Tags => CellValue::Tags(
            row.get::<_, Option<Vec<String>>>(19)
                .filter(|tags| !tags.is_empty())
                .map(TagsValue::new),
        ),
        ColumnKind::ItemId => unreachable!(),
        ColumnKind::ProgressTracking => CellValue::ProgressTracking(row.get::<_, i32>(20) as u16),
        ColumnKind::Mirror => CellValue::Mirror(MirrorValue::default()),
        ColumnKind::CreationLog
        | ColumnKind::LastUpdated
        | ColumnKind::AutoNumber
        | ColumnKind::Formula
        | ColumnKind::TimeTracking
        | ColumnKind::Button => {
            unreachable!()
        }
        ColumnKind::Status => CellValue::Status(row.get(5)),
    };
    let stored_revision = if matches!(value.kind(), ColumnKind::Number | ColumnKind::Rating) {
        row.get(7)
    } else {
        None
    };
    Ok(TypedCell {
        column_id: row.get(0),
        item_id: row.get(1),
        revision: row.get(2),
        value,
        stored_revision,
        created: false,
    })
}

pub fn current_cell(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
) -> Result<TypedCell, ColumnError> {
    let derived_kind = db.query_opt(
        "SELECT kind FROM board_columns WHERE board_id=$1 AND id=$2 AND kind IN ('connect_boards','dependency','formula','time_tracking') AND state=0",
        &[&board.as_uuid(), &column],
    )?;
    let derived_kind = derived_kind.as_ref().map(|row| row.get::<_, &str>(0));
    if matches!(derived_kind, Some("formula" | "time_tracking")) {
        return read_column_window(db, board, &[item.as_uuid()])?
            .cells
            .into_iter()
            .find(|cell| cell.column_id == column)
            .ok_or(ColumnError::Missing);
    }
    if matches!(derived_kind, Some("connect_boards" | "dependency")) {
        let value =
            super::connections::read_connection_cell(db, board, column, item).map_err(|error| {
                match error {
                    super::connections::ConnectionError::Missing => ColumnError::Missing,
                    super::connections::ConnectionError::Invalid
                    | super::connections::ConnectionError::DependencyCycle => ColumnError::Invalid,
                    super::connections::ConnectionError::Conflict => ColumnError::Conflict,
                    super::connections::ConnectionError::Database(error) => {
                        ColumnError::Database(error)
                    }
                }
            })?;
        return Ok(TypedCell {
            column_id: column,
            item_id: item.as_uuid(),
            revision: value.item_revision,
            value: if derived_kind == Some("dependency") {
                CellValue::Dependency(value)
            } else {
                CellValue::ConnectBoards(value)
            },
            stored_revision: None,
            created: false,
        });
    }
    if let Some(row) = db.query_opt("SELECT i.revision,count(f.id) FROM board_columns c
        JOIN board_items i ON i.board_id=c.board_id
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        LEFT JOIN column_files f ON f.column_id=c.id AND f.item_id=i.id AND NOT f.deleted
        WHERE c.board_id=$1 AND c.id=$2 AND i.id=$3 AND c.kind='files' AND c.state=0 AND i.state=0 AND g.active
        GROUP BY i.id", &[&board.as_uuid(),&column,&item.as_uuid()])? {
        return Ok(TypedCell { column_id: column, item_id: item.as_uuid(), revision: row.get(0),
            value: CellValue::Files(row.get::<_, i64>(1) as u64), stored_revision: None, created: false });
    }
    let row = db
        .query_opt(
            &format!("SELECT c.id,i.id,i.revision,c.kind,v.text_value,v.value,v.number_value::text,v.revision,v.checked_value,
            to_char(v.date_value,'YYYY-MM-DD'),to_char(v.time_value,'HH24:MI:SS'),v.link_url,v.link_text,
            v.location_address,v.location_latitude,v.location_longitude,
            to_char(v.timeline_start,'YYYY-MM-DD'),to_char(v.timeline_end,'YYYY-MM-DD'),v.people,v.label_ids,{PROGRESS_VALUE}
        FROM board_columns c JOIN board_items i ON i.board_id=c.board_id
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        LEFT JOIN item_cells v ON v.column_id=c.id AND v.item_id=i.id
        WHERE c.board_id=$1 AND c.id=$2 AND i.id=$3 AND c.state=0 AND i.state=0 AND g.active"),
            &[&board.as_uuid(), &column, &item.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?;
    typed_cell(row)
}

/// Apply a typed scalar to the latest locked item; the caller owns effects and commit.
pub fn save_cell(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected: i64,
    value: CellValue,
) -> Result<(TypedCell, CellValue), ColumnError> {
    board_revision(db, board)?;
    let kind = db
        .query_opt(
            "SELECT kind FROM board_columns WHERE board_id=$1 AND id=$2 AND state=0 FOR SHARE",
            &[&board.as_uuid(), &column],
        )?
        .ok_or(ColumnError::Missing)?;
    if ColumnKind::read(kind.get(0))? != value.kind() {
        return Err(ColumnError::Invalid);
    }
    if let CellValue::Status(value) = value {
        let (saved, previous) =
            crate::columns::set_status_with_previous(db, board, column, item, expected, value)
                .map_err(|error| match error {
                    crate::columns::Error::Missing => ColumnError::Missing,
                    crate::columns::Error::Invalid => ColumnError::Invalid,
                    crate::columns::Error::Conflict => ColumnError::Conflict,
                    crate::columns::Error::Store(error) => ColumnError::Database(error),
                })?;
        return Ok((
            TypedCell {
                column_id: column,
                item_id: saved.item,
                revision: saved.revision,
                value: CellValue::Status(saved.value),
                stored_revision: None,
                created: false,
            },
            CellValue::Status(previous),
        ));
    }
    let kind = value.kind();
    let time = match &value {
        CellValue::Date(Some(value)) => {
            validate_date(db, value)?;
            value.time.clone()
        }
        _ => None,
    };
    let checked = match &value {
        CellValue::Checkbox(checked) => *checked,
        _ => None,
    };
    let voters = match &value {
        CellValue::Vote(Some(value)) => {
            let mut seen = HashSet::new();
            for voter in value.voters() {
                let id = Uuid::parse_str(voter).map_err(|_| ColumnError::VoteVoters)?;
                if !seen.insert(id) {
                    return Err(ColumnError::VoteVoters);
                }
            }
            Some(value.voters().to_vec())
        }
        CellValue::People(Some(value)) => {
            let mut seen = HashSet::new();
            for person in value.people() {
                let id = person.strip_prefix("team:").unwrap_or(person);
                let id = Uuid::parse_str(id).map_err(|_| ColumnError::PeopleVoters)?;
                if person.starts_with("team:") {
                    if person != &format!("team:{id}") {
                        return Err(ColumnError::PeopleVoters);
                    }
                    let available = db
                        .query_opt(
                            "SELECT 1 FROM teams WHERE id=$1 AND NOT deleted FOR SHARE",
                            &[&id],
                        )?
                        .is_some();
                    if !available && db.query_opt("SELECT 1 FROM item_cells WHERE board_id=$1 AND column_id=$2 AND item_id=$3 AND $4=ANY(people) FOR UPDATE",&[&board.as_uuid(),&column,&item.as_uuid(),person])?.is_none(){return Err(ColumnError::PeopleVoters)}
                }
                if !seen.insert((person.starts_with("team:"), id)) {
                    return Err(ColumnError::PeopleVoters);
                }
            }
            Some(value.people().to_vec())
        }
        _ => None,
    };
    let option_ids = match &value {
        CellValue::Tags(Some(value)) => {
            validate_tags(value.tags())?;
            (!value.tags().is_empty()).then(|| value.tags().to_vec())
        }
        CellValue::Dropdown(Some(value)) => {
            if value.label_ids().is_empty() {
                None
            } else {
                let known: HashSet<String> = db
                    .query(
                        "SELECT id FROM dropdown_options WHERE column_id=$1",
                        &[&column],
                    )?
                    .into_iter()
                    .map(|row| row.get::<_, String>(0))
                    .collect();
                let mut seen = HashSet::new();
                for id in value.label_ids() {
                    if id.is_empty() || !known.contains(id) || !seen.insert(id) {
                        return Err(ColumnError::DropdownOptions);
                    }
                }
                Some(value.label_ids().to_vec())
            }
        }
        _ => None,
    };
    let timeline = match &value {
        CellValue::Timeline(Some(value)) => {
            if !valid_date(value.start()) || !valid_date(value.end()) || value.end() < value.start()
            {
                return Err(ColumnError::TimelineRange);
            }
            Some((value.start().to_owned(), value.end().to_owned()))
        }
        _ => None,
    };
    let location = match &value {
        CellValue::Location(Some(value)) => {
            if value.address().trim().is_empty() || value.address().encode_utf16().count() > 4_000 {
                return Err(ColumnError::LocationFormat);
            }
            for (coordinate, maximum) in [(value.latitude(), "90"), (value.longitude(), "180")] {
                if !valid_location_coordinate(coordinate, maximum) {
                    return Err(ColumnError::LocationCoordinate);
                }
            }
            Some((
                value.address().to_owned(),
                value.latitude().to_owned(),
                value.longitude().to_owned(),
            ))
        }
        _ => None,
    };
    let mut label = match &value {
        CellValue::Phone(Some(value)) => {
            if !value.number().chars().any(|ch| ch.is_ascii_digit())
                || value.number().chars().any(char::is_control)
            {
                return Err(ColumnError::PhoneFormat);
            }
            if value
                .country()
                .is_some_and(|country| country.encode_utf16().count() > 1_000)
            {
                return Err(ColumnError::LinkFormat);
            }
            if value.country().is_some_and(|country| {
                country.len() != 2 || !country.bytes().all(|ch| ch.is_ascii_uppercase())
            }) {
                return Err(ColumnError::PhoneCountry);
            }
            if value.number().encode_utf16().count() > 100_000 {
                return Err(ColumnError::TextLimit);
            }
            value.country.clone()
        }
        CellValue::Email(Some(value)) => {
            if !email::valid_address(value.address())
                || !db
                    .query_one("SELECT $1::text IS NFC NORMALIZED", &[&value.address()])?
                    .get::<_, bool>(0)
            {
                return Err(ColumnError::EmailFormat);
            }
            if value
                .label()
                .is_some_and(|label| label.encode_utf16().count() > 1_000)
            {
                return Err(ColumnError::LinkFormat);
            }
            // Source scalar validation precedes the general Text bound.
            if value.address().encode_utf16().count() > 100_000 {
                return Err(ColumnError::TextLimit);
            }
            value.label.clone()
        }
        CellValue::Link(Some(value)) => {
            if value.url().chars().all(char::is_whitespace)
                || value.url().encode_utf16().count() > 8_192
                || value
                    .label()
                    .is_some_and(|label| label.encode_utf16().count() > 1_000)
            {
                return Err(ColumnError::LinkFormat);
            }
            value.label.clone()
        }
        CellValue::Country(Some(value)) => {
            if value.code().len() != 2
                || !value.code().bytes().all(|byte| byte.is_ascii_uppercase())
                || value.name().trim().is_empty()
                || value.name().encode_utf16().count() > 160
            {
                return Err(ColumnError::CountryFormat);
            }
            Some(value.name().to_owned())
        }
        CellValue::Doc(Some(value)) => {
            if value.title().encode_utf16().count() > 240
                || value.html().encode_utf16().count() > 100_000
            {
                return Err(ColumnError::DocFormat);
            }
            Some(value.title().to_owned())
        }
        _ => None,
    };
    let mut value = match value {
        CellValue::Text(value) | CellValue::ExtractInfo(value) => {
            if value
                .as_ref()
                .is_some_and(|value| value.encode_utf16().count() > 100_000)
            {
                return Err(if kind == ColumnKind::ExtractInfo {
                    ColumnError::TextLimit
                } else {
                    ColumnError::Invalid
                });
            }
            value.filter(|value| !value.is_empty())
        }
        CellValue::LongText(value) => {
            if value
                .as_ref()
                .is_some_and(|value| value.encode_utf16().count() > 100_000)
            {
                return Err(ColumnError::Invalid);
            }
            // The direct API preserves a first explicit empty string. Existing
            // Empty and null values compare as the same scalar.
            value
        }
        CellValue::ColorPicker(value) => {
            if value.as_ref().is_some_and(|value| {
                value.len() != 7
                    || value.as_bytes()[0] != b'#'
                    || !value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
            }) {
                return Err(ColumnError::ColorHex);
            }
            value
        }
        CellValue::Hour(value) => {
            if value.as_ref().is_some_and(|value| {
                let bytes = value.as_bytes();
                bytes.len() != 5
                    || bytes[2] != b':'
                    || ![0, 1, 3, 4]
                        .into_iter()
                        .all(|index| bytes[index].is_ascii_digit())
                    || bytes[0] > b'2'
                    || bytes[0] == b'2' && bytes[1] > b'3'
                    || bytes[3] > b'5'
            }) {
                return Err(ColumnError::HourFormat);
            }
            value
        }
        CellValue::Week(value) => {
            if let Some(date) = value.as_deref() {
                if !valid_date(date) {
                    return Err(ColumnError::Invalid);
                }
                if !db
                    .query_one(
                        "SELECT EXTRACT(ISODOW FROM $1::text::date)::int = 1",
                        &[&date],
                    )?
                    .get::<_, bool>(0)
                {
                    return Err(ColumnError::WeekStart);
                }
            }
            value
        }
        CellValue::WorldClock(value) => {
            if let Some(zone) = value.as_deref()
                && zone != "UTC"
                && db
                    .query_opt("SELECT 1 FROM pg_timezone_names WHERE name=$1", &[&zone])?
                    .is_none()
            {
                return Err(ColumnError::WorldClockZone);
            }
            value
        }
        CellValue::Number(value) | CellValue::Rating(value) => value
            .map(|value| {
                exact_number(&value).ok_or_else(|| {
                    if number_can_round(&value) {
                        ColumnError::NumberInexact
                    } else {
                        ColumnError::NumberFormat
                    }
                })
            })
            .transpose()?,
        CellValue::Checkbox(value) => value.map(|checked| checked.to_string()),
        CellValue::Date(value) => value.map(|value| value.date),
        CellValue::Link(value) => value.map(|value| value.url),
        CellValue::Email(value) => value.map(|value| value.address),
        CellValue::Phone(value) => value.map(|value| value.number),
        CellValue::Country(value) => value.map(|value| value.code),
        CellValue::Location(value) => value.map(|value| value.address),
        CellValue::Timeline(_) => None,
        CellValue::Doc(value) => value.map(|value| value.html),
        CellValue::Vote(_) => None,
        CellValue::People(_) => None,
        CellValue::Dropdown(_) => None,
        CellValue::Tags(_) => None,
        CellValue::ItemId(_)
        | CellValue::ConnectBoards(_)
        | CellValue::Dependency(_)
        | CellValue::Files(_)
        | CellValue::CreationLog(_)
        | CellValue::LastUpdated(_)
        | CellValue::AutoNumber(_)
        | CellValue::ProgressTracking(_)
        | CellValue::Formula(_)
        | CellValue::Mirror(_)
        | CellValue::TimeTracking(_)
        | CellValue::Button(_) => {
            return Err(ColumnError::Invalid);
        }
        CellValue::Status(_) => unreachable!(),
    };
    if kind == ColumnKind::Rating
        && let Some(value) = value.as_deref()
    {
        let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
        if !matches!(whole, "1" | "2" | "3" | "4" | "5")
            || fraction.bytes().any(|digit| digit != b'0')
        {
            return Err(ColumnError::RatingRange);
        }
    }
    let revision: i64 = db.query_opt("SELECT i.revision FROM board_items i JOIN board_groups g
        ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND g.active AND i.state=0
        FOR UPDATE OF i FOR SHARE OF g", &[&board.as_uuid(),&item.as_uuid()])?.ok_or(ColumnError::Missing)?.get(0);
    if !(1..=revision).contains(&expected) {
        return Err(ColumnError::Conflict);
    }
    let number = if matches!(kind, ColumnKind::Number | ColumnKind::Rating) {
        value.as_deref()
    } else {
        None
    };
    let stored = db
        .query_opt(
            "SELECT CASE WHEN kind IN ('number','rating') THEN number_value::text WHEN kind='checkbox' THEN checked_value::text
            WHEN kind IN ('date','week') THEN to_char(date_value,'YYYY-MM-DD') WHEN kind='link' THEN link_url ELSE text_value END,revision,
            number_value IS NOT DISTINCT FROM $3::text::numeric,checked_value,to_char(time_value,'HH24:MI:SS'),link_text,
            location_address,location_latitude,location_longitude,
            to_char(timeline_start,'YYYY-MM-DD'),to_char(timeline_end,'YYYY-MM-DD'),
            people,label_ids
            FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&column, &item.as_uuid(), &number],
        )?;
    let previous = stored
        .as_ref()
        .and_then(|row| row.get::<_, Option<String>>(0));
    let previous_time = stored
        .as_ref()
        .and_then(|row| row.get::<_, Option<String>>(4));
    let previous_label = stored
        .as_ref()
        .and_then(|row| row.get::<_, Option<String>>(5));
    let previous_location = stored.as_ref().and_then(|row| {
        row.get::<_, Option<String>>(6)
            .zip(row.get::<_, Option<String>>(7))
            .zip(row.get::<_, Option<String>>(8))
            .map(|((address, latitude), longitude)| (address, latitude, longitude))
    });
    let previous_timeline = stored.as_ref().and_then(|row| {
        row.get::<_, Option<String>>(9)
            .zip(row.get::<_, Option<String>>(10))
    });
    let previous_voters = stored
        .as_ref()
        .and_then(|row| row.get::<_, Option<Vec<String>>>(11));
    let previous_options = stored
        .as_ref()
        .and_then(|row| row.get::<_, Option<Vec<String>>>(12));
    if kind == ColumnKind::Link
        && stored.is_some()
        && previous == value
        && previous_label.as_deref().unwrap_or("") == label.as_deref().unwrap_or("")
    {
        // Scalar comparison coalesces null/empty labels. Retain the original
        // physical label so a no-op cannot manufacture history or a row write.
        label = previous_label.clone();
    }
    if kind == ColumnKind::LongText
        && stored.is_some()
        && previous.as_deref().unwrap_or("") == value.as_deref().unwrap_or("")
    {
        value = previous.clone();
    }
    let (revision, stored_revision) = if stored.is_none()
        || previous != value
        || previous_time != time
        || previous_label != label
        || previous_location != location
        || previous_timeline != timeline
        || previous_voters != voters
        || previous_options != option_ids
    {
        let next: i64 = db.query_one("UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2 RETURNING revision",
            &[&board.as_uuid(),&item.as_uuid()])?.get(0);
        let stored_revision: i64 = if matches!(kind, ColumnKind::Number | ColumnKind::Rating)
            && let Some(stored) = stored.as_ref().filter(|stored| stored.get::<_, bool>(2))
        {
            // Match numeric property tracking: a spelling-only accepted change
            // does not issue a durable cell write or fire its row triggers.
            stored.get(1)
        } else {
            db.query_one("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,number_value,checked_value,revision,date_value,time_value,link_url,link_text,location_address,location_latitude,location_longitude,timeline_start,timeline_end,people,label_ids)
                VALUES($1,$2,$3,$6,CASE WHEN $6 IN ('text','long_text','extract_info','color_picker','email','phone','hour','country','world_clock','doc') THEN $4::text END,CASE WHEN $6 IN ('number','rating') THEN $4::text::numeric END,$7,$5,
                CASE WHEN $6 IN ('date','week') THEN $4::text::date END,$8::text::time,CASE WHEN $6='link' THEN $4::text END,$9,$10,$11,$12,
                CASE WHEN $6='timeline' THEN $13::text::date END,CASE WHEN $6='timeline' THEN $14::text::date END,$15,$16)
                ON CONFLICT(column_id,item_id) DO UPDATE SET text_value=excluded.text_value,number_value=excluded.number_value,
                checked_value=excluded.checked_value,date_value=excluded.date_value,time_value=excluded.time_value,
                link_url=excluded.link_url,link_text=excluded.link_text,location_address=excluded.location_address,
                location_latitude=excluded.location_latitude,location_longitude=excluded.location_longitude,
                timeline_start=excluded.timeline_start,timeline_end=excluded.timeline_end,people=excluded.people,label_ids=excluded.label_ids,revision=excluded.revision
                RETURNING revision",
                &[&board.as_uuid(),&column,&item.as_uuid(),&value,&next,&kind.as_str(),&checked,&time,&label,
                  &location.as_ref().map(|(address,_,_)| address),
                  &location.as_ref().map(|(_,latitude,_)| latitude),
                  &location.as_ref().map(|(_,_,longitude)| longitude),
                  &timeline.as_ref().map(|(start,_)| start),
                  &timeline.as_ref().map(|(_,end)| end),
                  &voters,
                  &option_ids])?.get(0)
        };
        db.execute(
            "INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4)
            ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision",
            &[
                &board.as_uuid(),
                &item.as_uuid(),
                &format!("cell:{column}"),
                &next,
            ],
        )?;
        (next, Some(stored_revision))
    } else {
        (revision, stored.as_ref().map(|row| row.get(1)))
    };
    Ok((
        TypedCell {
            column_id: column,
            item_id: item.as_uuid(),
            revision,
            value: scalar_value(
                kind,
                value,
                checked,
                time,
                label,
                location.clone(),
                timeline.clone(),
                voters.clone(),
                option_ids.clone(),
            ),
            stored_revision: if matches!(kind, ColumnKind::Number | ColumnKind::Rating) {
                stored_revision
            } else {
                None
            },
            created: stored.is_none(),
        },
        scalar_value(
            kind,
            previous,
            stored.as_ref().and_then(|row| row.get(3)),
            previous_time,
            previous_label,
            previous_location,
            previous_timeline,
            previous_voters,
            previous_options,
        ),
    ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "Reconstructs every scalar cell kind from its persisted projection columns"
)]
fn scalar_value(
    kind: ColumnKind,
    value: Option<String>,
    checked: Option<bool>,
    time: Option<String>,
    label: Option<String>,
    location: Option<(String, String, String)>,
    timeline: Option<(String, String)>,
    voters: Option<Vec<String>>,
    options: Option<Vec<String>>,
) -> CellValue {
    match kind {
        ColumnKind::Files | ColumnKind::ConnectBoards | ColumnKind::Dependency => {
            unreachable!("Attachments and relationships are not scalar cells")
        }
        ColumnKind::Text => CellValue::Text(value),
        ColumnKind::LongText => CellValue::LongText(value),
        ColumnKind::ExtractInfo => CellValue::ExtractInfo(value),
        ColumnKind::ColorPicker => CellValue::ColorPicker(value),
        ColumnKind::Hour => CellValue::Hour(value),
        ColumnKind::Link => CellValue::Link(value.map(|url| LinkValue::new(url, label))),
        ColumnKind::Email => CellValue::Email(value.map(|address| EmailValue::new(address, label))),
        ColumnKind::Phone => CellValue::Phone(value.map(|number| PhoneValue::new(number, label))),
        ColumnKind::Country => CellValue::Country(
            value
                .zip(label)
                .map(|(code, name)| CountryValue::new(code, name)),
        ),
        ColumnKind::Location => {
            CellValue::Location(location.map(|(address, latitude, longitude)| {
                LocationValue::new(address, latitude, longitude)
            }))
        }
        ColumnKind::Timeline => {
            CellValue::Timeline(timeline.map(|(start, end)| TimelineValue::new(start, end)))
        }
        ColumnKind::WorldClock => CellValue::WorldClock(value),
        ColumnKind::Doc => {
            if value.is_some() || label.is_some() {
                CellValue::Doc(Some(DocValue::new(
                    label.unwrap_or_default(),
                    value.unwrap_or_default(),
                )))
            } else {
                CellValue::Doc(None)
            }
        }
        ColumnKind::Vote => CellValue::Vote(voters.map(VoteValue::new)),
        ColumnKind::People => CellValue::People(voters.map(PeopleValue::new)),
        ColumnKind::Dropdown => CellValue::Dropdown(
            options
                .map(DropdownValue::new)
                .filter(|value| !value.label_ids().is_empty()),
        ),
        ColumnKind::Tags => {
            CellValue::Tags(options.filter(|tags| !tags.is_empty()).map(TagsValue::new))
        }
        ColumnKind::ItemId => unreachable!(),
        ColumnKind::CreationLog
        | ColumnKind::LastUpdated
        | ColumnKind::AutoNumber
        | ColumnKind::ProgressTracking
        | ColumnKind::Formula
        | ColumnKind::Mirror
        | ColumnKind::TimeTracking
        | ColumnKind::Button => {
            unreachable!()
        }
        ColumnKind::Number => CellValue::Number(value),
        ColumnKind::Rating => CellValue::Rating(value),
        ColumnKind::Checkbox => CellValue::Checkbox(checked),
        ColumnKind::Date => CellValue::Date(value.map(|date| DateValue::new(date, time))),
        ColumnKind::Week => CellValue::Week(value),
        ColumnKind::Status => CellValue::Status(value),
    }
}

fn validate_tags(tags: &[String]) -> Result<(), ColumnError> {
    let mut seen = HashSet::new();
    if tags.len() > 250
        || tags.iter().any(|tag| {
            tag.trim().is_empty()
                || tag.encode_utf16().count() > 100
                || tag != tag.trim()
                || tag.starts_with('#')
                || tag.chars().any(char::is_control)
                || !seen.insert(ordinal_ignore_case_key(tag))
        })
    {
        return Err(ColumnError::TagsFormat);
    }
    Ok(())
}

// OrdinalIgnoreCase uses simple invariant uppercase, never expansions (ß != ss)
// or non-ASCII-to-ASCII compatibility folding (ı != i, ſ != s).
fn ordinal_ignore_case_key(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            // Rust's full uppercase expands Greek prosgegrammeni; ordinal casing
            // uses their single precomposed uppercase forms instead.
            let simple = match ch {
                '\u{1f80}'..='\u{1f87}' | '\u{1f90}'..='\u{1f97}' | '\u{1fa0}'..='\u{1fa7}' => {
                    char::from_u32(ch as u32 + 8)
                }
                '\u{1fb3}' => Some('\u{1fbc}'),
                '\u{1fc3}' => Some('\u{1fcc}'),
                '\u{1ff3}' => Some('\u{1ffc}'),
                _ => None,
            };
            if let Some(simple) = simple {
                return simple;
            }
            let mut uppercase = ch.to_uppercase();
            let first = uppercase.next().unwrap_or(ch);
            if uppercase.next().is_none() && first.is_ascii() == ch.is_ascii() {
                first
            } else {
                ch
            }
        })
        .collect()
}

/// Read suggestions only from the already-authorized board scope supplied by the host.
pub fn list_tags(
    db: &mut impl GenericClient,
    visible_boards: &[Uuid],
    query: &str,
) -> Result<Vec<String>, ColumnError> {
    if query.encode_utf16().count() > 100 {
        return Err(ColumnError::TagsFormat);
    }
    Ok(db
        .query(
            "SELECT min(tag) FROM item_cells c
         JOIN board_items i ON (i.board_id,i.id)=(c.board_id,c.item_id) AND i.state=0
         JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active
         JOIN board_columns col ON (col.board_id,col.id)=(c.board_id,c.column_id)
              AND col.kind='tags' AND col.state=0
         CROSS JOIN LATERAL unnest(c.label_ids) tag
         WHERE c.board_id=ANY($1) AND strpos(lower(tag),lower($2))>0
         GROUP BY lower(tag) ORDER BY lower(tag) LIMIT 50",
            &[&visible_boards, &query],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect())
}

fn validate_date(db: &mut impl GenericClient, value: &DateValue) -> Result<(), ColumnError> {
    if !valid_date(&value.date) || value.time.as_deref().is_some_and(|time| !valid_time(time)) {
        return Err(ColumnError::Invalid);
    }
    let error: Option<String> = db
        .query_one(
            "SELECT boardcraft_date_time_error($1::text::date,$2::text::time)",
            &[&value.date, &value.time],
        )?
        .get(0);
    match error.as_deref() {
        Some("clock") => Err(ColumnError::DateClock),
        Some("range") => Err(ColumnError::DateRange),
        Some(_) => Err(ColumnError::Invalid),
        None => Ok(()),
    }
}

/// Automatic effects use the enclosing accepted item revision and transaction.
pub(crate) fn set_date_automatic(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    revision: i64,
    value: &DateValue,
) -> Result<bool, ColumnError> {
    validate_date(db, value)?;
    db.query_opt("SELECT id FROM board_columns WHERE board_id=$1 AND id=$2 AND kind='date' AND state=0 FOR SHARE",
        &[&board.as_uuid(),&column])?.ok_or(ColumnError::Missing)?;
    let created = db
        .query_opt(
            "SELECT 1 FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&column, &item.as_uuid()],
        )?
        .is_none();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,date_value,time_value,revision)
        VALUES($1,$2,$3,'date',$4::text::date,$5::text::time,$6)
        ON CONFLICT(column_id,item_id) DO UPDATE SET date_value=excluded.date_value,time_value=excluded.time_value,revision=excluded.revision",
        &[&board.as_uuid(),&column,&item.as_uuid(),&value.date,&value.time,&revision])?;
    db.execute(
        "INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4)
        ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision",
        &[
            &board.as_uuid(),
            &item.as_uuid(),
            &format!("cell:{column}"),
            &revision,
        ],
    )?;
    Ok(created)
}

pub(crate) fn valid_date(value: &str) -> bool {
    if value.len() != 10
        || !value.bytes().enumerate().all(|(ix, b)| {
            if ix == 4 || ix == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let year: u32 = value[..4].parse().unwrap();
    let month: u32 = value[5..7].parse().unwrap();
    let day: u32 = value[8..].parse().unwrap();
    let maximum = match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    year > 0 && day > 0 && day <= maximum
}

fn valid_time(value: &str) -> bool {
    value.len() == 8
        && value.bytes().enumerate().all(|(ix, b)| {
            if ix == 2 || ix == 5 {
                b == b':'
            } else {
                b.is_ascii_digit()
            }
        })
        && value[..2].parse::<u32>().unwrap() < 24
        && value[3..5].parse::<u32>().unwrap() < 60
        && value[6..].parse::<u32>().unwrap() < 60
}

/// The application's decimal has a 96-bit coefficient and a scale from zero through 28.
/// Discard only redundant trailing zeroes when that representation requires it.
/// Parsing through a float or PostgreSQL rounding would silently change accepted digits.
pub(crate) fn exact_number(source: &str) -> Option<String> {
    const MAX: u128 = 79_228_162_514_264_337_593_543_950_335;
    if source.is_empty() || source.len() > 10_000 {
        return None;
    }
    let negative = source.starts_with('-');
    let unsigned = source.strip_prefix(['+', '-']).unwrap_or(source);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{whole}{fraction}");
    let mut coefficient = digits.trim_start_matches('0');
    let mut scale = fraction.len();
    if coefficient.is_empty() {
        return Some(if scale == 0 {
            "0".into()
        } else {
            format!("0.{}", "0".repeat(scale.min(28)))
        });
    }
    loop {
        if scale <= 28 && coefficient.parse::<u128>().is_ok_and(|value| value <= MAX) {
            break;
        }
        if scale == 0 || !coefficient.ends_with('0') {
            return None;
        }
        coefficient = &coefficient[..coefficient.len() - 1];
        scale -= 1;
    }
    let mut value = if scale == 0 {
        coefficient.to_owned()
    } else if coefficient.len() <= scale {
        format!("0.{}{coefficient}", "0".repeat(scale - coefficient.len()))
    } else {
        let split = coefficient.len() - scale;
        format!("{}.{}", &coefficient[..split], &coefficient[split..])
    };
    if negative {
        value.insert(0, '-');
    }
    Some(value)
}

/// Location cells and maps admit the same exact decimal coordinate strings.
pub(crate) fn valid_location_coordinate(value: &str, maximum: &str) -> bool {
    value.len() <= 40
        && value == value.trim()
        && exact_number(value).is_some_and(|number| decimal_within(&number, maximum))
}

/// Compare an exact decimal's magnitude without rounding through a float.
fn decimal_within(value: &str, maximum: &str) -> bool {
    let value = value.strip_prefix('-').unwrap_or(value);
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let (bound_whole, bound_fraction) = maximum.split_once('.').unwrap_or((maximum, ""));
    let whole = whole.trim_start_matches('0');
    let bound_whole = bound_whole.trim_start_matches('0');
    if whole.len() != bound_whole.len() {
        return whole.len() < bound_whole.len();
    }
    if whole != bound_whole {
        return whole < bound_whole;
    }
    let length = fraction.len().max(bound_fraction.len());
    let fraction = format!("{fraction:0<length$}");
    let bound_fraction = format!("{bound_fraction:0<length$}");
    fraction <= bound_fraction
}

/// Distinguish Decimal.TryParse rounding from the exact-preservation failure.
pub(super) fn number_can_round(source: &str) -> bool {
    const MAX: u128 = 79_228_162_514_264_337_593_543_950_335;
    if source.is_empty() || source.len() > 10_000 {
        return false;
    }
    let unsigned = source.strip_prefix(['+', '-']).unwrap_or(source);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return true;
    }
    let mut scale = fraction.len().min(28);
    loop {
        let discard = fraction.len() - scale;
        let keep = digits.len().saturating_sub(discard);
        // More than 29 integer coefficient digits cannot fit System.Decimal.
        if keep <= 29 {
            let mut coefficient = if keep == 0 {
                0
            } else {
                digits[..keep].parse::<u128>().unwrap()
            };
            let round_up = if discard == 0 || discard > digits.len() {
                false
            } else {
                let removed = &digits.as_bytes()[keep..];
                removed[0] > b'5'
                    || removed[0] == b'5'
                        && (removed[1..].iter().any(|digit| *digit != b'0') || coefficient % 2 == 1)
            };
            coefficient += u128::from(round_up);
            if coefficient <= MAX {
                return true;
            }
        }
        if scale == 0 {
            return false;
        }
        scale -= 1;
    }
}

pub(super) fn disable_column_rules(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    reason: &str,
) -> Result<(), ColumnError> {
    crate::automation::disable_dependencies(db, board, &column.to_string(), reason).map_err(|e| {
        match e {
            crate::automation::StoreError::Database(e) => ColumnError::Database(e),
            _ => ColumnError::HistoryEncoding,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{exact_number, number_can_round};

    #[test]
    fn tags_validate_ordinal_case_without_compatibility_or_expansion_folding() {
        for tags in [vec!["Alpha", "ALPHA"], vec!["σ", "ς"], vec!["ᾀ", "ᾈ"]] {
            let tags: Vec<String> = tags.into_iter().map(str::to_owned).collect();
            assert!(matches!(
                super::validate_tags(&tags),
                Err(super::ColumnError::TagsFormat)
            ));
        }
        let distinct: Vec<String> = ["ß", "ss", "ı", "i", "ſ", "s"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert!(super::validate_tags(&distinct).is_ok());
        assert!(super::validate_tags(&["😀".repeat(50)]).is_ok());
        assert!(super::validate_tags(&["😀".repeat(51)]).is_err());
    }

    #[test]
    fn numbers_keep_every_digit_and_representable_scale() {
        for (source, expected) in [
            ("+001.2300", "1.2300"),
            ("-.50", "-0.50"),
            ("1.", "1"),
            ("9007199254740993", "9007199254740993"),
            (
                "79228162514264337593543950335",
                "79228162514264337593543950335",
            ),
            (
                "79228162514264337593543950335.000",
                "79228162514264337593543950335",
            ),
            (
                "0.1234567890123456789012345678",
                "0.1234567890123456789012345678",
            ),
            (
                "0.0000000000000000000000000001",
                "0.0000000000000000000000000001",
            ),
            (
                "1.00000000000000000000000000000",
                "1.0000000000000000000000000000",
            ),
            (
                "-0.000000000000000000000000000000000",
                "0.0000000000000000000000000000",
            ),
        ] {
            assert_eq!(exact_number(source).as_deref(), Some(expected), "{source}");
        }
        assert_eq!(
            exact_number(&format!("{}1", "0".repeat(9_999))),
            Some("1".into())
        );
    }

    #[test]
    fn numbers_reject_rounding_overflow_and_non_decimal_syntax() {
        for source in [
            "",
            ".",
            "+",
            "--1",
            "1.2.3",
            "1e3",
            "1,234",
            " 1",
            "1 ",
            "NaN",
            "Infinity",
            "١",
            "79228162514264337593543950336",
            "0.00000000000000000000000000001",
            "-1.00000000000000000000000000001",
            "1.1234567890123456789012345678901",
        ] {
            assert_eq!(exact_number(source), None, "{source}");
        }
        assert_eq!(exact_number(&format!("{}1", "0".repeat(10_000))), None);
    }

    #[test]
    fn number_errors_distinguish_rounding_from_invalid_format_or_overflow() {
        for source in [
            "0.00000000000000000000000000001",
            "-1.00000000000000000000000000001",
            "1.1234567890123456789012345678901",
            "79228162514264337593543950335.4",
            "0.99999999999999999999999999999",
        ] {
            assert_eq!(exact_number(source), None);
            assert!(number_can_round(source), "{source}");
        }
        for source in [
            "",
            ".",
            "1e3",
            "1,234",
            " 1",
            "NaN",
            "79228162514264337593543950336",
            "79228162514264337593543950335.5",
        ] {
            assert_eq!(exact_number(source), None);
            assert!(!number_can_round(source), "{source}");
        }
    }
}
