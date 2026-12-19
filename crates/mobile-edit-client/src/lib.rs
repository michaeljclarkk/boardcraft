//! Blocking native client. Call from a worker when loading or saving an editor.
use std::net::Ipv4Addr;
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

#[cfg(not(target_family = "wasm"))]
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
#[cfg(not(target_family = "wasm"))]
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
mod activity;
mod archive;
mod automation;
mod columns;
mod conversations;
#[path = "../../board/src/store/conversations/reactions.rs"]
mod reactions;
pub use reactions::REACTIONS;
mod directory;
mod files;
pub use conversations::{
    ChangePost, ConversationPage, ConversationPost, ConversationReplies, LinkedUpdate,
    MAX_POST_ATTACHMENTS, POST_ATTACHMENTS_LIMIT, POST_BODY_LIMIT, POST_PAGE_SIZE, PostAction,
    PostAttachment, PostContentError, PostMentionTarget, PostReaction, PostReader, PostSeenPage,
    PostSeenRequest, SavePost, WorkspaceChatChannel, WorkspaceChatDetail, WorkspaceChatMessage,
    WorkspaceChatPage,
};
mod scheduled;
pub use scheduled::{
    SCHEDULED_PAGE_SIZE, SCHEDULED_POST_FORMAT, SchedulePostInput, ScheduledPost,
    ScheduledPostPage, ScheduledPostState,
};
pub mod gql;
pub use files::{
    FILE_PAGE_SIZE, FileEntry, FilePage, MAXIMUM_FILE_BYTES, MAXIMUM_STORED_FILE_BYTES,
    RemoveColumnFile, UploadColumnFile, UploadItemFile,
};
mod connections;
mod global_search;
mod group_fields;
#[cfg(not(target_family = "wasm"))]
mod group_order;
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
    ActivityEntry, BoardLogEntry, BoardLogQuery, BoardLogPage, CapturedActivityEntry, CapturedActivityPage, captured_activity_path,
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
    AccountImportCatalog, AccountImportRun, AccountImportDetails, AccountImportDetail, account_chunk_body, decode_account_file,
    ITEM_IMPORT_SIZE_MESSAGE, ItemImportColumn, ItemImportConfig, ItemImportDuplicates,
    ItemImportError, ItemImportIssue, ItemImportPerson, ItemImportPreview, ItemImportReceipt,
    ItemImportRecord, ItemImportState, MAXIMUM_ITEM_IMPORT_BYTES, MAXIMUM_ITEM_IMPORT_RESPONSE,
    item_import_upload_path,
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
#[cfg(not(target_family = "wasm"))]
pub use realtime::ChangeFeed;
pub use realtime::{ChangeDecoder, ChangeEvent, ChangeKind};
pub use settings::{
    PalEdit, PalModel, PalPersonal, PalProvider, PalSelection, PalSettings, PalTool,
    NotificationPreferences, NotificationSettings, PROFILE_TITLE_LIMIT, PersonalEdit,
    PersonalProfile, PersonalSettings, SaveNotificationSettings, SaveProfileTitle, ThemeState,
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

/// One case-insensitive item-title filter rule shared by desktop, browser and
/// Android. The stored filter is data, never a pattern.
pub fn view_filter_matches(filter: &str, title: &str) -> bool {
    let filter = filter.trim();
    filter.is_empty() || title.to_lowercase().contains(&filter.to_lowercase())
}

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

/// A numeric IPv4 HTTP origin, carried over loopback or a private tailnet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerAddress {
    host: Ipv4Addr,
    port: u16,
}

impl ServerAddress {
    /// Require a unicast server address and a nonzero listening port.
    pub fn new(host: Ipv4Addr, port: u16) -> Result<Self, EditError> {
        if port == 0 || host.is_unspecified() || host.is_multicast() || host.is_broadcast() {
            return Err(EditError::InvalidDraft);
        }
        Ok(Self { host, port })
    }

    /// Preserve the existing loopback client's zero-port offline sentinel.
    pub fn loopback(port: u16) -> Self {
        Self {
            host: Ipv4Addr::LOCALHOST,
            port,
        }
    }

    pub fn host(self) -> Ipv4Addr {
        self.host
    }

    pub fn port(self) -> u16 {
        self.port
    }

    pub fn origin(self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    /// Parse an address a person typed into a server field. Boardcraft's
    /// native HTTP origin is always `http://host:port`: no credentials, path,
    /// query or fragment are accepted. IPv4 literals and loopback work on every
    /// target; hostnames are resolved on native clients and must yield an IPv4
    /// address because the transport does not carry a TLS/DNS identity.
    pub fn parse_input(value: &str) -> Result<Self, &'static str> {
        let value = value.trim();
        if value.is_empty() {
            return Err("Enter the Boardcraft server URL.");
        }
        if value.len() > 2048 {
            return Err("The server URL is too long.");
        }
        let Some(rest) = value.strip_prefix("http://") else {
            return Err("Start the server URL with http://, for example http://192.168.1.20:5085.");
        };
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if rest.is_empty()
            || rest.contains(['/', '?', '#', '@', '\\'])
            || rest.chars().any(char::is_whitespace)
        {
            return Err("Enter only the server address, for example http://192.168.1.20:5085.");
        }
        let Some((host, port)) = rest.rsplit_once(':') else {
            return Err("Include the server port, for example http://192.168.1.20:5085.");
        };
        if host.is_empty() || host.contains(':') {
            return Err(
                "Enter a server hostname or IPv4 address, for example http://192.168.1.20:5085.",
            );
        }
        let port: u16 = port
            .parse()
            .ok()
            .filter(|port| *port != 0)
            .ok_or("Enter the server port, for example http://192.168.1.20:5085.")?;
        if let Ok(ip) = host.parse::<Ipv4Addr>() {
            return Self::new(ip, port).map_err(|_| "Enter a valid server IPv4 address.");
        }
        let host = host.trim_end_matches('.');
        if host.eq_ignore_ascii_case("localhost") {
            return Ok(Self::loopback(port));
        }
        if host.is_empty()
            || host.len() > 253
            || !host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
        {
            return Err(
                "Enter a server hostname or IPv4 address, for example http://192.168.1.20:5085.",
            );
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = host;
            return Err("Use the server's IPv4 address in this build.");
        }
        #[cfg(not(target_family = "wasm"))]
        {
            use std::net::{SocketAddr, ToSocketAddrs};
            let addresses = (host, port)
                .to_socket_addrs()
                .map_err(|_| "The server hostname could not be resolved.")?;
            let ip = addresses
                .filter_map(|address| match address {
                    SocketAddr::V4(address) => Some(*address.ip()),
                    SocketAddr::V6(_) => None,
                })
                .next()
                .ok_or("The server hostname has no IPv4 address.")?;
            Self::new(ip, port).map_err(|_| "Enter a valid server IPv4 address.")
        }
    }
}

/// Wire credentials have no Debug implementation, and are sent only in the POST body.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    pub identifier: String,
    pub password: String,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
pub struct EditClient {
    address: ServerAddress,
    http: ureq::Agent,
    authorization: Option<ureq::http::HeaderValue>,
}

#[cfg(not(target_family = "wasm"))]
impl EditClient {
    pub fn submit_table(&self, board: Uuid, command: TableCommand) -> Result<(), EditError> {
        let path = format!("/navigation/boards/{board}{}", command.path());
        let (saved, _): (serde_json::Value, _) =
            self.gql_as(command.method(), &path, Some(command.body()))?;
        command.acknowledge(board, &saved)
    }
    pub fn new(port: u16) -> Self {
        Self::at(ServerAddress::loopback(port))
    }

    pub fn at(address: ServerAddress) -> Self {
        let config = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(10)))
            .build();
        Self {
            address,
            http: config.into(),
            authorization: None,
        }
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn address(&self) -> ServerAddress {
        self.address
    }

    pub fn origin(&self) -> String {
        self.address.origin()
    }

    /// Only a resolved server-side session grants access; the client supplies no role.
    pub fn with_bearer(port: u16, encoded: &str) -> Result<Self, EditError> {
        Self::with_bearer_at(ServerAddress::loopback(port), encoded)
    }

    /// Bind the issued bearer to this numeric server origin.
    pub fn with_bearer_at(address: ServerAddress, encoded: &str) -> Result<Self, EditError> {
        if encoded.len() != 43 || URL_SAFE_NO_PAD.decode_slice(encoded, &mut [0; 32]).is_err() {
            return Err(EditError::SessionRejected);
        }
        let mut header = ureq::http::HeaderValue::from_str(&format!("Bearer {encoded}"))
            .map_err(|_| EditError::SessionRejected)?;
        header.set_sensitive(true);
        let mut client = Self::at(address);
        client.authorization = Some(header);
        Ok(client)
    }

    fn authorize<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match &self.authorization {
            Some(value) => request.header("Authorization", value.clone()),
            None => request,
        }
    }

    #[cfg(test)]
    fn board_url(&self, board: Uuid) -> String {
        format!("{}/boards/{board}", self.origin())
    }

    /// POST one GraphQL operation and decode its JSON payload.
    pub(crate) fn gql_as<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(T, gql::Meta), EditError> {
        self.gql_with_decoder(method, path, body, gql::decode)
    }

    fn gql_with_decoder<T, E: From<EditError>>(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
        decode_result: impl FnOnce(&gql::Call, &serde_json::Value) -> Result<(T, gql::Meta), E>,
    ) -> Result<(T, gql::Meta), E> {
        let call = gql::translate(method, path, body.as_ref())?;
        let mut request = self.http.post(format!("{}/graphql", self.origin()));
        if let Some(timeout) = call.search_timeout() {
            request = request.config().timeout_global(Some(timeout)).build();
        }
        let response = self
            .authorize(request)
            .send_json(serde_json::json!({
                "query": call.document,
                "variables": call.variables,
            }));
        let response_limit = match call.field {
            // One 50 MiB file, encoded as base64 in a GraphQL envelope.
            "mondayAccountFile" => Some(68 * 1024 * 1024),
            "accountDirectory" => Some(64 * 1024 * 1024),
            // Complete reports retain up to 10,000 exact Location addresses.
            "mapReport" | "visualReport" | "chartReport" => Some(256 * 1024 * 1024),
            // A valid Map's escaped filter values alone can exceed 18 MB.
            // The board catalog returns at most 200 complete definitions.
            "saveMapView" | "saveVisualView" | "saveBoardView" | "duplicateBoardView" => {
                Some(32 * 1024 * 1024)
            }
            "viewCatalog" | "selectBoardView" | "reorderBoardViews" => Some(200 * 32 * 1024 * 1024),
            _ => None,
        };
        let value: serde_json::Value = if let Some(limit) = response_limit {
            response
                .map_err(|error| match (call.field, error) {
                    (
                        "visualReport",
                        ureq::Error::HostNotFound
                        | ureq::Error::ConnectionFailed
                        | ureq::Error::Timeout(_),
                    ) => EditError::Network,
                    ("visualReport", ureq::Error::Io(error))
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::ConnectionRefused
                                | std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::ConnectionAborted
                                | std::io::ErrorKind::NotConnected
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::BrokenPipe
                                | std::io::ErrorKind::UnexpectedEof
                                | std::io::ErrorKind::AddrNotAvailable
                                | std::io::ErrorKind::NetworkDown
                                | std::io::ErrorKind::NetworkUnreachable
                                | std::io::ErrorKind::HostUnreachable
                        ) =>
                    {
                        EditError::Network
                    }
                    (_, error) => request_error(error),
                })?
                .body_mut()
                .with_config()
                .limit(limit)
                .read_json()
                .map_err(|_| EditError::Transport)?
        } else {
            decode(response)?
        };
        decode_result(&call, &value)
    }

    pub fn request_password_reset(
        address: ServerAddress,
        login: String,
    ) -> Result<bool, EditError> {
        let client = Self::at(address);
        let url = format!("{}/session/forgot-password", client.origin());
        decode(
            client
                .http
                .post(url)
                .send_json(serde_json::json!({ "login": login })),
        )
    }

    pub fn sign_in(port: u16, credentials: Credentials) -> Result<Self, EditError> {
        Self::sign_in_with_storage(port, credentials, |_| Ok(()))
    }

    /// Give the origin's store one opportunity to persist the validated bearer
    /// at issuance. A client is never returned if persistence fails.
    pub fn sign_in_with_storage<E: From<EditError>>(
        port: u16,
        credentials: Credentials,
        store: impl FnOnce(&str) -> Result<(), E>,
    ) -> Result<Self, E> {
        Self::sign_in_at_with_storage(ServerAddress::loopback(port), credentials, store)
    }

    /// Issue and persist a bearer for the configured server origin.
    pub fn sign_in_at_with_storage<E: From<EditError>>(
        address: ServerAddress,
        credentials: Credentials,
        store: impl FnOnce(&str) -> Result<(), E>,
    ) -> Result<Self, E> {
        let client = Self::at(address);
        let url = format!("{}/session", client.origin());
        let bearer: String = decode(client.http.post(url).send_json(credentials))?;
        let client = Self::with_bearer_at(address, &bearer)?;
        if let Err(error) = store(&bearer) {
            // The host already committed issuance. Don't leave an unreachable
            // session active if the host can still acknowledge revocation.
            let _ = client.logout();
            return Err(error);
        }
        Ok(client)
    }

    /// Resolve the issued session before opening a connected view. The board
    /// routes still independently check the current session and board grant.
    pub fn resolve(&self) -> Result<(), EditError> {
        let url = format!("{}/session", self.origin());
        decode(self.authorize(self.http.get(url)).call())
    }

    /// Revoke just this bearer. The view drops its client only after acknowledgment.
    pub fn logout(&self) -> Result<(), EditError> {
        let url = format!("{}/session/logout", self.origin());
        // Check current connectivity, not a pooled stream through an old bridge.
        let http = Self::at(self.address).http;
        decode(self.authorize(http.post(url)).send_empty())
    }

    pub fn list_boards(&self) -> Result<Vec<BoardSummary>, EditError> {
        let (boards, _): (Vec<BoardSummary>, _) = self.gql_as("GET", "/navigation/boards", None)?;
        Ok(boards)
    }

    pub fn workspace_details(&self, workspace: Uuid) -> Result<WorkspaceDetails, EditError> {
        let (details, _) = self.gql_as(
            "GET",
            &format!("/navigation/workspaces/{workspace}/details"),
            None,
        )?;
        Ok(details)
    }

    pub fn create_board(&self, input: &CreateBoard) -> Result<BoardSummary, EditError> {
        let path = format!("/navigation/workspaces/{}/boards", input.workspace_id);
        let body = serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?;
        let (board, _) = self.gql_as("POST", &path, Some(body))?;
        Ok(board)
    }

    /// The reference mobile app's Home read: person, unread count, favorites, recents, workspaces.
    pub fn home(&self) -> Result<HomeData, EditError> {
        self.home_with_appearance("dark")
    }

    /// The same read with the platform's appearance so a `system` theme choice
    /// resolves the way the device is set on the first frame.
    pub fn home_with_appearance(&self, appearance: &str) -> Result<HomeData, EditError> {
        let (home, _): (HomeData, _) = self.gql_as(
            "GET",
            &format!("/navigation/home?appearance={appearance}"),
            None,
        )?;
        Ok(home)
    }

    /// One surface's stored appearance preference and its resolved palette.
    ///
    /// `appearance` is the platform's `light`/`dark` reading so a `system`
    /// preference resolves the way the device is set, not a server default.
    pub fn theme(&self, surface: &str, appearance: &str) -> Result<ThemeState, EditError> {
        let (state, _): (ThemeState, _) = self.gql_as(
            "GET",
            &format!("/navigation/theme?surface={surface}&appearance={appearance}"),
            None,
        )?;
        Ok(state)
    }

    /// Store one surface's preference and return the palette it resolves to.
    pub fn set_theme_preference(
        &self,
        surface: &str,
        preference: &str,
        appearance: &str,
    ) -> Result<ThemeState, EditError> {
        let (state, _): (ThemeState, _) = self.gql_as(
            "PUT",
            "/navigation/theme",
            Some(serde_json::json!({
                "surface": surface,
                "preference": preference,
                "appearance": appearance,
            })),
        )?;
        Ok(state)
    }

    pub fn pal_settings(&self, edit: PalEdit) -> Result<PalSettings, EditError> {
        let body = serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?;
        self.gql_as("POST", "/navigation/pal-settings", Some(body))
            .map(|(settings, _)| settings)
    }

    pub fn personal_settings(
        &self,
        edit: Option<PersonalEdit>,
    ) -> Result<PersonalSettings, EditError> {
        let body = edit
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| EditError::InvalidDraft)?;
        let method = if body.is_some() { "PUT" } else { "GET" };
        self.gql_as(method, "/navigation/personal-settings", body)
            .map(|(settings, _)| settings)
    }

    /// The reader's own profile.
    pub fn personal_profile(&self) -> Result<PersonalProfile, EditError> {
        let (profile, _): (PersonalProfile, _) = self.gql_as("GET", "/navigation/profile", None)?;
        Ok(profile)
    }

    /// Save the reader's title at the accepted profile revision.
    pub fn save_profile_title(
        &self,
        edit: &SaveProfileTitle,
    ) -> Result<PersonalProfile, EditError> {
        let (profile, _) = self.gql_as(
            "PUT",
            "/navigation/profile/title",
            Some(serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?),
        )?;
        Ok(profile)
    }

    /// The reader's saved notification preferences.
    pub fn notification_settings(&self) -> Result<NotificationSettings, EditError> {
        let (settings, _): (NotificationSettings, _) =
            self.gql_as("GET", "/navigation/notification-settings", None)?;
        Ok(settings)
    }

    /// Save notification preferences at the accepted revision. A stale revision
    /// is rejected as a conflict and leaves the stored preferences unchanged.
    pub fn save_notification_settings(
        &self,
        edit: &SaveNotificationSettings,
    ) -> Result<NotificationSettings, EditError> {
        let (settings, _): (NotificationSettings, _) = self.gql_as(
            "PUT",
            "/navigation/notification-settings",
            Some(serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?),
        )?;
        Ok(settings)
    }

    pub fn set_board_favorite(&self, board: Uuid, favorite: bool) -> Result<(), EditError> {
        let (accepted, _): (bool, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/favorite"),
            Some(serde_json::json!({ "favorite": favorite })),
        )?;
        if accepted {
            Ok(())
        } else {
            Err(EditError::HostFault)
        }
    }

    pub fn record_board_visit(&self, board: Uuid) -> Result<(), EditError> {
        let (accepted, _): (bool, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/visit"),
            Some(serde_json::json!({})),
        )?;
        if accepted {
            Ok(())
        } else {
            Err(EditError::HostFault)
        }
    }

    pub fn read(&self, board: Uuid) -> Result<Vec<SavedItem>, EditError> {
        self.read_with_access(board).map(|read| read.rows)
    }

    pub fn read_selected_board(&self, board: Uuid) -> Result<Vec<SavedItem>, EditError> {
        let (rows, _): (Vec<SavedItem>, _) =
            self.gql_as("GET", &format!("/navigation/boards/{board}"), None)?;
        Ok(rows)
    }

    pub fn read_with_access(&self, board: Uuid) -> Result<BoardRead, EditError> {
        let (rows, meta): (Vec<SavedItem>, _) =
            self.gql_as("GET", &format!("/boards/{board}"), None)?;
        Ok(BoardRead {
            can_edit: meta.editable,
            rows,
        })
    }

    pub fn rename(&self, board: Uuid, item: Uuid, edit: &NameEdit) -> Result<SavedItem, EditError> {
        let (saved, _): (SavedItem, _) = self.gql_as(
            "PUT",
            &format!("/boards/{board}/items/{item}/name"),
            Some(serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?),
        )?;
        Ok(saved)
    }
}

#[cfg(not(target_family = "wasm"))]
#[cfg(test)]
fn edit_hint(headers: &ureq::http::HeaderMap) -> bool {
    let mut hints = headers.get_all(BOARD_ACCESS_HEADER).iter();
    hints.next().is_some_and(|v| v == "edit") && hints.next().is_none()
}

#[cfg(not(target_family = "wasm"))]
fn decode<T: DeserializeOwned>(
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T, EditError> {
    response
        .map_err(request_error)?
        .body_mut()
        .read_json()
        .map_err(|_| EditError::Transport)
}

#[cfg(not(target_family = "wasm"))]
fn request_error(error: ureq::Error) -> EditError {
    match error {
        ureq::Error::StatusCode(401) => EditError::SessionRejected,
        ureq::Error::StatusCode(403) => EditError::PermissionDenied,
        ureq::Error::StatusCode(503) => EditError::AccessUnavailable,
        ureq::Error::StatusCode(404) => EditError::Missing,
        ureq::Error::StatusCode(409) => EditError::Conflict,
        ureq::Error::StatusCode(422) => EditError::InvalidDraft,
        ureq::Error::StatusCode(_) => EditError::HostFault,
        _ => EditError::Transport,
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn native_transport_errors_distinguish_network_from_incomplete_responses() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let refused = ureq::get(&format!("http://127.0.0.1:{port}/"))
            .call()
            .unwrap_err();
        assert_eq!(request_error(refused), EditError::Transport);
        let client = EditClient::new(port);
        let board = Uuid::from_u128(1);
        assert_eq!(
            client.read_visual_report(board, Uuid::from_u128(2), &VisualQuery::saved()),
            Err(EditError::Network)
        );
        assert_eq!(client.read_columns(board), Err(EditError::Transport));
        assert_eq!(
            request_error(ureq::Error::HostNotFound),
            EditError::Transport
        );
        assert_eq!(
            request_error(ureq::Error::ConnectionFailed),
            EditError::Transport
        );
        let malformed = ureq::http::Response::new(ureq::Body::builder().data("{incomplete"));
        assert_eq!(
            decode::<serde_json::Value>(Ok(malformed)),
            Err(EditError::Transport)
        );
        for (status, expected) in [
            (401, EditError::SessionRejected),
            (403, EditError::PermissionDenied),
            (503, EditError::AccessUnavailable),
            (404, EditError::Missing),
            (409, EditError::Conflict),
            (422, EditError::InvalidDraft),
            (500, EditError::HostFault),
        ] {
            assert_eq!(request_error(ureq::Error::StatusCode(status)), expected);
        }
        for error in [
            ureq::Error::BadUri("missing host".into()),
            ureq::Error::Tls("invalid certificate"),
            ureq::Error::InvalidProxyUrl,
            ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid response",
            )),
        ] {
            assert_eq!(request_error(error), EditError::Transport);
        }
    }

    #[test]
    fn server_address_requires_nonzero_port_and_unicast_ipv4() {
        for (host, port) in [
            (Ipv4Addr::LOCALHOST, 0),
            (Ipv4Addr::UNSPECIFIED, 3000),
            (Ipv4Addr::BROADCAST, 3000),
            (Ipv4Addr::new(224, 0, 0, 1), 3000),
        ] {
            assert_eq!(ServerAddress::new(host, port), Err(EditError::InvalidDraft));
        }
    }

    #[test]
    fn server_address_formats_canonical_numeric_origin() {
        let host = Ipv4Addr::new(100, 101, 102, 103);
        let address = ServerAddress::new(host, 3000).unwrap();
        assert_eq!(address.host(), host);
        assert_eq!(address.port(), 3000);
        assert_eq!(address.origin(), "http://100.101.102.103:3000");
    }

    #[test]
    fn native_clients_keep_configured_origin() {
        let address = ServerAddress::new(Ipv4Addr::new(100, 101, 102, 103), 3000).unwrap();
        let bearer = URL_SAFE_NO_PAD.encode([7; 32]);
        let board = Uuid::from_u128(1);
        for client in [
            EditClient::at(address),
            EditClient::at(address).clone(),
            EditClient::with_bearer_at(address, &bearer).unwrap(),
        ] {
            assert_eq!(client.address(), address);
            assert_eq!(client.port(), 3000);
            assert_eq!(client.origin(), "http://100.101.102.103:3000");
            assert_eq!(
                client.board_url(board),
                format!("http://100.101.102.103:3000/boards/{board}")
            );
        }
    }

    #[test]
    fn loopback_constructors_preserve_ports_and_offline_sentinel() {
        let bearer = URL_SAFE_NO_PAD.encode([7; 32]);
        for port in [0, 3000, u16::MAX] {
            let address = ServerAddress::loopback(port);
            assert_eq!(address.host(), Ipv4Addr::LOCALHOST);
            assert_eq!(address.port(), port);
            for client in [
                EditClient::new(port),
                EditClient::with_bearer(port, &bearer).unwrap(),
            ] {
                assert_eq!(client.address(), address);
                assert_eq!(client.origin(), format!("http://127.0.0.1:{port}"));
            }
        }
    }

    #[test]
    fn editing_requires_one_recognized_hint() {
        use ureq::http::{HeaderMap, HeaderValue};
        let mut headers = HeaderMap::new();
        assert!(!edit_hint(&headers));
        headers.insert(BOARD_ACCESS_HEADER, HeaderValue::from_static("unknown"));
        assert!(!edit_hint(&headers));
        headers.insert(BOARD_ACCESS_HEADER, HeaderValue::from_static("edit"));
        assert!(edit_hint(&headers));
        headers.append(BOARD_ACCESS_HEADER, HeaderValue::from_static("read"));
        assert!(!edit_hint(&headers));
    }

    #[test]
    fn typed_server_input_accepts_http_ipv4_and_loopback() {
        let expected = ServerAddress::new(Ipv4Addr::new(192, 168, 1, 20), 5085).unwrap();
        assert_eq!(
            ServerAddress::parse_input(" http://192.168.1.20:5085/ "),
            Ok(expected)
        );
        assert_eq!(
            ServerAddress::parse_input("http://LOCALHOST:5085"),
            Ok(ServerAddress::loopback(5085))
        );
        assert_eq!(
            ServerAddress::parse_input("http://127.0.0.1:5085"),
            Ok(ServerAddress::loopback(5085))
        );
    }

    #[test]
    fn typed_server_input_rejects_unsafe_or_incomplete_values() {
        for value in [
            "",
            "127.0.0.1:5085",
            "https://127.0.0.1:5085",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:5085/path",
            "http://user@127.0.0.1:5085",
            "http://127.0.0.1:5085?x=1",
            "http://127.0.0.1:5085#fragment",
            "http://0.0.0.0:5085",
            "http://-bad.example:5085",
            "http://exa mple:5085",
        ] {
            assert!(
                ServerAddress::parse_input(value).is_err(),
                "accepted unsafe server input: {value}"
            );
        }
    }
}
pub mod teams;
