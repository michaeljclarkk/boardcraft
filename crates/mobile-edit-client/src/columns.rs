//! Typed column snapshots and scalar cell writes shared by native and browser clients.
use crate::{EditError, UserWeekStart};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Files,
    Text,
    LongText,
    Status,
    Number,
    Rating,
    ColorPicker,
    Checkbox,
    Date,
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
    #[serde(alias = "EXTRACT_INFO")]
    ExtractInfo,
    Button,
    People,
    Dropdown,
    Tags,
    ConnectBoards,
    #[serde(alias = "DEPENDENCY")]
    Dependency,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct DateValue {
    pub date: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub time: Option<String>,
}

impl DateValue {
    pub fn new(date: String, time: Option<String>) -> Self {
        Self { date, time }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct LinkValue {
    url: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct EmailValue {
    address: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct PhoneValue {
    number: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct VoteValue {
    voters: Vec<String>,
    checked: bool,
}

impl VoteValue {
    pub fn new(voters: Vec<String>, checked: bool) -> Self {
        Self { voters, checked }
    }

    pub fn voters(&self) -> &[String] {
        &self.voters
    }

    pub fn checked(&self) -> bool {
        self.checked
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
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

/// Selected option ids for a Dropdown cell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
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

/// One configured option on a Dropdown column.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct DropdownOption {
    pub id: String,
    pub name: String,
    pub color: String,
    pub position: i64,
    pub archived: bool,
}

impl DropdownOption {
    pub fn new(id: String, name: String, color: String, position: i64, archived: bool) -> Self {
        Self {
            id,
            name,
            color,
            position,
            archived,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserDateFormat {
    #[default]
    DayFirst,
    MonthFirst,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserTimeFormat {
    TwelveHour,
    #[default]
    TwentyFourHour,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct UserPresentation {
    pub revision: i64,
    pub date_format: UserDateFormat,
    pub time_format: UserTimeFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    calendar_today: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    calendar_week_start: Option<UserWeekStart>,
}

impl UserPresentation {
    pub fn new(revision: i64, date_format: UserDateFormat, time_format: UserTimeFormat) -> Self {
        Self {
            revision,
            date_format,
            time_format,
            calendar_today: None,
            calendar_week_start: None,
        }
    }

    pub fn with_calendar_today(mut self, today: String) -> Self {
        self.calendar_today = Some(today);
        self
    }

    pub fn calendar_today(&self) -> Option<&str> {
        self.calendar_today.as_deref()
    }

    pub fn with_calendar_week_start(mut self, week_start: UserWeekStart) -> Self {
        self.calendar_week_start = Some(week_start);
        self
    }

    pub fn calendar_week_start(&self) -> Option<UserWeekStart> {
        self.calendar_week_start
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
        Self {
            text: "Click me".into(),
            color: "#0073ea".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoNumberSettings {
    pub across_board: bool,
    pub descending: bool,
    pub prefix: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressTrackingSettings {
    pub sources: Vec<ProgressWeight>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressWeight {
    pub column_id: String,
    pub basis_points: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusCompletionLabel {
    pub key: String,
    pub label: String,
    pub is_done: bool,
    /// 0 active, 1 archived, 2 deleted.
    #[serde(default)]
    pub state: i16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormulaScope {
    #[default]
    AllItems,
    ParentItems,
    Subitems,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormulaSettings {
    pub expression: String,
    pub scope: FormulaScope,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormulaValue {
    pub number_text: Option<String>,
    pub error: Option<String>,
    pub applicable: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractionMode {
    #[default]
    #[serde(alias = "NAMED_FIELD")]
    NamedField,
    #[serde(alias = "EMAIL")]
    Email,
    #[serde(alias = "PHONE")]
    Phone,
    #[serde(alias = "URL")]
    Url,
    #[serde(alias = "NUMBER")]
    Number,
    #[serde(alias = "DATE")]
    Date,
    #[serde(alias = "AI")]
    Ai,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractionSettings {
    /// The nil UUID identifies the board's built-in Item name field.
    pub source_column_id: Uuid,
    pub mode: ExtractionMode,
    pub instructions: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractionAvailability {
    pub ai_configured: bool,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractionRequest {
    pub expected_revision: i64,
    pub expected_column_revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveExtractedValue {
    pub expected_revision: i64,
    pub expected_column_revision: i64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractionResult {
    pub text: String,
    pub found: bool,
    pub item_revision: i64,
    pub column_revision: i64,
    pub source_name: String,
}

impl ExtractionResult {
    pub fn checked(self, input: &ExtractionRequest) -> Result<Self, ExtractionError> {
        if self.item_revision != input.expected_revision
            || self.column_revision != input.expected_column_revision
            || self.found == self.text.is_empty()
        {
            return Err(EditError::Transport.into());
        }
        Ok(self)
    }
}

impl SaveExtractedValue {
    pub fn checked_cell(
        &self,
        item: Uuid,
        column: Uuid,
        cell: TypedCell,
    ) -> Result<TypedCell, ExtractionError> {
        let cell = cell.checked()?;
        if cell.item_id != item
            || cell.column_id != column
            || cell.revision < self.expected_revision
            || cell.value.kind() != ColumnKind::ExtractInfo
        {
            return Err(EditError::Transport.into());
        }
        Ok(cell)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtractionError {
    Edit(EditError),
    Rejected(String),
    Conflict(String),
}

impl From<EditError> for ExtractionError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeTrackingValue {
    #[serde(deserialize_with = "deserialize_tracked_seconds")]
    pub completed_seconds: i64,
    pub running_since: Option<String>,
    pub running_id: Option<Uuid>,
}

fn deserialize_tracked_seconds<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Seconds {
        Integer(i64),
        DecimalText(String),
    }
    match Seconds::deserialize(d)? {
        Seconds::Integer(value) => Ok(value),
        Seconds::DecimalText(value) => value.parse().map_err(de::Error::custom),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeSessionAction {
    Start,
    Stop,
    Add,
    Edit,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeTimeSession {
    pub session_id: Uuid,
    pub action: TimeSessionAction,
    #[serde(default)]
    pub expected_revision: i64,
    pub start: Option<String>,
    pub end: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackedSession {
    pub id: Uuid,
    pub actor_id: Uuid,
    pub actor_name: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub revision: i64,
    pub edited: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackedHistory {
    pub sessions: Vec<TrackedSession>,
    pub has_more: bool,
}

impl TrackedHistory {
    pub fn checked(self) -> Result<Self, EditError> {
        let mut ids = HashSet::new();
        if self.sessions.len() > 50
            || (self.has_more && self.sessions.len() != 50)
            || self.sessions.iter().any(|session| {
                session.id.is_nil()
                    || !ids.insert(session.id)
                    || session.actor_id.is_nil()
                    || session.revision < 0
                    || session.started_at.is_empty()
                    || session.ended_at.as_deref() == Some("")
            })
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimeSessionOutcome {
    Accepted(TypedCell),
    Rejected(String),
}

impl<'de> Deserialize<'de> for TimeSessionOutcome {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        TypedCell::deserialize(d)?
            .checked()
            .map(Self::Accepted)
            .map_err(|_| de::Error::custom("invalid accepted Time tracking cell"))
    }
}

impl TimeSessionOutcome {
    pub fn checked(self, item: Uuid, column: Uuid) -> Result<Self, EditError> {
        if let Self::Accepted(cell) = &self
            && (cell.item_id != item
                || cell.column_id != column
                || cell.value.kind() != ColumnKind::TimeTracking)
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MirrorNumbers {
    #[default]
    Sum,
    Average,
    Minimum,
    Maximum,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MirrorSettings {
    pub connection_column_id: Uuid,
    pub targets: Vec<MirrorTarget>,
    pub numbers: MirrorNumbers,
    pub done_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MirrorTarget {
    pub board_id: Uuid,
    pub column_id: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MirrorValue {
    pub kind: Option<ColumnKind>,
    pub values: Vec<MirroredValue>,
    pub number_result: Option<String>,
    pub done_only: bool,
    pub issue: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MirroredValue {
    pub item_id: Uuid,
    pub board_id: Uuid,
    pub item_name: String,
    pub column_id: Uuid,
    pub text: Option<String>,
    pub color: Option<String>,
    pub done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MirrorBoardChoice {
    pub id: Uuid,
    pub name: String,
    pub columns: Vec<MirrorColumnChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MirrorColumnChoice {
    pub id: Uuid,
    pub name: String,
    pub kind: ColumnKind,
}

fn mirror_source_kind(kind: ColumnKind) -> bool {
    matches!(
        kind,
        ColumnKind::Text | ColumnKind::Number | ColumnKind::Date | ColumnKind::Status
    )
}

pub fn checked_mirror_choices(
    choices: Vec<MirrorBoardChoice>,
) -> Result<Vec<MirrorBoardChoice>, EditError> {
    let mut boards = HashSet::new();
    if choices.len() > 50
        || choices.iter().any(|board| {
            let mut columns = HashSet::new();
            board.id.is_nil()
                || !boards.insert(board.id)
                || board.columns.iter().any(|column| {
                    column.id.is_nil()
                        || !columns.insert(column.id)
                        || !mirror_source_kind(column.kind)
                })
        })
    {
        return Err(EditError::Transport);
    }
    Ok(choices)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonOutcome {
    Succeeded,
    ConditionNotMet,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardColumn {
    pub id: Uuid,
    pub title: String,
    pub kind: ColumnKind,
    pub position: i64,
    pub width: i64,
    pub revision: i64,
    #[serde(default)]
    pub legacy_field: Option<String>,
    #[serde(default)]
    pub is_imported_connection: bool,
    /// Configured options for Dropdown columns; empty/absent for other kinds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<DropdownOption>,
    #[serde(default)]
    pub connection_config: Option<crate::ConnectionConfig>,
    #[serde(default)]
    pub connected_boards: Vec<crate::ConnectionBoardChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<ButtonColumnSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_number: Option<AutoNumberSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_tracking: Option<ProgressTrackingSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status_completion: Vec<StatusCompletionLabel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<FormulaSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<MirrorSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extraction: Option<ExtractionSettings>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum CellValue {
    Files(u64),
    Text(Option<String>),
    LongText(Option<String>),
    Status(Option<String>),
    Number(Option<String>),
    Rating(Option<String>),
    ColorPicker(Option<String>),
    Checkbox(Option<bool>),
    Date(Option<DateValue>),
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
    ExtractInfo(Option<String>),
    Button(String),
    People(Option<PeopleValue>),
    Dropdown(Option<DropdownValue>),
    Tags(Option<TagsValue>),
    ConnectBoards(crate::ConnectionCell),
    Dependency(crate::ConnectionCell),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemAuditStamp {
    pub actor_id: Option<Uuid>,
    pub actor_name: String,
    pub at: String,
    pub local_date: String,
    pub local_time: String,
}

impl<'de> Deserialize<'de> for CellValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Payload {
            Unsigned(u64),
            Text(String),
            Checkbox(bool),
            Date(DateValue),
            Link(LinkValue),
            Email(EmailValue),
            Phone(PhoneValue),
            Country(CountryValue),
            Location(LocationValue),
            Timeline(TimelineValue),
            Doc(DocValue),
            Vote(VoteValue),
            Audit(ItemAuditStamp),
            Formula(FormulaValue),
            Mirror(MirrorValue),
            TimeTracking(TimeTrackingValue),
            People(PeopleValue),
            Dropdown(DropdownValue),
            Tags(TagsValue),
            ConnectBoards(crate::ConnectionCell),
            Null(()),
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            kind: ColumnKind,
            value: Payload,
        }
        let value = Wire::deserialize(deserializer)?;
        match (value.kind, value.value) {
            (ColumnKind::ConnectBoards, Payload::ConnectBoards(value)) => {
                Ok(Self::ConnectBoards(value))
            }
            (ColumnKind::Dependency, Payload::ConnectBoards(value)) => Ok(Self::Dependency(value)),
            (ColumnKind::Files, Payload::Unsigned(value)) => Ok(Self::Files(value)),
            (ColumnKind::ProgressTracking, Payload::Unsigned(value)) if value <= 10_000 => {
                Ok(Self::ProgressTracking(value as u16))
            }
            (ColumnKind::Formula, Payload::Formula(value)) => Ok(Self::Formula(value)),
            (ColumnKind::Mirror, Payload::Mirror(value)) => Ok(Self::Mirror(value)),
            (ColumnKind::TimeTracking, Payload::TimeTracking(value)) => {
                Ok(Self::TimeTracking(value))
            }
            (ColumnKind::ExtractInfo, Payload::Text(value)) => Ok(Self::ExtractInfo(Some(value))),
            (ColumnKind::ExtractInfo, Payload::Null(())) => Ok(Self::ExtractInfo(None)),
            (ColumnKind::Text, Payload::Text(value)) => Ok(Self::Text(Some(value))),
            (ColumnKind::LongText, Payload::Text(value)) => Ok(Self::LongText(Some(value))),
            (ColumnKind::Status, Payload::Text(value)) => Ok(Self::Status(Some(value))),
            (ColumnKind::Number, Payload::Text(value)) => Ok(Self::Number(Some(value))),
            (ColumnKind::Rating, Payload::Text(value)) => Ok(Self::Rating(Some(value))),
            (ColumnKind::ColorPicker, Payload::Text(value)) => Ok(Self::ColorPicker(Some(value))),
            (ColumnKind::Checkbox, Payload::Checkbox(value)) => Ok(Self::Checkbox(Some(value))),
            (ColumnKind::Date, Payload::Date(value)) => Ok(Self::Date(Some(value))),
            (ColumnKind::Link, Payload::Link(value)) => Ok(Self::Link(Some(value))),
            (ColumnKind::Email, Payload::Email(value)) => Ok(Self::Email(Some(value))),
            (ColumnKind::Phone, Payload::Phone(value)) => Ok(Self::Phone(Some(value))),
            (ColumnKind::Country, Payload::Country(value)) => Ok(Self::Country(Some(value))),
            (ColumnKind::Hour, Payload::Text(value)) => Ok(Self::Hour(Some(value))),
            (ColumnKind::Week, Payload::Text(value)) => Ok(Self::Week(Some(value))),
            (ColumnKind::Location, Payload::Location(value)) => Ok(Self::Location(Some(value))),
            (ColumnKind::Timeline, Payload::Timeline(value)) => Ok(Self::Timeline(Some(value))),
            (ColumnKind::WorldClock, Payload::Text(value)) => Ok(Self::WorldClock(Some(value))),
            (ColumnKind::Doc, Payload::Doc(value)) => Ok(Self::Doc(Some(value))),
            (ColumnKind::Vote, Payload::Vote(value)) => Ok(Self::Vote(Some(value))),
            (ColumnKind::People, Payload::People(value)) => Ok(Self::People(Some(value))),
            (ColumnKind::Dropdown, Payload::Dropdown(value)) => Ok(Self::Dropdown(Some(value))),
            (ColumnKind::Tags, Payload::Tags(value)) => Ok(Self::Tags(Some(value))),
            (ColumnKind::ItemId, Payload::Text(value)) => Ok(Self::ItemId(value)),
            (ColumnKind::CreationLog, Payload::Audit(value)) => Ok(Self::CreationLog(value)),
            (ColumnKind::LastUpdated, Payload::Audit(value)) => Ok(Self::LastUpdated(value)),
            (ColumnKind::CreationLog, Payload::Text(value)) => {
                Ok(Self::CreationLog(ItemAuditStamp {
                    actor_name: value,
                    ..Default::default()
                }))
            }
            (ColumnKind::LastUpdated, Payload::Text(value)) => {
                Ok(Self::LastUpdated(ItemAuditStamp {
                    actor_name: value,
                    ..Default::default()
                }))
            }
            (ColumnKind::AutoNumber, Payload::Text(value)) => Ok(Self::AutoNumber(value)),
            (ColumnKind::Button, Payload::Text(value)) => Ok(Self::Button(value)),
            (ColumnKind::Text, Payload::Null(())) => Ok(Self::Text(None)),
            (ColumnKind::LongText, Payload::Null(())) => Ok(Self::LongText(None)),
            (ColumnKind::Status, Payload::Null(())) => Ok(Self::Status(None)),
            (ColumnKind::Number, Payload::Null(())) => Ok(Self::Number(None)),
            (ColumnKind::Rating, Payload::Null(())) => Ok(Self::Rating(None)),
            (ColumnKind::ColorPicker, Payload::Null(())) => Ok(Self::ColorPicker(None)),
            (ColumnKind::Checkbox, Payload::Null(())) => Ok(Self::Checkbox(None)),
            (ColumnKind::Date, Payload::Null(())) => Ok(Self::Date(None)),
            (ColumnKind::Link, Payload::Null(())) => Ok(Self::Link(None)),
            (ColumnKind::Email, Payload::Null(())) => Ok(Self::Email(None)),
            (ColumnKind::Phone, Payload::Null(())) => Ok(Self::Phone(None)),
            (ColumnKind::Country, Payload::Null(())) => Ok(Self::Country(None)),
            (ColumnKind::Week, Payload::Null(())) => Ok(Self::Week(None)),
            (ColumnKind::Location, Payload::Null(())) => Ok(Self::Location(None)),
            (ColumnKind::Timeline, Payload::Null(())) => Ok(Self::Timeline(None)),
            (ColumnKind::WorldClock, Payload::Null(())) => Ok(Self::WorldClock(None)),
            (ColumnKind::Doc, Payload::Null(())) => Ok(Self::Doc(None)),
            (ColumnKind::Vote, Payload::Null(())) => Ok(Self::Vote(None)),
            (ColumnKind::People, Payload::Null(())) => Ok(Self::People(None)),
            (ColumnKind::Dropdown, Payload::Null(())) => Ok(Self::Dropdown(None)),
            (ColumnKind::Tags, Payload::Null(())) => Ok(Self::Tags(None)),
            (ColumnKind::Hour, Payload::Null(())) => Ok(Self::Hour(None)),
            _ => Err(serde::de::Error::custom("value does not match column kind")),
        }
    }
}

impl CellValue {
    pub fn kind(&self) -> ColumnKind {
        match self {
            Self::ConnectBoards(_) => ColumnKind::ConnectBoards,
            Self::Dependency(_) => ColumnKind::Dependency,
            Self::Files(_) => ColumnKind::Files,
            Self::Text(_) => ColumnKind::Text,
            Self::LongText(_) => ColumnKind::LongText,
            Self::Status(_) => ColumnKind::Status,
            Self::Number(_) => ColumnKind::Number,
            Self::Rating(_) => ColumnKind::Rating,
            Self::ColorPicker(_) => ColumnKind::ColorPicker,
            Self::Checkbox(_) => ColumnKind::Checkbox,
            Self::Date(_) => ColumnKind::Date,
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
            Self::ExtractInfo(_) => ColumnKind::ExtractInfo,
            Self::Button(_) => ColumnKind::Button,
            Self::People(_) => ColumnKind::People,
            Self::Dropdown(_) => ColumnKind::Dropdown,
            Self::Tags(_) => ColumnKind::Tags,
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
            | Self::Status(value)
            | Self::Number(value)
            | Self::Rating(value)
            | Self::Hour(value)
            | Self::ColorPicker(value) => value.as_deref(),
            Self::Checkbox(value) => value.map(|checked| if checked { "true" } else { "false" }),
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
            Self::ItemId(value) => Some(value.as_str()),
            Self::CreationLog(value) | Self::LastUpdated(value) => Some(&value.actor_name),
            Self::AutoNumber(value) => Some(value.as_str()),
            Self::ProgressTracking(_) => None,
            Self::Formula(value) => value.number_text.as_deref(),
            Self::Mirror(value) => value
                .number_result
                .as_deref()
                .or_else(|| value.values.first().and_then(|value| value.text.as_deref())),
            Self::TimeTracking(_) => None,
            Self::ExtractInfo(value) => value.as_deref(),
            Self::Button(value) => Some(value.as_str()),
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

    /// Read canonical accepted stars without changing the stored decimal scale.
    pub fn rating_stars(&self) -> Option<u8> {
        match self {
            Self::Rating(Some(value)) => valid_rating_stars(value),
            _ => None,
        }
    }

    /// Read an accepted six-digit hex color without trimming or changing case.
    pub fn color_hex(&self) -> Option<&str> {
        match self {
            Self::ColorPicker(Some(value)) if valid_color_hex(value) => Some(value.as_str()),
            _ => None,
        }
    }
}

/// Sum accepted plain decimal strings without rounding or a fixed aggregate limit.
/// The result retains the greatest fractional scale, including when it is zero.
pub fn sum_number_texts<'a>(values: impl IntoIterator<Item = &'a str>) -> String {
    let mut total = vec![0u8]; // Least significant digit first.
    let mut negative = false;
    let mut scale = 0;
    for value in values {
        let (value_negative, value) = value
            .strip_prefix('-')
            .map_or((false, value), |value| (true, value));
        let value_scale = value.split_once('.').map_or(0, |(_, part)| part.len());
        let mut digits: Vec<_> = value
            .bytes()
            .rev()
            .filter(|byte| *byte != b'.')
            .map(|byte| byte - b'0')
            .collect();
        if value_scale > scale {
            total.splice(0..0, std::iter::repeat_n(0, value_scale - scale));
            scale = value_scale;
        } else {
            digits.splice(0..0, std::iter::repeat_n(0, scale - value_scale));
        }
        while digits.len() > 1 && digits.last() == Some(&0) {
            digits.pop();
        }
        while total.len() > 1 && total.last() == Some(&0) {
            total.pop();
        }
        if negative == value_negative {
            let length = total.len().max(digits.len());
            total.resize(length, 0);
            let mut carry = 0;
            for (index, digit) in total.iter_mut().enumerate() {
                let sum = *digit + digits.get(index).copied().unwrap_or(0) + carry;
                *digit = sum % 10;
                carry = sum / 10;
            }
            if carry > 0 {
                total.push(carry);
            }
        } else {
            if total
                .len()
                .cmp(&digits.len())
                .then_with(|| total.iter().rev().cmp(digits.iter().rev()))
                == std::cmp::Ordering::Less
            {
                std::mem::swap(&mut total, &mut digits);
                negative = value_negative;
            }
            let mut borrow = 0i8;
            for (index, digit) in total.iter_mut().enumerate() {
                let difference =
                    *digit as i8 - digits.get(index).copied().unwrap_or(0) as i8 - borrow;
                *digit = difference.rem_euclid(10) as u8;
                borrow = i8::from(difference < 0);
            }
        }
        while total.len() > 1 && total.last() == Some(&0) {
            total.pop();
        }
        if total == [0] {
            negative = false;
        }
    }
    total.resize(total.len().max(scale + 1), 0);
    let mut result: String = total
        .iter()
        .rev()
        .map(|digit| char::from(b'0' + digit))
        .collect();
    if scale > 0 {
        result.insert(result.len() - scale, '.');
    }
    if negative {
        result.insert(0, '-');
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypedCell {
    pub column_id: Uuid,
    pub item_id: Uuid,
    pub revision: i64,
    pub value: CellValue,
}

impl TypedCell {
    pub fn checked(self) -> Result<Self, EditError> {
        if self.is_valid() {
            Ok(self)
        } else {
            Err(EditError::Transport)
        }
    }

    fn is_valid(&self) -> bool {
        !self.column_id.is_nil()
            && !self.item_id.is_nil()
            && self.revision > 0
            && match &self.value {
                CellValue::ConnectBoards(value) | CellValue::Dependency(value) => {
                    value.item_revision == self.revision && value.clone().checked().is_ok()
                }
                CellValue::Number(Some(value)) => valid_number_text(value),
                CellValue::ExtractInfo(Some(value)) => value.encode_utf16().count() <= 100_000,
                CellValue::Rating(Some(value)) => valid_rating_stars(value).is_some(),
                CellValue::ColorPicker(Some(value)) => valid_color_hex(value),
                CellValue::Date(Some(value)) => valid_date_value(value),
                CellValue::Hour(Some(value)) => valid_hour(value),
                CellValue::Link(Some(value)) => valid_link_value(value),
                CellValue::Email(Some(value)) => {
                    !value.address().is_empty()
                        && value.address().encode_utf16().count() <= 100_000
                        && value
                            .label()
                            .is_none_or(|label| label.encode_utf16().count() <= 1000)
                }
                CellValue::Phone(Some(value)) => {
                    value.number().encode_utf16().count() <= 100_000
                        && value
                            .country()
                            .is_none_or(|country| country.encode_utf16().count() <= 1000)
                }
                CellValue::Country(Some(value)) => valid_country(value),
                CellValue::Week(Some(value)) => valid_week(value),
                CellValue::Location(Some(value)) => valid_location(value),
                CellValue::Timeline(Some(value)) => valid_timeline(value),
                CellValue::Doc(Some(value)) => valid_doc(value),
                CellValue::Vote(Some(value)) => valid_vote(value),
                CellValue::ItemId(value) => !value.is_empty() && Uuid::parse_str(value).is_ok(),
                CellValue::CreationLog(_) | CellValue::LastUpdated(_) => true,
                CellValue::AutoNumber(_) => true,
                CellValue::ProgressTracking(value) => *value <= 10_000,
                CellValue::Formula(value) => {
                    (value.applicable || (value.number_text.is_none() && value.error.is_none()))
                        && (value.number_text.is_none() || value.error.is_none())
                }
                CellValue::Mirror(value) => value.kind.is_none_or(mirror_source_kind),
                CellValue::TimeTracking(value) => {
                    value.completed_seconds >= 0
                        && match (&value.running_since, value.running_id) {
                            (None, None) => true,
                            (Some(since), Some(id)) => !since.is_empty() && !id.is_nil(),
                            _ => false,
                        }
                }
                CellValue::Button(_) => true,
                CellValue::People(Some(value)) => valid_people(value),
                CellValue::Dropdown(Some(value)) => valid_dropdown(value),
                CellValue::Tags(Some(value)) => {
                    !value.tags().is_empty()
                        && value.tags().len() <= 250
                        && value
                            .tags()
                            .iter()
                            .all(|tag| !tag.is_empty() && tag.encode_utf16().count() <= 100)
                }
                _ => true,
            }
    }
}

fn valid_hour(value: &str) -> bool {
    let value = value.as_bytes();
    value.len() == 5
        && value[2] == b':'
        && value[0].is_ascii_digit()
        && value[1].is_ascii_digit()
        && value[3].is_ascii_digit()
        && value[4].is_ascii_digit()
        && (value[0] - b'0') * 10 + value[1] - b'0' < 24
        && (value[3] - b'0') * 10 + value[4] - b'0' < 60
}

fn valid_week(value: &str) -> bool {
    if !valid_date_value(&DateValue::new(value.to_owned(), None)) {
        return false;
    }
    // Sakamoto: 0=Sunday..6=Saturday; a week key is always its Monday.
    let year: i32 = value[..4].parse().unwrap();
    let month: usize = value[5..7].parse().unwrap();
    let day: i32 = value[8..].parse().unwrap();
    let offsets = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let year = if month < 3 { year - 1 } else { year };
    (year + year / 4 - year / 100 + year / 400 + offsets[month - 1] + day) % 7 == 1
}

fn valid_country(value: &CountryValue) -> bool {
    value.code().len() == 2
        && value.code().bytes().all(|byte| byte.is_ascii_uppercase())
        && !value.name().trim().is_empty()
        && value.name().encode_utf16().count() <= 160
}

fn valid_location(value: &LocationValue) -> bool {
    !value.address().trim().is_empty()
        && value.address().encode_utf16().count() <= 4_000
        && valid_coordinate(value.latitude(), 90.0)
        && valid_coordinate(value.longitude(), 180.0)
}

fn valid_coordinate(value: &str, maximum: f64) -> bool {
    value.len() <= 40
        && value == value.trim()
        && value
            .parse::<f64>()
            .is_ok_and(|parsed| parsed.is_finite() && parsed >= -maximum && parsed <= maximum)
}

fn valid_timeline(value: &TimelineValue) -> bool {
    valid_date_value(&DateValue::new(value.start().to_owned(), None))
        && valid_date_value(&DateValue::new(value.end().to_owned(), None))
        && value.end() >= value.start()
}

fn valid_doc(value: &DocValue) -> bool {
    value.title().encode_utf16().count() <= 240 && value.html().encode_utf16().count() <= 100_000
}

fn valid_dropdown(value: &DropdownValue) -> bool {
    let mut seen = std::collections::HashSet::new();
    !value.label_ids().is_empty()
        && value
            .label_ids()
            .iter()
            .all(|id| !id.is_empty() && seen.insert(id))
}

fn valid_vote(value: &VoteValue) -> bool {
    let mut seen = std::collections::HashSet::new();
    value
        .voters()
        .iter()
        .all(|voter| Uuid::parse_str(voter).is_ok_and(|id| seen.insert(id)) && !voter.is_empty())
}

fn valid_people(value: &PeopleValue) -> bool {
    let mut seen = std::collections::HashSet::new();
    value.people().iter().all(|person| {
        let (team, identity) = person
            .strip_prefix("team:")
            .map_or((false, person.as_str()), |identity| (true, identity));
        Uuid::parse_str(identity).is_ok_and(|id| seen.insert((team, id)))
    })
}

fn valid_link_value(value: &LinkValue) -> bool {
    value.url().encode_utf16().count() <= 8192
        && !value.url().chars().all(|ch| {
            matches!(
                ch,
                '\u{0009}'..='\u{000d}'
                    | '\u{0020}'
                    | '\u{0085}'
                    | '\u{00a0}'
                    | '\u{1680}'
                    | '\u{2000}'..='\u{200a}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202f}'
                    | '\u{205f}'
                    | '\u{3000}'
            )
        })
        && value
            .label()
            .is_none_or(|label| label.encode_utf16().count() <= 1000)
}

pub(crate) fn valid_date_value(value: &DateValue) -> bool {
    let date = value.date.as_bytes();
    if date.len() != 10
        || date[4] != b'-'
        || date[7] != b'-'
        || !date
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return false;
    }
    let year: u16 = value.date[..4].parse().unwrap_or(0);
    let month: u8 = value.date[5..7].parse().unwrap_or(0);
    let day: u8 = value.date[8..].parse().unwrap_or(0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 0,
    };
    year > 0
        && day > 0
        && day <= days
        && value.time.as_ref().is_none_or(|time| {
            let bytes = time.as_bytes();
            bytes.len() == 8
                && bytes[2] == b':'
                && bytes[5] == b':'
                && bytes
                    .iter()
                    .enumerate()
                    .all(|(index, byte)| matches!(index, 2 | 5) || byte.is_ascii_digit())
                && time[..2].parse::<u8>().is_ok_and(|hour| hour < 24)
                && time[3..5].parse::<u8>().is_ok_and(|minute| minute < 60)
                && time[6..].parse::<u8>().is_ok_and(|second| second < 60)
        })
}

fn valid_number_text(value: &str) -> bool {
    let negative = value.starts_with('-');
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || whole.len() > 29
        || (whole.len() > 1 && whole.starts_with('0'))
        || fraction.len() > 28
        || unsigned.ends_with('.')
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    whole
        .bytes()
        .chain(fraction.bytes())
        .try_fold(0u128, |coefficient, byte| {
            coefficient
                .checked_mul(10)?
                .checked_add((byte - b'0') as u128)
        })
        .is_some_and(|coefficient| {
            coefficient <= 79_228_162_514_264_337_593_543_950_335 && (!negative || coefficient != 0)
        })
}

fn valid_rating_stars(value: &str) -> Option<u8> {
    if !valid_number_text(value) {
        return None;
    }
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let stars = whole.parse::<u8>().ok()?;
    ((1..=5).contains(&stars) && fraction.bytes().all(|digit| digit == b'0')).then_some(stars)
}

fn valid_color_hex(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnTable {
    pub actor_id: Uuid,
    pub user_presentation: UserPresentation,
    pub board_revision: i64,
    pub can_manage: bool,
    pub columns: Vec<BoardColumn>,
    #[serde(default)]
    pub hidden_columns: Vec<BoardColumn>,
    pub cells: Vec<TypedCell>,
}

impl ColumnTable {
    pub fn checked_structure(self) -> Result<Self, EditError> {
        if !self.cells.is_empty() {
            return Err(EditError::Transport);
        }
        self.checked()
    }

    pub fn checked(self) -> Result<Self, EditError> {
        let mut columns = HashMap::new();
        let mut cells = HashSet::new();
        let valid_connections = |column: &BoardColumn| {
            if !matches!(
                column.kind,
                ColumnKind::ConnectBoards | ColumnKind::Dependency
            ) {
                return column.connection_config.is_none() && column.connected_boards.is_empty();
            }
            let Some(config) = &column.connection_config else {
                return column.kind == ColumnKind::ConnectBoards
                    && column.connected_boards.is_empty();
            };
            if column.kind == ColumnKind::Dependency
                && (config.board_ids.len() != 1 || !config.allow_multiple)
            {
                return false;
            }
            let ids: HashSet<_> = config.board_ids.iter().copied().collect();
            let mut names = HashSet::new();
            ids.len() == config.board_ids.len()
                && ids.len() <= 50
                && !ids.contains(&Uuid::nil())
                && column
                    .connected_boards
                    .iter()
                    .all(|board| ids.contains(&board.id) && names.insert(board.id))
        };
        let valid_button = |column: &BoardColumn| {
            column.button.as_ref().is_none_or(|button| {
                column.kind == ColumnKind::Button
                    && button.text == button.text.trim()
                    && !button.text.trim().is_empty()
                    && button.text.trim().encode_utf16().count() <= 160
                    && button.color.len() == 7
                    && button.color.starts_with('#')
                    && button.color.as_bytes()[1..]
                        .iter()
                        .all(u8::is_ascii_hexdigit)
            })
        };
        let valid_auto_number = |column: &BoardColumn| {
            column.auto_number.as_ref().is_none_or(|settings| {
                column.kind == ColumnKind::AutoNumber
                    && settings.prefix.encode_utf16().count() <= 160
            })
        };
        let valid_progress_tracking = |column: &BoardColumn| {
            column.progress_tracking.as_ref().is_none_or(|settings| {
                let mut seen = HashSet::new();
                column.kind == ColumnKind::ProgressTracking
                    && settings.sources.len() <= 200
                    && settings.sources.iter().all(|source| {
                        Uuid::parse_str(&source.column_id)
                            .is_ok_and(|id| !id.is_nil() && seen.insert(id))
                    })
                    && (settings.sources.is_empty()
                        || settings
                            .sources
                            .iter()
                            .map(|source| u32::from(source.basis_points))
                            .sum::<u32>()
                            == 10_000)
            })
        };
        if self.actor_id.is_nil()
            || !(0..=i64::from(i32::MAX)).contains(&self.user_presentation.revision)
            || self
                .user_presentation
                .calendar_today()
                .is_some_and(|today| !valid_date_value(&DateValue::new(today.to_owned(), None)))
            || self.board_revision < 1
            || self.columns.iter().any(|column| {
                column.id.is_nil()
                    || !valid_connections(column)
                    || !valid_button(column)
                    || !valid_auto_number(column)
                    || !valid_progress_tracking(column)
                    || column.revision < 1
                    || !(48..=800).contains(&column.width)
                    || columns.insert(column.id, column.kind).is_some()
            })
            || self.hidden_columns.iter().any(|column| {
                column.id.is_nil()
                    || !valid_connections(column)
                    || !valid_button(column)
                    || !valid_auto_number(column)
                    || !valid_progress_tracking(column)
                    || column.revision < 1
                    || !(48..=800).contains(&column.width)
                    || columns.insert(column.id, column.kind).is_some()
            })
            || self.cells.iter().any(|cell| {
                !cell.is_valid()
                    || columns.get(&cell.column_id) != Some(&cell.value.kind())
                    || !cells.insert((cell.column_id, cell.item_id))
            })
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}

/// One label saved with a new Status column. Archived labels stay in cells.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnLabelInput {
    pub id: String,
    pub name: String,
    pub color: String,
    pub position: i64,
    #[serde(default)]
    pub state: i16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_done: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateColumn {
    pub id: Uuid,
    pub board_revision: i64,
    #[serde(default)]
    pub column_revision: i64,
    pub title: String,
    pub kind: ColumnKind,
    pub position: i64,
    pub width: i64,
    #[serde(default)]
    pub connection_config: Option<crate::ConnectionConfig>,
    #[serde(default)]
    pub preserve_text_on_connect: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<ButtonColumnSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_number: Option<AutoNumberSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_tracking: Option<ProgressTrackingSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_status_labels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<ColumnLabelInput>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<FormulaSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<MirrorSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extraction: Option<ExtractionSettings>,
}

impl CreateColumn {
    pub fn with_button(mut self, button: ButtonColumnSettings) -> Self {
        self.button = Some(button);
        self
    }
}

/// Settings saves preserve the column rejection text alongside ordinary edit errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnSaveError {
    Edit(EditError),
    FormulaInvalid(String),
    MirrorInvalid(String),
    ExtractionInvalid(String),
}

impl From<EditError> for ColumnSaveError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

impl From<ColumnSaveError> for EditError {
    fn from(error: ColumnSaveError) -> Self {
        match error {
            ColumnSaveError::Edit(error) => error,
            ColumnSaveError::FormulaInvalid(_)
            | ColumnSaveError::MirrorInvalid(_)
            | ColumnSaveError::ExtractionInvalid(_) => Self::InvalidDraft,
        }
    }
}

/// Replace a Dropdown column's options at the accepted revisions.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveDropdownOptions {
    pub board_revision: i64,
    pub column_revision: i64,
    pub labels: Vec<DropdownOption>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReorderColumns {
    pub board_revision: i64,
    pub column_ids: Vec<Uuid>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnState {
    Active,
    Hidden,
    Deleted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetColumnState {
    pub board_revision: i64,
    pub state: ColumnState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellEdit {
    pub revision: i64,
    pub value: CellValue,
}

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn extraction_availability(&self) -> Result<ExtractionAvailability, EditError> {
        let (availability, _) =
            self.gql_as("GET", "/navigation/columns/extraction-availability", None)?;
        Ok(availability)
    }

    pub fn run_column_extraction(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &ExtractionRequest,
    ) -> Result<ExtractionResult, ExtractionError> {
        let (result, _) = self.gql_with_decoder(
            "POST",
            &format!("/navigation/columns/{board}/{column}/{item}/run-extraction"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_extraction::<ExtractionResult>,
        )?;
        result.checked(input)
    }

    pub fn save_extracted_value(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &SaveExtractedValue,
    ) -> Result<TypedCell, ExtractionError> {
        let (cell, _) = self.gql_with_decoder(
            "PUT",
            &format!("/navigation/columns/{board}/{column}/{item}/extracted-value"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_extraction::<TypedCell>,
        )?;
        input.checked_cell(item, column, cell)
    }

    pub fn time_tracking_history(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        offset: u32,
    ) -> Result<TrackedHistory, EditError> {
        let (history, _): (TrackedHistory, _) = self.gql_as(
            "GET",
            &format!("/navigation/columns/{board}/{column}/{item}/time-sessions?offset={offset}"),
            None,
        )?;
        history.checked()
    }

    pub fn change_time_session(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &ChangeTimeSession,
    ) -> Result<TimeSessionOutcome, EditError> {
        let (outcome, _) = self.gql_with_decoder(
            "POST",
            &format!("/navigation/columns/{board}/{column}/{item}/time-sessions"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_time_session,
        )?;
        outcome.checked(item, column)
    }

    pub fn mirror_choices(
        &self,
        board: Uuid,
        connection_column: Uuid,
    ) -> Result<Vec<MirrorBoardChoice>, EditError> {
        let (choices, _) = self.gql_as(
            "GET",
            &format!("/navigation/columns/{board}/{connection_column}/mirror-choices"),
            None,
        )?;
        checked_mirror_choices(choices)
    }
    pub fn read_columns(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) =
            self.gql_as("GET", &format!("/navigation/columns/{board}"), None)?;
        table.checked()
    }
    pub fn read_column_structure(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        self.column_structure(board, "")
    }
    pub fn read_selection_columns(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        self.column_structure(board, "/selection")
    }
    fn column_structure(&self, board: Uuid, suffix: &str) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.gql_as(
            "GET",
            &format!("/navigation/columns/{board}/structure{suffix}"),
            None,
        )?;
        table.checked_structure()
    }
    /// Submit once. The returned snapshot includes the accepted column identity.
    pub fn create_column(
        &self,
        board: Uuid,
        input: &CreateColumn,
    ) -> Result<ColumnTable, EditError> {
        self.save_column(board, input).map_err(EditError::from)
    }
    pub fn save_column(
        &self,
        board: Uuid,
        input: &CreateColumn,
    ) -> Result<ColumnTable, ColumnSaveError> {
        let (table, _) = self.gql_with_decoder(
            "POST",
            &format!("/navigation/columns/{board}"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_column_save::<ColumnTable>,
        )?;
        let table = table.checked()?;
        if !table.columns.iter().any(|column| column.id == input.id) {
            return Err(EditError::Transport.into());
        }
        Ok(table)
    }
    /// Replace a Dropdown column's options at the accepted revisions.
    pub fn save_dropdown_options(
        &self,
        board: Uuid,
        column: Uuid,
        input: &SaveDropdownOptions,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.gql_as(
            "PUT",
            &format!("/navigation/columns/{board}/{column}/options"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let table = table.checked()?;
        if !table.columns.iter().any(|entry| entry.id == column) {
            return Err(EditError::Transport);
        }
        Ok(table)
    }
    /// Run a button column's automations for one item with a stable click identity.
    pub fn run_button(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        click_id: Uuid,
    ) -> Result<ButtonOutcome, EditError> {
        let (outcome, _): (ButtonOutcome, _) = self.gql_as(
            "POST",
            &format!("/navigation/columns/{board}/{column}/{item}/run"),
            Some(serde_json::json!({"click_id": click_id})),
        )?;
        Ok(outcome)
    }
    /// Reorder the whole visible column list at the accepted board revision.
    pub fn reorder_columns(
        &self,
        board: Uuid,
        input: &ReorderColumns,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.gql_as(
            "POST",
            &format!("/navigation/columns/{board}/order"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let table = table.checked()?;
        let expected = &table
            .columns
            .iter()
            .map(|column| column.id)
            .collect::<Vec<_>>();
        if expected.as_slice() != input.column_ids.as_slice() {
            return Err(EditError::Transport);
        }
        Ok(table)
    }
    /// Hide or restore one column; its values stay in place for recovery.
    pub fn set_column_state(
        &self,
        board: Uuid,
        column: Uuid,
        input: &SetColumnState,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.gql_as(
            "POST",
            &format!("/navigation/columns/{board}/{column}/state"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let table = table.checked()?;
        let present = table.columns.iter().any(|entry| entry.id == column);
        let hidden = table.hidden_columns.iter().any(|entry| entry.id == column);
        let valid = match input.state {
            ColumnState::Active => present && !hidden,
            ColumnState::Hidden => !present && hidden,
            ColumnState::Deleted => !present && !hidden,
        };
        if !valid {
            return Err(EditError::Transport);
        }
        Ok(table)
    }
    /// The accepted value includes automatic effects; uncertain replies require a read.
    pub fn save_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: &CellEdit,
    ) -> Result<TypedCell, EditError> {
        let (cell, _): (TypedCell, _) = self.gql_as(
            "PUT",
            &format!("/navigation/columns/{board}/{column}/{item}"),
            Some(serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let cell = cell.checked()?;
        if cell.column_id != column
            || cell.item_id != item
            || cell.revision < 1
            || cell.revision < edit.revision
            || cell.value.kind() != edit.value.kind()
        {
            return Err(EditError::Transport);
        }
        Ok(cell)
    }
}

#[cfg(not(target_family = "wasm"))]
#[cfg(test)]
pub(crate) fn read_validation_error(body: &mut ureq::Body) -> EditError {
    let body = body
        .with_config()
        .limit(128)
        .read_to_string()
        .unwrap_or_default();
    EditError::from_validation_body(&body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn connection_conversion_requires_explicit_preservation_on_the_existing_column_request() {
        let wire = json!({
            "id": Uuid::from_u128(9),
            "board_revision": 3,
            "column_revision": 2,
            "title": "Connect boards",
            "kind": "connect_boards",
            "position": 1,
            "width": 160,
            "connection_config": { "board_ids": [Uuid::from_u128(1)], "allow_multiple": true }
        });
        let mut request: CreateColumn = from_value(wire).unwrap();
        assert!(!request.preserve_text_on_connect);
        request.preserve_text_on_connect = true;
        let confirmed = to_value(&request).unwrap();
        assert_eq!(confirmed["preserve_text_on_connect"], json!(true));
        assert!(
            from_value::<CreateColumn>(confirmed)
                .unwrap()
                .preserve_text_on_connect
        );
        let error = EditError::ConnectionTextConfirmation;
        assert_eq!(
            from_value::<EditError>(to_value(error).unwrap()).unwrap(),
            error
        );
    }

    #[test]
    fn button_settings_round_trip_and_create_builder_preserve_exact_text_and_color() {
        let settings = ButtonColumnSettings::new(" Run now ".into(), "#00C875".into());
        let wire = to_value(&settings).unwrap();
        assert_eq!(wire, json!({"text": " Run now ", "color": "#00C875"}));
        assert_eq!(from_value::<ButtonColumnSettings>(wire).unwrap(), settings);
        let request = CreateColumn {
            id: Uuid::from_u128(11),
            board_revision: 2,
            column_revision: 0,
            title: "Run".into(),
            kind: ColumnKind::Button,
            position: 1,
            width: 160,
            connection_config: None,
            preserve_text_on_connect: false,
            button: None,
            auto_number: None,
            progress_tracking: None,
            done_status_labels: None,
            formula: None,
            mirror: None,
            extraction: None,
            labels: None,
        }
        .with_button(settings.clone());
        assert_eq!(request.button, Some(settings));
        assert_eq!(request.button.as_ref().unwrap().color, "#00C875");
    }

    #[test]
    fn tags_round_trip_exact_spellings_separate_from_dropdown_option_ids() {
        assert_eq!(to_value(ColumnKind::Tags).unwrap(), json!("tags"));
        for tags in [
            None,
            Some(TagsValue::new(vec!["Alpha".into(), "x&y #z/😀".into()])),
        ] {
            let cell = CellValue::Tags(tags.clone());
            let wire = to_value(&cell).unwrap();
            assert_eq!(from_value::<CellValue>(wire.clone()).unwrap(), cell);
            let edit = CellEdit {
                revision: 7,
                value: cell.clone(),
            };
            let retained = serde_json::to_string(&edit).unwrap();
            let restored: CellEdit = serde_json::from_str(&retained).unwrap();
            assert_eq!(restored.revision, edit.revision);
            assert_eq!(restored.value, cell);
            assert_eq!(cell.kind(), ColumnKind::Tags);
            assert_eq!(
                cell.content(),
                tags.as_ref()
                    .and_then(|value| value.tags().first().map(String::as_str))
            );
            let mut crossed = wire;
            crossed["kind"] = json!("dropdown");
            if tags.is_some() {
                assert!(from_value::<CellValue>(crossed).is_err());
            }
        }
        assert_eq!(
            super::super::encode_query("a+b &😀"),
            "a%2Bb%20%26%F0%9F%98%80"
        );
        assert_eq!(
            EditError::from_validation_body(r#"{"code":"tags_format"}"#),
            EditError::TagsFormat
        );
        let error = to_value(EditError::TagsFormat).unwrap();
        assert_eq!(
            from_value::<EditError>(error).unwrap(),
            EditError::TagsFormat
        );
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn native_validation_read_accepts_exact_limit_and_rejects_an_extra_byte() {
        for (code, expected) in [
            ("number_inexact", EditError::NumberInexact),
            ("date_clock", EditError::DateClock),
            ("date_range", EditError::DateRange),
            ("email_format", EditError::EmailFormat),
            ("phone_format", EditError::PhoneFormat),
            ("phone_country", EditError::PhoneCountry),
            ("hour_format", EditError::HourFormat),
            ("text_limit", EditError::TextLimit),
            ("link_format", EditError::LinkFormat),
            ("tags_format", EditError::TagsFormat),
            (
                "preserve_connection_text",
                EditError::ConnectionTextConfirmation,
            ),
        ] {
            let frame = format!(r#"{{"code":"{code}"}}"#);
            let exact = format!("{frame}{}", " ".repeat(128 - frame.len()));
            assert_eq!(
                read_validation_error(&mut ureq::Body::builder().data(exact.clone())),
                expected
            );
            assert_eq!(
                read_validation_error(&mut ureq::Body::builder().data(format!("{exact} "))),
                EditError::InvalidDraft
            );
        }
    }

    #[test]
    fn only_exact_bounded_validation_frames_receive_typed_feedback() {
        for (code, error) in [
            ("email_format", EditError::EmailFormat),
            ("phone_format", EditError::PhoneFormat),
            ("phone_country", EditError::PhoneCountry),
            ("hour_format", EditError::HourFormat),
            ("text_limit", EditError::TextLimit),
            ("link_format", EditError::LinkFormat),
            ("tags_format", EditError::TagsFormat),
            (
                "preserve_connection_text",
                EditError::ConnectionTextConfirmation,
            ),
        ] {
            assert_eq!(
                EditError::from_validation_body(&format!(r#"{{"code":"{code}"}}"#)),
                error
            );
            assert_eq!(
                EditError::from_validation_body(&format!(
                    r#"{{"code":"{code}","message":"ignored"}}"#
                )),
                EditError::InvalidDraft
            );
        }
        assert_eq!(
            EditError::from_validation_body(r#"{"code":"number_format"}"#),
            EditError::NumberFormat
        );
        assert_eq!(
            EditError::from_validation_body(" { \"code\": \"number_inexact\" } "),
            EditError::NumberInexact
        );
        assert_eq!(
            EditError::from_validation_body(r#"{"code":"date_clock"}"#),
            EditError::DateClock
        );
        assert_eq!(
            EditError::from_validation_body(r#"{"code":"date_range"}"#),
            EditError::DateRange
        );
        for body in [
            "",
            "null",
            "[]",
            "{}",
            "not json",
            r#"{"code":"unknown"}"#,
            r#"{"code":422}"#,
            r#"{"code":"number_format","message":"ignored"}"#,
            r#"{"code":"number_format","code":"number_inexact"}"#,
            r#"{"code":"date_clock","message":"ignored"}"#,
            r#"{"code":"date_clock","code":"date_range"}"#,
        ] {
            assert_eq!(
                EditError::from_validation_body(body),
                EditError::InvalidDraft,
                "{body}"
            );
        }
        let oversized = format!("{}{}", " ".repeat(128), r#"{"code":"number_inexact"}"#);
        assert_eq!(
            EditError::from_validation_body(&oversized),
            EditError::InvalidDraft
        );
    }
    #[test]
    fn typed_clear_requires_an_explicit_value_and_keeps_exact_text() {
        for kind in [
            "text",
            "long_text",
            "status",
            "number",
            "rating",
            "color_picker",
            "checkbox",
            "date",
            "link",
            "email",
            "phone",
            "hour",
            "country",
        ] {
            let clear = json!({"revision":1,"value":{"kind":kind,"value":null}});
            let edit: CellEdit = from_value(clear.clone()).unwrap();
            assert_eq!(to_value(edit).unwrap(), clear);
            assert!(from_value::<CellEdit>(json!({"revision":1,"value":{"kind":kind}})).is_err());
        }
        let text = json!({"kind":"text","value":"  exact\n😀  "});
        assert_eq!(
            to_value(from_value::<CellValue>(text.clone()).unwrap()).unwrap(),
            text
        );
        assert!(from_value::<CellValue>(json!({"kind":"text","value":null,"extra":true})).is_err());
    }

    #[test]
    fn long_text_payload_preserves_raw_multiline_and_empty_without_coercion() {
        assert_eq!(to_value(ColumnKind::LongText).unwrap(), json!("long_text"));
        for value in [None, Some(""), Some("  first\r\n\n\t😀 last  ")] {
            let wire = json!({"kind":"long_text","value":value});
            let cell: CellValue = from_value(wire.clone()).unwrap();
            assert_eq!(cell, CellValue::LongText(value.map(str::to_owned)));
            assert_eq!(cell.kind(), ColumnKind::LongText);
            assert_eq!(cell.content(), value);
            assert_eq!(to_value(cell).unwrap(), wire);
        }
        let boundary = "😀".repeat(50_000);
        assert_eq!(boundary.encode_utf16().count(), 100_000);
        let cell = CellValue::LongText(Some(boundary));
        assert_eq!(
            serde_json::from_str::<CellValue>(&serde_json::to_string(&cell).unwrap()).unwrap(),
            cell
        );
        for value in [json!(true), json!(0), json!([]), json!({"text":"mixed"})] {
            assert!(from_value::<CellValue>(json!({"kind":"long_text","value":value})).is_err());
        }
        for wire in [
            json!({"kind":"long_text"}),
            json!({"kind":"longtext","value":"raw"}),
            json!({"kind":"long_text","value":"raw","text":"mixed"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        for wire in [
            r#"{"kind":"long_text","kind":"text","value":"raw"}"#,
            r#"{"kind":"long_text","value":"raw","value":null}"#,
        ] {
            assert!(serde_json::from_str::<CellValue>(wire).is_err());
        }
    }

    #[test]
    fn long_text_snapshots_keep_their_distinct_kind_and_empty_value() {
        let mut table = ColumnTable {
            actor_id: Uuid::from_u128(1),
            user_presentation: UserPresentation::default(),
            board_revision: 1,
            can_manage: false,
            columns: vec![BoardColumn {
                id: Uuid::from_u128(2),
                title: "Long text".into(),
                kind: ColumnKind::LongText,
                position: 1,
                width: 160,
                revision: 1,
                legacy_field: None,
                is_imported_connection: false,
                connection_config: None,
                connected_boards: Vec::new(),
                button: None,
                auto_number: None,
                progress_tracking: None,
                status_completion: Vec::new(),
                formula: None,
                mirror: None,
                extraction: None,
                labels: Vec::new(),
            }],
            hidden_columns: Vec::new(),
            cells: vec![TypedCell {
                column_id: Uuid::from_u128(2),
                item_id: Uuid::from_u128(3),
                revision: 1,
                value: CellValue::LongText(Some(String::new())),
            }],
        };
        assert!(table.clone().checked().is_ok());
        table.cells[0].value = CellValue::Text(Some(String::new()));
        assert_eq!(table.checked().unwrap_err(), EditError::Transport);
    }

    #[test]
    fn rating_payload_keeps_decimal_scale_and_requires_a_string_or_explicit_null() {
        assert_eq!(to_value(ColumnKind::Rating).unwrap(), json!("rating"));
        for value in [None, Some("1"), Some("5"), Some("3.000")] {
            let wire = json!({"kind":"rating","value":value});
            let cell: CellValue = from_value(wire.clone()).unwrap();
            assert_eq!(cell, CellValue::Rating(value.map(str::to_owned)));
            assert_eq!(cell.kind(), ColumnKind::Rating);
            assert_eq!(cell.content(), value);
            assert_eq!(
                cell.rating_stars(),
                value.map(|value| value.as_bytes()[0] - b'0')
            );
            assert_eq!(to_value(cell).unwrap(), wire);
        }
        for value in [
            json!(3),
            json!(3.0),
            json!(false),
            json!([]),
            json!({"number":"3"}),
        ] {
            assert!(from_value::<CellValue>(json!({"kind":"rating","value":value})).is_err());
        }
        for wire in [
            json!({"kind":"rating"}),
            json!({"kind":"rating","value":"3","number":"3"}),
            json!({"kind":"Rating","value":"3"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        assert!(
            serde_json::from_str::<CellValue>(r#"{"kind":"rating","value":"3","value":null}"#)
                .is_err()
        );
    }

    #[test]
    fn rating_stars_and_snapshots_share_exact_canonical_range_validation() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(1),
            item_id: Uuid::from_u128(2),
            revision: 1,
            value: CellValue::Rating(None),
        };
        let table = |cell: TypedCell| ColumnTable {
            actor_id: Uuid::from_u128(3),
            user_presentation: UserPresentation::default(),
            board_revision: 1,
            can_manage: false,
            columns: vec![BoardColumn {
                id: cell.column_id,
                title: "Rating".into(),
                kind: ColumnKind::Rating,
                position: 1,
                width: 160,
                revision: 1,
                legacy_field: None,
                is_imported_connection: false,
                connection_config: None,
                connected_boards: Vec::new(),
                button: None,
                auto_number: None,
                progress_tracking: None,
                status_completion: Vec::new(),
                formula: None,
                mirror: None,
                extraction: None,
                labels: Vec::new(),
            }],
            hidden_columns: Vec::new(),
            cells: vec![cell],
        };
        assert!(table(cell.clone()).checked().is_ok());
        for value in ["1", "2", "3.000", "4", "5.0000000000000000000000000000"] {
            let accepted = TypedCell {
                value: CellValue::Rating(Some(value.into())),
                ..cell.clone()
            };
            assert_eq!(
                accepted.value.rating_stars(),
                Some(value.as_bytes()[0] - b'0')
            );
            assert!(accepted.clone().checked().is_ok());
            assert!(table(accepted).checked().is_ok());
        }
        for value in [
            "",
            "0",
            "6",
            "-1",
            "1.5",
            "+3",
            "03",
            "3.",
            ".3",
            "3e0",
            "NaN",
            " 3",
            "3 ",
            "3.00000000000000000000000000001",
            "3.00000000000000000000000000000",
            "3.0.0",
        ] {
            let malformed = TypedCell {
                value: CellValue::Rating(Some(value.into())),
                ..cell.clone()
            };
            assert_eq!(malformed.value.rating_stars(), None, "{value}");
            assert_eq!(
                malformed.clone().checked().unwrap_err(),
                EditError::Transport,
                "{value}"
            );
            assert_eq!(
                table(malformed).checked().unwrap_err(),
                EditError::Transport,
                "{value}"
            );
        }
        let other = TypedCell {
            value: CellValue::Number(Some("3".into())),
            ..cell
        };
        assert_eq!(other.value.rating_stars(), None);
        assert_eq!(table(other).checked().unwrap_err(), EditError::Transport);
    }

    #[test]
    fn hour_payload_requires_explicit_text_and_validates_accepted_ascii_minutes() {
        assert_eq!(to_value(ColumnKind::Hour).unwrap(), json!("hour"));
        let cell = TypedCell {
            column_id: Uuid::from_u128(41),
            item_id: Uuid::from_u128(42),
            revision: 1,
            value: CellValue::Hour(None),
        };
        for value in [None, Some("00:00"), Some("13:15"), Some("23:59")] {
            let wire = json!({"kind":"hour","value":value});
            let value = from_value::<CellValue>(wire.clone()).unwrap();
            assert_eq!(value.kind(), ColumnKind::Hour);
            assert_eq!(value.content(), wire["value"].as_str());
            assert_eq!(to_value(&value).unwrap(), wire);
            assert!(
                TypedCell {
                    value,
                    ..cell.clone()
                }
                .checked()
                .is_ok()
            );
        }
        for raw in [
            "",
            "0:00",
            "24:00",
            "23:60",
            "-1:00",
            "12:00:00",
            " 12:00",
            "12:00 ",
            "１２:００",
            "1a:00",
            "00:0a",
        ] {
            let value = from_value::<CellValue>(json!({"kind":"hour","value":raw})).unwrap();
            assert_eq!(
                TypedCell {
                    value,
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport),
                "{raw:?}"
            );
        }
        for wire in [
            json!({"kind":"hour"}),
            json!({"kind":"hour","value":12}),
            json!({"kind":"hour","value":false}),
            json!({"kind":"hour","value":{"time":"12:00"}}),
            json!({"kind":"hour","value":"12:00","text":"mixed"}),
            json!({"kind":"time","value":"12:00"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        assert!(
            serde_json::from_str::<CellValue>(r#"{"kind":"hour","value":"12:00","value":null}"#)
                .is_err()
        );
    }

    #[test]
    fn column_state_wire_accepts_only_active_hidden_or_deleted() {
        for (state, wire) in [
            (ColumnState::Deleted, json!("deleted")),
            (ColumnState::Hidden, json!("hidden")),
            (ColumnState::Active, json!("active")),
        ] {
            let input = SetColumnState {
                board_revision: 5,
                state,
            };
            let value = to_value(&input).unwrap();
            assert_eq!(value["state"], wire);
            assert_eq!(value["board_revision"], json!(5));
            assert_eq!(from_value::<SetColumnState>(value).unwrap().state, state);
        }
        for invalid in [
            json!({"board_revision": 5}),
            json!({"board_revision": 5, "state": "archived"}),
            json!({"board_revision": 5, "state": "deleted", "extra": true}),
        ] {
            assert!(from_value::<SetColumnState>(invalid).is_err());
        }
    }

    #[test]
    fn reorder_columns_wire_requires_a_revision_and_the_exact_order() {
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let wire = json!({"board_revision": 4, "column_ids": ids});
        let input: ReorderColumns = from_value(wire.clone()).unwrap();
        assert_eq!(input.board_revision, 4);
        assert_eq!(input.column_ids, ids);
        assert_eq!(to_value(&input).unwrap(), wire);
        for invalid in [
            json!({"column_ids": ids}),
            json!({"board_revision": 4}),
            json!({"board_revision": 4, "column_ids": ids, "extra": true}),
            json!({"board_revision": 4, "column_ids": [1, 2]}),
        ] {
            assert!(from_value::<ReorderColumns>(invalid).is_err());
        }
    }

    #[test]
    fn week_requires_a_monday_date_key_and_round_trips_the_wire() {
        assert_eq!(to_value(ColumnKind::Week).unwrap(), json!("week"));
        for value in [
            None,
            Some("2026-11-30".to_owned()),
            Some("2024-02-26".to_owned()),
        ] {
            let cell = CellValue::Week(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Week);
            assert_eq!(cell.content(), value.as_deref());
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("week"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for wire in [
            json!({"kind":"week"}),
            json!({"kind":"week","value":20261130}),
            json!({"kind":"week","value":null,"text":"mixed"}),
            json!({"kind":"country","value":"2026-11-30"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        assert!(
            serde_json::from_str::<CellValue>(r#"{"kind":"week","value":null,"value":null}"#)
                .is_err()
        );

        let cell = TypedCell {
            column_id: Uuid::from_u128(41),
            item_id: Uuid::from_u128(42),
            revision: 1,
            value: CellValue::Week(None),
        };
        for value in ["2026-11-30", "2024-02-26", "2025-12-29"] {
            assert!(
                TypedCell {
                    value: CellValue::Week(Some(value.into())),
                    ..cell.clone()
                }
                .checked()
                .is_ok(),
                "{value}"
            );
        }
        for value in [
            "2026-12-01",
            "2026-11-29",
            "2026-02-30",
            "2026-11-30T00:00",
            "2026-1-30",
            "",
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Week(Some(value.into())),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport),
                "{value}"
            );
        }
    }

    #[test]
    fn country_pair_preserves_exact_code_and_name_and_rejects_malformed_frames() {
        assert_eq!(to_value(ColumnKind::Country).unwrap(), json!("country"));
        for value in [
            None,
            Some(CountryValue::new("AU".into(), "Australia".into())),
            Some(CountryValue::new("NZ".into(), "New Zealand ".into())),
        ] {
            let cell = CellValue::Country(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Country);
            assert_eq!(cell.content(), value.as_ref().map(CountryValue::code));
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("country"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for wire in [
            json!({"kind":"country"}),
            json!({"kind":"country","value":"AU"}),
            json!({"kind":"country","value":{"code":"AU"}}),
            json!({"kind":"country","value":{"name":"Australia"}}),
            json!({"kind":"country","value":{"code":null,"name":"Australia"}}),
            json!({"kind":"country","value":{"code":"AU","name":null}}),
            json!({"kind":"country","value":{"code":"AU","name":"Australia","x":1}}),
            json!({"kind":"country","value":null,"text":"mixed"}),
            json!({"kind":"hour","value":{"code":"AU","name":"Australia"}}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        for wire in [
            r#"{"kind":"country","value":{"code":"AU","code":"NZ","name":"Australia"}}"#,
            r#"{"kind":"country","value":{"code":"AU","name":"Australia","name":"NZ"}}"#,
            r#"{"kind":"country","value":null,"value":null}"#,
        ] {
            assert!(serde_json::from_str::<CellValue>(wire).is_err());
        }
    }

    #[test]
    fn country_snapshot_bounds_reject_lowercase_short_and_blank_pairs() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(41),
            item_id: Uuid::from_u128(42),
            revision: 1,
            value: CellValue::Country(None),
        };
        for value in [
            CountryValue::new("AU".into(), "A".into()),
            CountryValue::new("GB".into(), "\u{1f1e6}\u{1f1fa} name".into()),
        ] {
            assert!(
                TypedCell {
                    value: CellValue::Country(Some(value)),
                    ..cell.clone()
                }
                .checked()
                .is_ok()
            );
        }
        for value in [
            CountryValue::new("au".into(), "Australia".into()),
            CountryValue::new("A".into(), "Australia".into()),
            CountryValue::new("AUS".into(), "Australia".into()),
            CountryValue::new("A1".into(), "Australia".into()),
            CountryValue::new("AU".into(), String::new()),
            CountryValue::new("AU".into(), "   ".into()),
            CountryValue::new("AU".into(), "x".repeat(161)),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Country(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn location_triple_preserves_exact_text_and_rejects_malformed_frames() {
        assert_eq!(to_value(ColumnKind::Location).unwrap(), json!("location"));
        for value in [
            None,
            Some(LocationValue::new(
                "1 George Street, Brisbane".into(),
                "-27.469771".into(),
                "153.025124".into(),
            )),
            Some(LocationValue::new(
                "  spaced  ".into(),
                "90".into(),
                "-180".into(),
            )),
        ] {
            let cell = CellValue::Location(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Location);
            assert_eq!(cell.content(), value.as_ref().map(LocationValue::address));
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("location"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for wire in [
            json!({"kind":"location"}),
            json!({"kind":"location","value":"1 George Street"}),
            json!({"kind":"location","value":{"address":"Place"}}),
            json!({"kind":"location","value":{"address":"Place","latitude":"-27"}}),
            json!({"kind":"location","value":{"address":null,"latitude":"-27","longitude":"153"}}),
            json!({"kind":"location","value":{"address":"Place","latitude":"-27","longitude":"153","x":1}}),
            json!({"kind":"country","value":{"address":"Place","latitude":"-27","longitude":"153"}}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        let cell = TypedCell {
            column_id: Uuid::from_u128(51),
            item_id: Uuid::from_u128(52),
            revision: 1,
            value: CellValue::Location(None),
        };
        for value in [
            LocationValue::new(String::new(), "-27".into(), "153".into()),
            LocationValue::new("   ".into(), "-27".into(), "153".into()),
            LocationValue::new("Place".into(), "91".into(), "153".into()),
            LocationValue::new("Place".into(), "-27".into(), "181".into()),
            LocationValue::new("Place".into(), " -27".into(), "153".into()),
            LocationValue::new("Place".into(), "-27".into(), "x".repeat(41)),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Location(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn timeline_pair_round_trips_and_rejects_malformed_frames() {
        assert_eq!(to_value(ColumnKind::Timeline).unwrap(), json!("timeline"));
        for value in [
            None,
            Some(TimelineValue::new("2026-11-30".into(), "2026-12-06".into())),
            Some(TimelineValue::new("2026-11-30".into(), "2026-11-30".into())),
        ] {
            let cell = CellValue::Timeline(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Timeline);
            assert_eq!(cell.content(), value.as_ref().map(TimelineValue::start));
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("timeline"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for wire in [
            json!({"kind":"timeline"}),
            json!({"kind":"timeline","value":"2026-11-30"}),
            json!({"kind":"timeline","value":{"start":"2026-11-30"}}),
            json!({"kind":"timeline","value":{"start":null,"end":"2026-12-06"}}),
            json!({"kind":"timeline","value":{"start":"2026-11-30","end":"2026-12-06","x":1}}),
            json!({"kind":"location","value":{"start":"2026-11-30","end":"2026-12-06"}}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        let cell = TypedCell {
            column_id: Uuid::from_u128(61),
            item_id: Uuid::from_u128(62),
            revision: 1,
            value: CellValue::Timeline(None),
        };
        for value in [
            TimelineValue::new(String::new(), "2026-12-06".into()),
            TimelineValue::new("2026-12-06".into(), "2026-11-30".into()),
            TimelineValue::new("2026-02-30".into(), "2026-03-01".into()),
            TimelineValue::new("2026-11-30".into(), String::new()),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Timeline(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn world_clock_keeps_zone_text_and_round_trips_the_wire() {
        assert_eq!(
            to_value(ColumnKind::WorldClock).unwrap(),
            json!("world_clock")
        );
        for value in [
            None,
            Some("Australia/Brisbane".to_owned()),
            Some("UTC".to_owned()),
        ] {
            let cell = CellValue::WorldClock(value.clone());
            assert_eq!(cell.kind(), ColumnKind::WorldClock);
            assert_eq!(cell.content(), value.as_deref());
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("world_clock"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for wire in [
            json!({"kind":"world_clock"}),
            json!({"kind":"world_clock","value":{"zone":"UTC"}}),
            json!({"kind":"timeline","value":"UTC"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
    }

    #[test]
    fn doc_pair_round_trips_and_rejects_malformed_frames() {
        assert_eq!(to_value(ColumnKind::Doc).unwrap(), json!("doc"));
        for value in [
            None,
            Some(DocValue::new(
                "Spec".into(),
                "<p>Hello <strong>world</strong></p>".into(),
            )),
            Some(DocValue::new(String::new(), "<p>Only content</p>".into())),
        ] {
            let cell = CellValue::Doc(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Doc);
            assert_eq!(cell.content(), value.as_ref().map(DocValue::title));
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("doc"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for wire in [
            json!({"kind":"doc"}),
            json!({"kind":"doc","value":"Spec"}),
            json!({"kind":"doc","value":{"title":"Spec"}}),
            json!({"kind":"doc","value":{"title":null,"html":"<p>x</p>"}}),
            json!({"kind":"doc","value":{"title":"Spec","html":"<p>x</p>","x":1}}),
            json!({"kind":"world_clock","value":{"title":"Spec","html":"<p>x</p>"}}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        let cell = TypedCell {
            column_id: Uuid::from_u128(71),
            item_id: Uuid::from_u128(72),
            revision: 1,
            value: CellValue::Doc(None),
        };
        for value in [
            DocValue::new("x".repeat(241), String::new()),
            DocValue::new("Spec".into(), "x".repeat(100_001)),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Doc(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn vote_pair_round_trips_and_rejects_malformed_frames() {
        assert_eq!(to_value(ColumnKind::Vote).unwrap(), json!("vote"));
        for value in [
            None,
            Some(VoteValue::new(vec![Uuid::from_u128(1).to_string()], true)),
            Some(VoteValue::new(Vec::new(), false)),
        ] {
            let cell = CellValue::Vote(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Vote);
            assert_eq!(
                cell.content(),
                value
                    .as_ref()
                    .and_then(|value| value.voters().first().map(String::as_str))
            );
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("vote"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for wire in [
            json!({"kind":"vote"}),
            json!({"kind":"vote","value":true}),
            json!({"kind":"vote","value":{"checked":true}}),
            json!({"kind":"vote","value":{"voters":[],"checked":null}}),
            json!({"kind":"vote","value":{"voters":[],"checked":true,"x":1}}),
            json!({"kind":"doc","value":{"voters":[],"checked":true}}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        let cell = TypedCell {
            column_id: Uuid::from_u128(81),
            item_id: Uuid::from_u128(82),
            revision: 1,
            value: CellValue::Vote(None),
        };
        for value in [
            VoteValue::new(vec!["not-a-uuid".to_owned()], true),
            VoteValue::new(
                vec![
                    Uuid::from_u128(1).to_string(),
                    Uuid::from_u128(1).to_string(),
                ],
                true,
            ),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Vote(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn item_id_wire_round_trips_and_requires_a_uuid() {
        assert_eq!(to_value(ColumnKind::ItemId).unwrap(), json!("item_id"));
        let value = Uuid::from_u128(1).to_string();
        let cell = CellValue::ItemId(value.clone());
        assert_eq!(cell.kind(), ColumnKind::ItemId);
        assert_eq!(cell.content(), Some(value.as_str()));
        let wire = to_value(&cell).unwrap();
        assert_eq!(wire["kind"], json!("item_id"));
        assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        for wire in [
            json!({"kind":"item_id"}),
            json!({"kind":"item_id","value":true}),
            json!({"kind":"vote","value":"x"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        let cell = TypedCell {
            column_id: Uuid::from_u128(91),
            item_id: Uuid::from_u128(92),
            revision: 1,
            value: CellValue::ItemId(String::new()),
        };
        assert_eq!(cell.clone().checked(), Err(EditError::Transport));
        assert_eq!(
            TypedCell {
                value: CellValue::ItemId("not-a-uuid".into()),
                ..cell
            }
            .checked(),
            Err(EditError::Transport)
        );
    }

    #[test]
    fn audit_columns_round_trip_stamps_and_accept_legacy_text() {
        let stamp = ItemAuditStamp {
            actor_id: Some(Uuid::from_u128(42)),
            actor_name: "Review".into(),
            at: "2026-11-30T00:15:00.123456Z".into(),
            local_date: "2026-11-30".into(),
            local_time: "10:15".into(),
        };
        for (kind, value) in [
            (
                ColumnKind::CreationLog,
                CellValue::CreationLog(stamp.clone()),
            ),
            (
                ColumnKind::LastUpdated,
                CellValue::LastUpdated(stamp.clone()),
            ),
        ] {
            assert_eq!(value.kind(), kind);
            assert_eq!(value.content(), Some(stamp.actor_name.as_str()));
            let wire = to_value(&value).unwrap();
            assert_eq!(from_value::<CellValue>(wire).unwrap(), value);
        }
        let legacy = "Review · 2026-11-30 10:15";
        assert_eq!(
            from_value::<CellValue>(json!({"kind":"creation_log","value":legacy})).unwrap(),
            CellValue::CreationLog(ItemAuditStamp {
                actor_name: legacy.into(),
                ..Default::default()
            })
        );
        for wire in [
            json!({"kind":"creation_log"}),
            json!({"kind":"creation_log","value":true}),
            json!({"kind":"last_updated","value":true}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
    }

    #[test]
    fn auto_number_round_trips_the_derived_text() {
        assert_eq!(
            to_value(ColumnKind::AutoNumber).unwrap(),
            json!("auto_number")
        );
        let value = CellValue::AutoNumber("P-1".into());
        assert_eq!(value.kind(), ColumnKind::AutoNumber);
        assert_eq!(value.content(), Some("P-1"));
        let wire = to_value(&value).unwrap();
        assert_eq!(wire["kind"], json!("auto_number"));
        assert_eq!(from_value::<CellValue>(wire).unwrap(), value);
        for wire in [
            json!({"kind":"auto_number"}),
            json!({"kind":"auto_number","value":true}),
            json!({"kind":"vote","value":"1"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
    }

    #[test]
    fn button_round_trips_the_text() {
        assert_eq!(to_value(ColumnKind::Button).unwrap(), json!("button"));
        let value = CellValue::Button("Click me".into());
        assert_eq!(value.kind(), ColumnKind::Button);
        assert_eq!(value.content(), Some("Click me"));
        let wire = to_value(&value).unwrap();
        assert_eq!(wire["kind"], json!("button"));
        assert_eq!(from_value::<CellValue>(wire).unwrap(), value);
        for wire in [
            json!({"kind":"button"}),
            json!({"kind":"button","value":true}),
            json!({"kind":"vote","value":"1"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
    }

    #[test]
    fn people_wire_round_trips_ids_and_rejects_malformed_frames() {
        assert_eq!(to_value(ColumnKind::People).unwrap(), json!("people"));
        let id = Uuid::from_u128(1);
        for value in [
            None,
            Some(PeopleValue::new(vec![id.to_string()])),
            Some(PeopleValue::new(vec![id.to_string(), format!("team:{id}")])),
            Some(PeopleValue::new(vec![
                id.to_string(),
                Uuid::from_u128(2).to_string(),
            ])),
        ] {
            let cell = CellValue::People(value.clone());
            assert_eq!(cell.kind(), ColumnKind::People);
            assert_eq!(
                cell.content(),
                value
                    .as_ref()
                    .and_then(|value| value.people().first().map(String::as_str))
            );
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("people"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
            assert!(
                TypedCell {
                    column_id: Uuid::from_u128(93),
                    item_id: Uuid::from_u128(94),
                    revision: 1,
                    value: cell,
                }
                .checked()
                .is_ok()
            );
        }
        for wire in [
            json!({"kind":"people"}),
            json!({"kind":"people","value":true}),
            json!({"kind":"vote","value":{"people":[]}}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        let cell = TypedCell {
            column_id: Uuid::from_u128(93),
            item_id: Uuid::from_u128(94),
            revision: 1,
            value: CellValue::People(None),
        };
        for value in [
            PeopleValue::new(vec!["not-a-uuid".to_owned()]),
            PeopleValue::new(vec![id.to_string(), id.to_string()]),
            PeopleValue::new(vec![format!("team:{id}"), format!("team:{id}")]),
            PeopleValue::new(vec!["team:not-a-uuid".into()]),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::People(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn phone_pair_preserves_raw_number_country_and_rejects_malformed_frames() {
        assert_eq!(to_value(ColumnKind::Phone).unwrap(), json!("phone"));
        for value in [
            None,
            Some(PhoneValue::new(
                "  +61 (0)7 5550 0100 #*  ".into(),
                Some("AU".into()),
            )),
            Some(PhoneValue::new("1😀".into(), None)),
            Some(PhoneValue::new(String::new(), Some(String::new()))),
        ] {
            let cell = CellValue::Phone(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Phone);
            assert_eq!(cell.content(), value.as_ref().map(PhoneValue::number));
            let wire = to_value(&cell).unwrap();
            assert_eq!(wire["kind"], json!("phone"));
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for wire in [
            json!({"kind":"phone"}),
            json!({"kind":"phone","value":"1"}),
            json!({"kind":"phone","value":1}),
            json!({"kind":"phone","value":false}),
            json!({"kind":"phone","value":{"number":"1"}}),
            json!({"kind":"phone","value":{"country":null}}),
            json!({"kind":"phone","value":{"number":null,"country":null}}),
            json!({"kind":"phone","value":{"number":"1","country":1}}),
            json!({"kind":"phone","value":{"number":"1","country":null,"label":null}}),
            json!({"kind":"phone","value":null,"text":"mixed"}),
            json!({"kind":"email","value":{"number":"1","country":null}}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        for wire in [
            r#"{"kind":"phone","value":{"number":"1","number":"2","country":null}}"#,
            r#"{"kind":"phone","value":{"number":"1","country":null,"country":"AU"}}"#,
            r#"{"kind":"phone","value":null,"value":null}"#,
        ] {
            assert!(serde_json::from_str::<CellValue>(wire).is_err());
        }
    }

    #[test]
    fn phone_snapshot_bounds_do_not_duplicate_server_number_or_country_grammar() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(41),
            item_id: Uuid::from_u128(42),
            revision: 1,
            value: CellValue::Phone(None),
        };
        for value in [
            PhoneValue::new("😀".repeat(50_000), Some("😀".repeat(500))),
            PhoneValue::new("not server-validated here".into(), Some("raw".into())),
            PhoneValue::new(String::new(), None),
        ] {
            assert!(
                TypedCell {
                    value: CellValue::Phone(Some(value)),
                    ..cell.clone()
                }
                .checked()
                .is_ok()
            );
        }
        for value in [
            PhoneValue::new("1".repeat(100_001), None),
            PhoneValue::new("1".into(), Some("x".repeat(1001))),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Phone(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
    }

    #[test]
    fn email_pair_preserves_nullable_label_and_requires_strict_address_fields() {
        assert_eq!(to_value(ColumnKind::Email).unwrap(), json!("email"));
        for value in [
            None,
            Some(EmailValue::new("Review+Tag@Example.INVALID".into(), None)),
            Some(EmailValue::new("a@b".into(), Some(String::new()))),
            Some(EmailValue::new(
                "\"a b\"@[x y]".into(),
                Some(" Label\t😀 ".into()),
            )),
        ] {
            let cell = CellValue::Email(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Email);
            assert_eq!(cell.content(), value.as_ref().map(EmailValue::address));
            assert_eq!(
                from_value::<CellValue>(to_value(&cell).unwrap()).unwrap(),
                cell
            );
        }
        for value in [
            json!("a@b"),
            json!(false),
            json!(1),
            json!([]),
            json!({"address":"a@b"}),
            json!({"label":null}),
            json!({"address":null,"label":null}),
            json!({"address":"a@b","label":true}),
            json!({"address":"a@b","label":null,"url":"x"}),
        ] {
            assert!(from_value::<CellValue>(json!({"kind":"email","value":value})).is_err());
        }
        for raw in [
            r#"{"kind":"email"}"#,
            r#"{"kind":"email","value":{"address":"a@b","address":"c@d","label":null}}"#,
            r#"{"kind":"email","value":{"address":"a@b","label":null,"label":"x"}}"#,
            r#"{"kind":"email","value":null,"value":null}"#,
            r#"{"kind":"link","value":{"address":"a@b","label":null}}"#,
        ] {
            assert!(serde_json::from_str::<CellValue>(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn email_snapshot_checks_pair_bounds_without_duplicating_server_grammar() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(1),
            item_id: Uuid::from_u128(2),
            revision: 1,
            value: CellValue::Email(None),
        };
        for value in [
            EmailValue::new("😀".repeat(50_000), Some("😀".repeat(500))),
            EmailValue::new("not server-validated here".into(), None),
        ] {
            assert!(
                TypedCell {
                    value: CellValue::Email(Some(value)),
                    ..cell.clone()
                }
                .checked()
                .is_ok()
            );
        }
        for value in [
            EmailValue::new(String::new(), None),
            EmailValue::new("x".repeat(100_001), None),
            EmailValue::new("x".into(), Some("x".repeat(1001))),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Email(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
        assert_ne!(
            CellValue::Email(Some(EmailValue::new("a@b".into(), None))),
            CellValue::Email(Some(EmailValue::new("a@b".into(), Some(String::new()))))
        );
    }

    #[test]
    fn link_payload_requires_both_typed_fields_and_preserves_raw_strings() {
        assert_eq!(to_value(ColumnKind::Link).unwrap(), json!("link"));
        for value in [
            None,
            Some(LinkValue::new(
                "https://Example.invalid/Exact ".into(),
                None,
            )),
            Some(LinkValue::new(
                "www.example.invalid".into(),
                Some(String::new()),
            )),
            Some(LinkValue::new(
                " javascript:alert(1)\t".into(),
                Some(" Label\r\n\t😀 ".into()),
            )),
        ] {
            let cell = CellValue::Link(value.clone());
            assert_eq!(cell.kind(), ColumnKind::Link);
            assert_eq!(cell.content(), value.as_ref().map(LinkValue::url));
            let wire = to_value(&cell).unwrap();
            assert_eq!(from_value::<CellValue>(wire).unwrap(), cell);
        }
        for value in [
            json!("https://example.invalid"),
            json!(true),
            json!(1),
            json!([]),
            json!({"url":"https://example.invalid"}),
            json!({"label":null}),
            json!({"url":null,"label":null}),
            json!({"url":"x","label":false}),
            json!({"url":"x","label":null,"time":null}),
        ] {
            assert!(from_value::<CellValue>(json!({"kind":"link","value":value})).is_err());
        }
        for wire in [
            r#"{"kind":"link"}"#,
            r#"{"kind":"link","value":null,"url":"x"}"#,
            r#"{"kind":"link","value":{"url":"x","url":"y","label":null}}"#,
            r#"{"kind":"link","value":{"url":"x","label":null,"label":"y"}}"#,
            r#"{"kind":"link","value":null,"value":{"url":"x","label":null}}"#,
            r#"{"kind":"date","value":{"url":"x","label":null}}"#,
        ] {
            assert!(serde_json::from_str::<CellValue>(wire).is_err(), "{wire}");
        }
    }

    #[test]
    fn link_snapshots_validate_utf16_and_dotnet_whitespace_without_url_policy() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(1),
            item_id: Uuid::from_u128(2),
            revision: 1,
            value: CellValue::Link(None),
        };
        for value in [
            LinkValue::new(format!("{}😀", "x".repeat(8190)), Some("😀".repeat(500))),
            LinkValue::new(" data:kept\t".into(), Some(String::new())),
            LinkValue::new("x\0\r\n\ty".into(), None),
            LinkValue::new("\u{200b}".into(), None),
        ] {
            assert!(
                TypedCell {
                    value: CellValue::Link(Some(value)),
                    ..cell.clone()
                }
                .checked()
                .is_ok()
            );
        }
        for value in [
            LinkValue::new(String::new(), None),
            LinkValue::new(
                "\t\r\n \u{0085}\u{00a0}\u{1680}\u{2007}\u{2028}\u{202f}\u{205f}\u{3000}".into(),
                None,
            ),
            LinkValue::new("x".repeat(8193), None),
            LinkValue::new("x".into(), Some(format!("{}x", "😀".repeat(500)))),
        ] {
            assert_eq!(
                TypedCell {
                    value: CellValue::Link(Some(value)),
                    ..cell.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
        let table = ColumnTable {
            actor_id: Uuid::from_u128(3),
            user_presentation: UserPresentation::default(),
            board_revision: 1,
            can_manage: false,
            columns: vec![BoardColumn {
                id: cell.column_id,
                title: "Link".into(),
                kind: ColumnKind::Link,
                position: 1,
                width: 160,
                revision: 1,
                legacy_field: None,
                is_imported_connection: false,
                connection_config: None,
                connected_boards: Vec::new(),
                button: None,
                auto_number: None,
                progress_tracking: None,
                status_completion: Vec::new(),
                formula: None,
                mirror: None,
                extraction: None,
                labels: Vec::new(),
            }],
            hidden_columns: Vec::new(),
            cells: vec![cell],
        };
        assert!(table.clone().checked().is_ok());
        let mut mixed = table;
        mixed.cells[0].value = CellValue::Text(None);
        assert_eq!(mixed.checked(), Err(EditError::Transport));
    }

    #[test]
    fn color_payload_preserves_case_and_requires_an_explicit_string_or_null() {
        assert_eq!(
            to_value(ColumnKind::ColorPicker).unwrap(),
            json!("color_picker")
        );
        for value in [
            None,
            Some("#000000"),
            Some("#ffffff"),
            Some("#ABCDEF"),
            Some("#aBc123"),
        ] {
            let wire = json!({"kind":"color_picker","value":value});
            let cell: CellValue = from_value(wire.clone()).unwrap();
            assert_eq!(cell, CellValue::ColorPicker(value.map(str::to_owned)));
            assert_eq!(cell.kind(), ColumnKind::ColorPicker);
            assert_eq!(cell.content(), value);
            assert_eq!(cell.color_hex(), value);
            assert_eq!(to_value(cell).unwrap(), wire);
        }
        for value in [json!(0), json!(false), json!([]), json!({"hex":"#123456"})] {
            assert!(from_value::<CellValue>(json!({"kind":"color_picker","value":value})).is_err());
        }
        for wire in [
            json!({"kind":"color_picker"}),
            json!({"kind":"colorPicker","value":"#123456"}),
            json!({"kind":"color_picker","value":"#123456","text":"mixed"}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        assert!(
            serde_json::from_str::<CellValue>(
                r##"{"kind":"color_picker","value":"#123456","value":null}"##
            )
            .is_err()
        );
        assert_eq!(CellValue::Text(Some("#123456".into())).color_hex(), None);
    }

    #[test]
    fn color_helper_and_snapshots_share_exact_ascii_validation_without_normalizing() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(1),
            item_id: Uuid::from_u128(2),
            revision: 1,
            value: CellValue::ColorPicker(None),
        };
        let table = |cell: TypedCell| ColumnTable {
            actor_id: Uuid::from_u128(3),
            user_presentation: UserPresentation::default(),
            board_revision: 1,
            can_manage: false,
            columns: vec![BoardColumn {
                id: cell.column_id,
                title: "Color picker".into(),
                kind: ColumnKind::ColorPicker,
                position: 1,
                width: 160,
                revision: 1,
                legacy_field: None,
                is_imported_connection: false,
                connection_config: None,
                connected_boards: Vec::new(),
                button: None,
                auto_number: None,
                progress_tracking: None,
                status_completion: Vec::new(),
                formula: None,
                mirror: None,
                extraction: None,
                labels: Vec::new(),
            }],
            hidden_columns: Vec::new(),
            cells: vec![cell],
        };
        assert!(table(cell.clone()).checked().is_ok());
        for value in ["#000000", "#FFFFFF", "#aBc123"] {
            let accepted = TypedCell {
                value: CellValue::ColorPicker(Some(value.into())),
                ..cell.clone()
            };
            assert_eq!(accepted.value.color_hex(), Some(value));
            assert!(accepted.clone().checked().is_ok());
            assert!(table(accepted).checked().is_ok());
        }
        for value in [
            "",
            "#fff",
            "ffffff",
            "#ffffffff",
            "#GG0000",
            " #123456",
            "#123456 ",
            "#１２３ＡＢＣ",
            "#12345\n",
            "＃123456",
            "#12345g",
            "#1234é",
        ] {
            let malformed = TypedCell {
                value: CellValue::ColorPicker(Some(value.into())),
                ..cell.clone()
            };
            assert_eq!(malformed.value.color_hex(), None, "{value}");
            assert_eq!(
                malformed.clone().checked().unwrap_err(),
                EditError::Transport,
                "{value}"
            );
            assert_eq!(
                table(malformed).checked().unwrap_err(),
                EditError::Transport,
                "{value}"
            );
        }
        let other = TypedCell {
            value: CellValue::Text(Some("#123456".into())),
            ..cell
        };
        assert_eq!(table(other).checked().unwrap_err(), EditError::Transport);
    }

    #[test]
    fn checkbox_payload_preserves_false_and_null_and_rejects_coercion_or_mixed_fields() {
        for value in [Some(true), Some(false), None] {
            let wire = json!({"kind":"checkbox","value":value});
            let cell: CellValue = from_value(wire.clone()).unwrap();
            assert_eq!(cell, CellValue::Checkbox(value));
            assert_eq!(cell.kind(), ColumnKind::Checkbox);
            assert_eq!(
                cell.content(),
                value.map(|value| if value { "true" } else { "false" })
            );
            assert_eq!(to_value(cell).unwrap(), wire);
        }
        for value in [
            json!("false"),
            json!(0),
            json!(1),
            json!([]),
            json!({"checked":false}),
        ] {
            assert!(from_value::<CellValue>(json!({"kind":"checkbox","value":value})).is_err());
        }
        for wire in [
            json!({"kind":"checkbox"}),
            json!({"kind":"checkbox","value":false,"text":"mixed"}),
            json!({"kind":"checkbox","value":false,"checked":true}),
            json!({"kind":"unknown","value":false}),
        ] {
            assert!(from_value::<CellValue>(wire).is_err());
        }
        for kind in [
            "text",
            "long_text",
            "status",
            "number",
            "rating",
            "color_picker",
        ] {
            assert!(from_value::<CellValue>(json!({"kind":kind,"value":false})).is_err());
        }
        assert!(
            from_value::<CellEdit>(
                json!({"revision":1,"value":{"kind":"checkbox","value":false},"checked":true})
            )
            .is_err()
        );
    }

    #[test]
    fn number_payload_keeps_exact_digits_and_uses_typed_strings() {
        for value in ["9007199254740993", "-0.1234567890123456789012345678"] {
            let wire = json!({"kind":"number","value":value});
            let number: CellValue = from_value(wire.clone()).unwrap();
            assert_eq!(number.kind(), ColumnKind::Number);
            assert_eq!(number.content(), Some(value));
            assert_eq!(to_value(number).unwrap(), wire);
        }
        assert!(from_value::<CellValue>(json!({"kind":"number","value":1.5})).is_err());
    }

    #[test]
    fn date_payload_requires_both_fields_without_coercion_or_duplicate_keys() {
        for (date, time) in [
            ("0001-01-01", None),
            ("2024-02-29", Some("00:00:00")),
            ("9999-12-31", Some("23:59:59")),
        ] {
            let expected = DateValue::new(date.into(), time.map(str::to_owned));
            let wire = json!({"kind":"date","value":{"date":date,"time":time}});
            let cell: CellValue = from_value(wire.clone()).unwrap();
            assert_eq!(cell, CellValue::Date(Some(expected)));
            assert_eq!(cell.kind(), ColumnKind::Date);
            assert_eq!(cell.content(), Some(date));
            assert_eq!(to_value(cell).unwrap(), wire);
        }
        for value in [
            json!("2024-02-29"),
            json!(true),
            json!(0),
            json!([]),
            json!({}),
            json!({"date":"2024-02-29"}),
            json!({"time":null}),
            json!({"date":null,"time":null}),
            json!({"date":"2024-02-29","time":0}),
            json!({"date":"2024-02-29","time":null,"text":"mixed"}),
        ] {
            assert!(from_value::<CellValue>(json!({"kind":"date","value":value})).is_err());
        }
        for wire in [
            r#"{"kind":"date","value":{"date":"2024-02-29","date":"2024-03-01","time":null}}"#,
            r#"{"kind":"date","value":{"date":"2024-02-29","time":null,"time":"12:00:00"}}"#,
        ] {
            assert!(serde_json::from_str::<CellValue>(wire).is_err());
        }
    }

    #[test]
    fn date_snapshots_and_acknowledgements_reject_noncanonical_or_impossible_values() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(1),
            item_id: Uuid::from_u128(2),
            revision: 1,
            value: CellValue::Date(None),
        };
        let table = |cell: TypedCell| ColumnTable {
            actor_id: Uuid::from_u128(3),
            user_presentation: UserPresentation::default(),
            board_revision: 1,
            can_manage: false,
            columns: vec![BoardColumn {
                id: cell.column_id,
                title: "Date".into(),
                kind: ColumnKind::Date,
                position: 1,
                width: 160,
                revision: 1,
                legacy_field: None,
                is_imported_connection: false,
                connection_config: None,
                connected_boards: Vec::new(),
                button: None,
                auto_number: None,
                progress_tracking: None,
                status_completion: Vec::new(),
                formula: None,
                mirror: None,
                extraction: None,
                labels: Vec::new(),
            }],
            hidden_columns: Vec::new(),
            cells: vec![cell],
        };
        assert!(table(cell.clone()).checked().is_ok());
        for (date, time) in [
            ("0001-01-01", None),
            ("2000-02-29", Some("00:00:00")),
            ("2024-02-29", Some("12:34:56")),
            ("9999-12-31", Some("23:59:59")),
        ] {
            let value = TypedCell {
                value: CellValue::Date(Some(DateValue::new(date.into(), time.map(str::to_owned)))),
                ..cell.clone()
            };
            assert!(value.clone().checked().is_ok());
            assert!(table(value).checked().is_ok());
        }
        for (date, time) in [
            ("0000-01-01", None),
            ("10000-01-01", None),
            ("1900-02-29", None),
            ("2023-02-29", None),
            ("2024-04-31", None),
            ("2024-00-01", None),
            ("2024-01-00", None),
            ("2024-1-01", None),
            (" 2024-01-01", None),
            ("2024-01-01T00:00:00", None),
            ("２０２４-01-01", None),
            ("2024-01-01", Some("12:34")),
            ("2024-01-01", Some("24:00:00")),
            ("2024-01-01", Some("12:60:00")),
            ("2024-01-01", Some("12:34:60")),
            ("2024-01-01", Some("12:34:56.1")),
            ("2024-01-01", Some("12:34:56Z")),
            ("2024-01-01", Some("１２:34:56")),
        ] {
            let value = TypedCell {
                value: CellValue::Date(Some(DateValue::new(date.into(), time.map(str::to_owned)))),
                ..cell.clone()
            };
            assert_eq!(
                value.clone().checked(),
                Err(EditError::Transport),
                "{date} {time:?}"
            );
            assert_eq!(
                table(value).checked(),
                Err(EditError::Transport),
                "{date} {time:?}"
            );
        }
    }

    #[test]
    fn number_snapshots_and_acknowledgements_reject_malformed_accepted_values() {
        let cell = TypedCell {
            column_id: Uuid::from_u128(1),
            item_id: Uuid::from_u128(2),
            revision: 1,
            value: CellValue::Number(Some("0.1234567890123456789012345678".into())),
        };
        let table = |cell: TypedCell| ColumnTable {
            actor_id: Uuid::from_u128(3),
            user_presentation: UserPresentation::default(),
            board_revision: 1,
            can_manage: false,
            columns: vec![BoardColumn {
                id: cell.column_id,
                title: "Numbers".into(),
                kind: ColumnKind::Number,
                position: 1,
                width: 160,
                revision: 1,
                legacy_field: None,
                is_imported_connection: false,
                connection_config: None,
                connected_boards: Vec::new(),
                button: None,
                auto_number: None,
                progress_tracking: None,
                status_completion: Vec::new(),
                formula: None,
                mirror: None,
                extraction: None,
                labels: Vec::new(),
            }],
            hidden_columns: Vec::new(),
            cells: vec![cell],
        };
        assert!(cell.clone().checked().is_ok());
        assert!(table(cell.clone()).checked().is_ok());
        for value in [
            "",
            "+1",
            " 1",
            "1e3",
            "NaN",
            "1.2.3",
            ".1",
            "1.",
            "01",
            "-0.00",
            "79228162514264337593543950336",
            "0.00000000000000000000000000001",
        ] {
            let invalid = TypedCell {
                value: CellValue::Number(Some(value.into())),
                ..cell.clone()
            };
            assert_eq!(
                invalid.clone().checked(),
                Err(EditError::Transport),
                "{value}"
            );
            assert_eq!(
                table(invalid).checked(),
                Err(EditError::Transport),
                "{value}"
            );
        }
        for value in [
            None,
            Some("0.00"),
            Some("-9007199254740993"),
            Some("79228162514264337593543950335"),
        ] {
            assert!(
                TypedCell {
                    value: CellValue::Number(value.map(str::to_owned)),
                    ..cell.clone()
                }
                .checked()
                .is_ok()
            );
        }
    }

    #[test]
    fn number_totals_keep_scale_and_exact_digits_beyond_database_capacity() {
        assert_eq!(sum_number_texts([]), "0");
        for (values, expected) in [
            (vec!["9007199254740993", "0.1", "0.2"], "9007199254740993.3"),
            (
                vec![
                    "0.0000000000000000000000000001",
                    "0.0000000000000000000000000002",
                ],
                "0.0000000000000000000000000003",
            ),
            (vec!["1.200", "-1.2"], "0.000"),
            (vec!["-9.50", "2", "-0.005"], "-7.505"),
            (vec!["-10", "25.00", "-14.99"], "0.01"),
            (
                vec![
                    "79228162514264337593543950335",
                    "79228162514264337593543950335",
                ],
                "158456325028528675187087900670",
            ),
            (vec!["-0.00", "0"], "0.00"),
            (vec!["1", "-0.01", "-0.99", "2.0000"], "2.0000"),
        ] {
            assert_eq!(sum_number_texts(values), expected);
        }
    }

    #[test]
    fn column_creation_defaults_to_replay_and_positive_revision_updates_definition() {
        let value = json!({"id":Uuid::from_u128(1),"board_revision":2,"title":"Notes","kind":"text","position":1,"width":160});
        let mut input: CreateColumn = from_value(value).unwrap();
        assert_eq!(input.column_revision, 0);
        input.column_revision = 3;
        assert_eq!(to_value(input).unwrap()["column_revision"], 3);
    }

    #[test]
    fn column_snapshots_require_strict_bounded_personal_presentation() {
        let table = ColumnTable {
            actor_id: Uuid::from_u128(1),
            user_presentation: UserPresentation::default(),
            board_revision: 1,
            can_manage: false,
            columns: Vec::new(),
            hidden_columns: Vec::new(),
            cells: Vec::new(),
        };
        let wire = to_value(&table).unwrap();
        assert_eq!(
            wire["user_presentation"],
            json!({"revision":0,"date_format":"day_first","time_format":"twenty_four_hour"})
        );
        assert_eq!(
            from_value::<ColumnTable>(wire.clone())
                .unwrap()
                .checked()
                .unwrap(),
            table
        );
        assert_eq!(table.user_presentation.calendar_today(), None);
        assert_eq!(table.user_presentation.calendar_week_start(), None);
        for (week_start, encoded) in [
            (UserWeekStart::Monday, "monday"),
            (UserWeekStart::Sunday, "sunday"),
        ] {
            let expected = ColumnTable {
                user_presentation: UserPresentation::default().with_calendar_week_start(week_start),
                ..table.clone()
            };
            let dated = to_value(&expected).unwrap();
            assert_eq!(dated["user_presentation"]["calendar_week_start"], encoded);
            let accepted = from_value::<ColumnTable>(dated).unwrap().checked().unwrap();
            assert_eq!(
                accepted.user_presentation.calendar_week_start(),
                Some(week_start)
            );
            assert_eq!(accepted, expected);
        }
        for week_start in [json!("Monday"), json!("reference"), json!(""), json!(1)] {
            let mut invalid = wire.clone();
            invalid["user_presentation"]["calendar_week_start"] = week_start;
            assert!(from_value::<ColumnTable>(invalid).is_err());
        }
        for today in ["0001-01-01", "2024-02-29", "9999-12-31"] {
            let expected = ColumnTable {
                user_presentation: UserPresentation::default().with_calendar_today(today.into()),
                ..table.clone()
            };
            let dated = to_value(&expected).unwrap();
            assert_eq!(dated["user_presentation"]["calendar_today"], today);
            let accepted = from_value::<ColumnTable>(dated).unwrap().checked().unwrap();
            assert_eq!(accepted.user_presentation.calendar_today(), Some(today));
            assert_eq!(accepted, expected);
        }
        for today in [
            "",
            "0000-01-01",
            "2023-02-29",
            "2024-04-31",
            "2024-13-01",
            "2024-2-01",
            "2024-02-29T00:00:00Z",
        ] {
            let mut invalid = wire.clone();
            invalid["user_presentation"]["calendar_today"] = json!(today);
            assert_eq!(
                from_value::<ColumnTable>(invalid).unwrap().checked(),
                Err(EditError::Transport)
            );
        }
        let mut missing = wire.clone();
        missing.as_object_mut().unwrap().remove("user_presentation");
        assert!(from_value::<ColumnTable>(missing).is_err());
        for revision in [0, i64::from(i32::MAX)] {
            for date_format in [UserDateFormat::DayFirst, UserDateFormat::MonthFirst] {
                for time_format in [UserTimeFormat::TwelveHour, UserTimeFormat::TwentyFourHour] {
                    let expected = ColumnTable {
                        user_presentation: UserPresentation::new(
                            revision,
                            date_format,
                            time_format,
                        ),
                        ..table.clone()
                    };
                    assert_eq!(
                        from_value::<ColumnTable>(to_value(&expected).unwrap())
                            .unwrap()
                            .checked()
                            .unwrap(),
                        expected
                    );
                }
            }
        }
        for revision in [-1, i64::from(i32::MAX) + 1, i64::MAX] {
            assert_eq!(
                ColumnTable {
                    user_presentation: UserPresentation {
                        revision,
                        ..Default::default()
                    },
                    ..table.clone()
                }
                .checked(),
                Err(EditError::Transport)
            );
        }
        for presentation in [
            json!(null),
            json!({}),
            json!({"revision":0,"date_format":"day_first"}),
            json!({"revision":0,"time_format":"twenty_four_hour"}),
            json!({"date_format":"day_first","time_format":"twenty_four_hour"}),
            json!({"revision":0,"date_format":"iso","time_format":"twenty_four_hour"}),
            json!({"revision":0,"date_format":"day_first","time_format":"locale"}),
            json!({"revision":0,"date_format":"day_first","time_format":"twenty_four_hour","actor":"extra"}),
        ] {
            let mut invalid = wire.clone();
            invalid["user_presentation"] = presentation;
            assert!(from_value::<ColumnTable>(invalid).is_err());
        }
    }
}
