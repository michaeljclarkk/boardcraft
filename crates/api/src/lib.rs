//! Serialisable Boardcraft wire contracts shared by clients and the server.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod activity;
mod archive;
mod automation;
mod columns;
mod conversations;
mod directory;
mod files;
pub mod plugins;
pub use conversations::{
    ChangePost, ConversationPage, ConversationPost, ConversationReplies, LinkedUpdate,
    MAX_POST_ATTACHMENTS, POST_ATTACHMENTS_LIMIT, POST_BODY_LIMIT, POST_PAGE_SIZE, PostAction,
    PostAttachment, PostContentError, PostMentionTarget, PostReaction, PostReader, PostSeenPage,
    PostSeenRequest, SavePost, WorkspaceChatChannel, WorkspaceChatDetail, WorkspaceChatMessage,
    WorkspaceChatPage,
};
mod scheduled;
pub use files::{
    FILE_PAGE_SIZE, FileEntry, FilePage, MAXIMUM_FILE_BYTES, MAXIMUM_STORED_FILE_BYTES,
    RemoveColumnFile, UploadColumnFile, UploadItemFile,
};
pub use scheduled::{
    SCHEDULED_PAGE_SIZE, SCHEDULED_POST_FORMAT, SchedulePostInput, ScheduledPost,
    ScheduledPostPage, ScheduledPostState,
};
mod connections;
mod global_search;
mod group_fields;
mod home;
mod integrations;
mod item_import;
mod item_placement;
mod main_table;
mod my_work;
mod notifications;
mod quick_search;
mod realtime;
mod settings;
mod status;
mod table_command;
mod table_contract;
mod views;
mod workspace;
pub use activity::{
    ActivityEntry, BoardLogEntry, BoardLogPage, BoardLogQuery, CapturedActivityEntry,
    CapturedActivityPage, captured_activity_path,
};
pub use archive::{ArchiveRead, ArchivedGroup, ArchivedItem, RecoveryColumn, RecoveryRequest};
pub use automation::{
    AutomationAction, AutomationActionGroup, AutomationActionKind, AutomationCatalog,
    AutomationChoice, AutomationColumn, AutomationCondition, AutomationConditionMode,
    AutomationConditionOperator, AutomationDateBasis, AutomationDefinition, AutomationHistory,
    AutomationItem, AutomationOutcome, AutomationPerson, AutomationRecipient, AutomationRule,
    AutomationRun, AutomationTrigger, AutomationTriggerKind, ResolveAutomationRule,
    RuleDisposition, SaveAutomationRule,
};
pub use columns::{
    AutoNumberSettings, BoardColumn, ButtonColumnSettings, ButtonOutcome, CellEdit, CellValue,
    ChangeTimeSession, ColumnKind, ColumnLabelInput, ColumnSaveError, ColumnState, ColumnTable,
    CountryValue, CreateColumn, DateValue, DocValue, DropdownOption, DropdownValue, EmailValue,
    ExtractionAvailability, ExtractionError, ExtractionMode, ExtractionRequest, ExtractionResult,
    ExtractionSettings, FormulaScope, FormulaSettings, FormulaValue, ItemAuditStamp, LinkValue,
    LocationValue, MirrorBoardChoice, MirrorColumnChoice, MirrorNumbers, MirrorSettings,
    MirrorTarget, MirrorValue, MirroredValue, PeopleValue, PhoneValue, ProgressTrackingSettings,
    ProgressWeight, ReorderColumns, SaveDropdownOptions, SaveExtractedValue, SetColumnState,
    StatusCompletionLabel, TagsValue, TimeSessionAction, TimeSessionOutcome, TimeTrackingValue,
    TimelineValue, TrackedHistory, TrackedSession, TypedCell, UserDateFormat, UserPresentation,
    UserTimeFormat, VoteValue, checked_mirror_choices, sum_number_texts,
};
pub use connections::{
    ConnectionBoardChoice, ConnectionBoardPage, ConnectionCell, ConnectionConfig,
    ConnectionItemChoice, ConnectionItemPage, ConnectionLink, ConnectionPreview,
    SaveBoardConnections, TeamName,
};
pub use directory::{DirectoryUser, encode_query};
pub use global_search::*;
pub use group_fields::GroupFields;
pub use home::{HomeData, HomeDestination, HomeWorkspace, ThemePalette};
pub use integrations::{BoardIntegration, SaveBoardIntegration};
pub use item_import::{
    AccountImportCatalog, AccountImportDetail, AccountImportDetails, AccountImportRun,
    ITEM_IMPORT_SIZE_MESSAGE, ItemImportColumn, ItemImportConfig, ItemImportDuplicates,
    ItemImportError, ItemImportIssue, ItemImportPerson, ItemImportPreview, ItemImportReceipt,
    ItemImportRecord, ItemImportState, MAXIMUM_ITEM_IMPORT_BYTES, MAXIMUM_ITEM_IMPORT_RESPONSE,
    account_chunk_body, decode_account_file, item_import_upload_path,
};
pub use item_placement::ItemReorder;
pub use main_table::{
    GroupSelection, MainTableRead, RangeSelection, RangeSelectionGroup, TableStructure, TableWindow,
};
pub use my_work::{
    CreateMyWorkItem, CreatedMyWorkItem, MY_WORK_WEB_PATH, MyWorkBoard, MyWorkBucket,
    MyWorkBucketKind, MyWorkColumn, MyWorkData, MyWorkGroup, MyWorkInput, MyWorkItem, MyWorkPerson,
    MyWorkPreferences, MyWorkStatus, SaveMyWorkPreferences,
};
pub use notifications::{InboxNotification, NotificationInbox};
pub use quick_search::{QuickSearchKind, QuickSearchPage, QuickSearchRow, quick_search_path};
pub use realtime::{ChangeDecoder, ChangeEvent, ChangeKind};
pub use settings::{
    NotificationPreferences, NotificationSettings, PROFILE_TITLE_LIMIT, PalEdit, PalModel,
    PalPersonal, PalProvider, PalSelection, PalSettings, PalTool, PersonalEdit, PersonalProfile,
    PersonalSettings, SaveNotificationSettings, SaveProfileTitle, ThemeState,
    UserNotificationChannels, UserProfile, UserRegionalPreferences, UserSchedule, UserTimeOff,
    UserWorkingStatus, profile_title_value,
};
pub use status::{
    SaveStatusDefaults, SavedStatusLabel, StatusCell, StatusChoice, StatusDefaultLabel,
    StatusDefaults, StatusEdit, StatusLabelEdit, StatusLabelRevisions, StatusLabels, StatusTable,
};
pub use table_command::{
    ColumnMapping, MAXIMUM_SELECTION_EXPORT_BYTES, RootAction, SELECTION_EXPORT_CONTENT_TYPE,
    SelectionAction, SelectionExportError, TableCommand,
};
pub use table_contract::{GroupColumnSummary, MainTableGroup};
pub use views::*;
pub use workspace::{
    BoardCatalog, BoardRecord, ChangeBoardState, CopyBoardStructure, CreateBoard, MoveBoard,
    RenameBoard, SetBoardAccess, SetBoardFolder, SetBoardTemplate, WorkspaceAsset,
    WorkspaceCollaborator, WorkspaceDetails,
};

mod response;
pub use response::{Meta, decode_segment};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedItem {
    pub id: Uuid,
    pub title: String,
    pub revision: i64,
    /// Set when this row is a subitem of a root row on the same board.
    #[serde(default)]
    pub parent_item_id: Option<Uuid>,
    #[serde(default)]
    pub group_id: Option<String>,
    /// Root item updates which are not deleted, as shown on the row bubble.
    #[serde(default, alias = "updateCount")]
    pub update_count: u32,
}

pub const BOARD_ACCESS_HEADER: &str = "boardcraft-board-access";

/// Public request label, not a credential. Only the disposable loopback host accepts it.
pub const DISPOSABLE_VIEWER: &str = "disposable-viewer";
pub const VIEWER_BOARD_PATH: &str = "/viewer-board";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSummary {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
}

pub struct BoardRead {
    pub rows: Vec<SavedItem>,
    pub can_edit: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameEdit {
    pub title: String,
    pub revision: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditError {
    PostContent(PostContentError),
    IncomingItemEmailNotConfigured,
    SessionRejected,
    PermissionDenied,
    AccessUnavailable,
    InvalidDraft,
    ViewValidation(ViewValidation),
    NumberFormat,
    NumberInexact,
    DateClock,
    DateRange,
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
    TagsFormat,
    ConnectionTextConfirmation,
    DependencyCycle,
    DependencyExists,
    ButtonAutomationRequired,
    TextLimit,
    LinkFormat,
    SelectionParent,
    SelectionNested,
    SelectionGroup,
    SelectionMapAll,
    SelectionMapType,
    SelectionMapRepeat,
    SelectionMapDependency,
    SelectionMapFormula,
    SelectionMapConnections,
    SelectionMapLabels,
    SelectionMapColumnLimit,
    SelectionMapLabelLimit,
    Conflict,
    Missing,
    HostFault,
    Network,
    Transport,
}

impl EditError {
    /// Decode one typed validation code, shared by HTTP bodies and GraphQL
    /// error extensions.
    pub fn from_code(code: &str) -> Self {
        if let Some(reason) = PostContentError::from_code(code) {
            return Self::PostContent(reason);
        }
        if let Some(reason) = ViewValidation::from_code(code) {
            return Self::ViewValidation(reason);
        }
        match code {
            "incoming_item_email_not_configured" => Self::IncomingItemEmailNotConfigured,
            "number_format" => Self::NumberFormat,
            "number_inexact" => Self::NumberInexact,
            "date_clock" => Self::DateClock,
            "date_range" => Self::DateRange,
            "email_format" => Self::EmailFormat,
            "phone_format" => Self::PhoneFormat,
            "phone_country" => Self::PhoneCountry,
            "hour_format" => Self::HourFormat,
            "country_format" => Self::CountryFormat,
            "week_start" => Self::WeekStart,
            "location_format" => Self::LocationFormat,
            "location_coordinate" => Self::LocationCoordinate,
            "timeline_range" => Self::TimelineRange,
            "world_clock_zone" => Self::WorldClockZone,
            "doc_format" => Self::DocFormat,
            "vote_voters" => Self::VoteVoters,
            "people_voters" => Self::PeopleVoters,
            "tags_format" => Self::TagsFormat,
            "preserve_connection_text" => Self::ConnectionTextConfirmation,
            "dependency_cycle" => Self::DependencyCycle,
            "dependency_exists" => Self::DependencyExists,
            "button_automation_required" => Self::ButtonAutomationRequired,
            "text_limit" => Self::TextLimit,
            "link_format" => Self::LinkFormat,
            "selection_parent" => Self::SelectionParent,
            "selection_nested" => Self::SelectionNested,
            "selection_group" => Self::SelectionGroup,
            "selection_map_all" => Self::SelectionMapAll,
            "selection_map_type" => Self::SelectionMapType,
            "selection_map_repeat" => Self::SelectionMapRepeat,
            "selection_map_dependency" => Self::SelectionMapDependency,
            "selection_map_formula" => Self::SelectionMapFormula,
            "selection_map_connections" => Self::SelectionMapConnections,
            "selection_map_labels" => Self::SelectionMapLabels,
            "selection_map_column_limit" => Self::SelectionMapColumnLimit,
            "selection_map_label_limit" => Self::SelectionMapLabelLimit,
            _ => Self::InvalidDraft,
        }
    }

    pub fn selection_message(self) -> Option<&'static str> {
        Some(match self {
            Self::SelectionParent => "Choose an active top-level parent on this board.",
            Self::SelectionNested => {
                "Items with subitems cannot become nested subitems. Move or convert their children first."
            }
            Self::SelectionGroup => "Choose an active destination group on the destination board.",
            Self::SelectionMapAll => {
                "Map every source data column, including retained columns. Choose a compatible destination or create a new column to preserve its values."
            }
            Self::SelectionMapType => {
                "Choose an active independent destination column of the same type."
            }
            Self::SelectionMapRepeat => {
                "Two source columns cannot overwrite the same destination column."
            }
            Self::SelectionMapDependency => {
                "Map dependencies to the existing Dependency column on the destination board."
            }
            Self::SelectionMapFormula => {
                "Cross-board moves require formula-reference mapping, which is not available yet. The current board and formulas are retained."
            }
            Self::SelectionMapConnections => {
                "Moving linked items to another board requires connection-column mapping, which is not available yet. Their connections and current board are retained."
            }
            Self::SelectionMapLabels => {
                "A retained status or dropdown value has no matching label. Restore its label before moving."
            }
            Self::SelectionMapColumnLimit => "The destination would exceed 200 active columns.",
            Self::SelectionMapLabelLimit => {
                "The destination status column would exceed 250 retained labels."
            }
            _ => return None,
        })
    }

    /// Decode only the bounded typed validation frame carried by a 422 response.
    pub fn from_validation_body(body: &str) -> Self {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Frame<'a> {
            code: &'a str,
        }
        if body.len() > 128 {
            return Self::InvalidDraft;
        }
        match serde_json::from_str::<Frame<'_>>(body).map(|frame| frame.code) {
            Ok(code) => Self::from_code(code),
            Err(_) => Self::InvalidDraft,
        }
    }
}

/// Wire credentials have no Debug implementation, and are sent only in the POST body.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_password: Option<String>,
    pub identifier: String,
    pub password: String,
}

/// The one-time capability and password must never appear in diagnostics.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSetup {
    pub token: String,
    pub name: String,
    pub email: String,
    pub password: String,
    pub workspace: String,
}

impl WorkspaceSetup {
    pub fn validate(&self) -> Result<(), &'static str> {
        let text = |s: &str, max| {
            !s.trim().is_empty()
                && !s.chars().any(char::is_control)
                && s.encode_utf16().count() <= max
        };
        if !text(&self.name, 100) {
            return Err("Enter your name (up to 100 characters).");
        }
        if !text(&self.email, 320)
            || self.email.contains(char::is_whitespace)
            || !self.email.split_once('@').is_some_and(|(user, host)| {
                !user.is_empty()
                    && !host.is_empty()
                    && !host.contains('@')
                    && !host.starts_with('.')
                    && !host.ends_with('.')
            })
        {
            return Err("Enter a valid email address.");
        }
        if self.password.chars().count() < 8 || self.password.encode_utf16().count() > 1024 {
            return Err("Use a password of 8 to 1024 characters.");
        }
        if !text(&self.workspace, 100) {
            return Err("Enter a workspace name (up to 100 characters).");
        }
        Ok(())
    }
}

pub mod teams;

pub use boardcraft_core as core;
pub use boardcraft_core::{REACTIONS, can_add_reaction, can_remove_reaction};
pub use status::checked_status_defaults;
