//! Protected transport for existing-board spreadsheet imports.
use crate::{ApiError, ApiResult, access, web_session};
use boardcraft_board::{BoardId, store::item_import as store, store::monday};
use boardcraft_mobile_edit_client::{ITEM_IMPORT_SIZE_MESSAGE, MAXIMUM_ITEM_IMPORT_BYTES};
use juniper::{GraphQLEnum, GraphQLInputObject, GraphQLObject};
use postgres::{Client, Transaction};
use serde::{Deserialize, Serialize};
use tiny_http::Method;
use uuid::Uuid;

const PREFIX: &str = "/navigation/item-imports/";

pub(super) fn is_upload(method: &Method, path: &str) -> bool {
    method == &Method::Post
        && path
            .split('?')
            .next()
            .and_then(|path| path.strip_prefix(PREFIX))
            .is_some_and(|path| {
                let mut parts = path.split('/');
                matches!(
                    (parts.next(), parts.next(), parts.next(), parts.next()),
                    (Some(_), Some(_), Some("upload"), None)
                )
            })
}

pub(super) fn upload(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: &access::Actor,
) -> ApiResult<ApiError> {
    let (path, query) = path.split_once('?').ok_or(400u16)?;
    let mut parts = path.strip_prefix(PREFIX).ok_or(404u16)?.split('/');
    let board = parts
        .next()
        .and_then(|id| id.parse().ok())
        .and_then(BoardId::new)
        .ok_or(404u16)?;
    let id = parts
        .next()
        .and_then(|id| id.parse::<Uuid>().ok())
        .filter(|id| !id.is_nil())
        .ok_or(404u16)?;
    let result = with_owner(db, board, actor, |tx, actor| {
        let name = query
            .strip_prefix("name=")
            .filter(|value| !value.contains('&'))
            .ok_or(400u16)?;
        let file_name = percent_encoding::percent_decode_str(name)
            .decode_utf8()
            .map_err(|_| 400u16)?;
        if web_session::one(req, "Content-Type")? != Some("application/octet-stream") {
            return Err(415.into());
        }
        // An upload can arrive without a Content-Length, so read one extra byte.
        let content = req
            .read_limited(MAXIMUM_ITEM_IMPORT_BYTES + 1)
            .map_err(|status| {
                if status == 413 {
                    size_error()
                } else {
                    status.into()
                }
            })?;
        if content.is_empty() || content.len() as u64 > MAXIMUM_ITEM_IMPORT_BYTES {
            return Err(size_error());
        }
        store::upload(tx, board, actor, id, &file_name, &content).map_err(import_error)
    })?;
    let bytes = serde_json::to_vec(&result).map_err(|_| 503u16)?;
    Ok((bytes, None))
}

pub(super) fn with_owner<T>(
    db: &mut Client,
    board: BoardId,
    actor: &access::Actor,
    call: impl FnOnce(&mut Transaction<'_>, Uuid) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(&mut tx, &account, board, access::Operation::SelectedOwner)?;
    let accepted = call(&mut tx, account.id)?;
    tx.commit().map_err(|_| 503u16)?;
    Ok(accepted)
}

fn size_error() -> ApiError {
    ApiError::ItemImportRejected(422, ITEM_IMPORT_SIZE_MESSAGE.into())
}

pub(super) fn import_error(error: store::ItemImportError) -> ApiError {
    match error {
        store::ItemImportError::Missing => 404.into(),
        store::ItemImportError::Conflict(message) => ApiError::ItemImportRejected(409, message),
        store::ItemImportError::Rejected(message) => ApiError::ItemImportRejected(422, message),
        store::ItemImportError::Database(error) => {
            log::error!("item import storage sqlstate={:?}", error.code());
            503.into()
        }
    }
}

#[derive(Deserialize, GraphQLObject)]
#[graphql(name = "ItemImportRecord")]
pub(crate) struct GqlItemImportRecord {
    id: Uuid,
    file_name: String,
    revision: i32,
    state: GqlItemImportState,
    preview: Option<GqlItemImportPreview>,
    configuration: Option<GqlItemImportConfig>,
    issues: Vec<GqlItemImportIssue>,
    error: Option<String>,
    receipt: Option<GqlItemImportReceipt>,
}

#[derive(Clone, Copy, Deserialize, GraphQLEnum)]
#[graphql(name = "ItemImportState")]
#[serde(rename_all = "snake_case")]
enum GqlItemImportState {
    Uploaded,
    Invalid,
    Ready,
    Queued,
    Running,
    Completed,
    Failed,
}

#[derive(Deserialize, GraphQLObject)]
#[graphql(name = "ItemImportPreview")]
struct GqlItemImportPreview {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    distinct_values: Vec<Vec<String>>,
    total_rows: i32,
    header_row: i32,
}

#[derive(Deserialize, GraphQLObject)]
#[graphql(name = "ItemImportIssue")]
struct GqlItemImportIssue {
    row: i32,
    column: String,
    value: String,
    message: String,
}

#[derive(Deserialize, GraphQLObject)]
#[graphql(name = "ItemImportReceipt")]
struct GqlItemImportReceipt {
    added: i32,
    updated: i32,
    skipped: i32,
    updated_item: Option<Uuid>,
}

#[derive(Deserialize, GraphQLObject)]
#[graphql(name = "ItemImportConfiguration")]
struct GqlItemImportConfig {
    board_revision: i32,
    group_id: Option<String>,
    header_row: i32,
    item_name_index: i32,
    duplicates: GqlItemImportDuplicates,
    match_column_id: String,
    columns: Vec<GqlItemImportColumn>,
}

#[derive(Clone, Copy, Deserialize, Serialize, GraphQLEnum)]
#[graphql(name = "ItemImportDuplicates")]
#[serde(rename_all = "snake_case")]
enum GqlItemImportDuplicates {
    Add,
    Skip,
    Update,
}

#[derive(Deserialize, GraphQLObject)]
#[graphql(name = "ItemImportColumn")]
struct GqlItemImportColumn {
    source_index: i32,
    column_id: Option<Uuid>,
    create_column: bool,
    date_format: String,
    number_format: String,
    people: Vec<GqlItemImportPerson>,
}

#[derive(Clone, Deserialize, Serialize, GraphQLObject)]
#[graphql(name = "ItemImportPerson")]
struct GqlItemImportPerson {
    source: String,
    person_ids: Vec<Uuid>,
}

#[derive(GraphQLInputObject)]
#[graphql(name = "ValidateItemImportInput")]
pub(crate) struct GqlValidateItemImport {
    pub board_id: Uuid,
    pub id: Uuid,
    pub revision: i32,
    pub configuration: GqlItemImportConfigInput,
}

#[derive(Serialize, GraphQLInputObject)]
#[graphql(name = "ItemImportConfigurationInput")]
pub(crate) struct GqlItemImportConfigInput {
    board_revision: i32,
    group_id: Option<String>,
    header_row: i32,
    item_name_index: i32,
    duplicates: GqlItemImportDuplicates,
    match_column_id: String,
    columns: Vec<GqlItemImportColumnInput>,
}

#[derive(Serialize, GraphQLInputObject)]
#[graphql(name = "ItemImportColumnInput")]
struct GqlItemImportColumnInput {
    source_index: i32,
    column_id: Option<Uuid>,
    create_column: bool,
    date_format: String,
    number_format: String,
    people: Vec<GqlItemImportPersonInput>,
}

#[derive(Serialize, GraphQLInputObject)]
#[graphql(name = "ItemImportPersonInput")]
struct GqlItemImportPersonInput {
    source: String,
    person_ids: Vec<Uuid>,
}

#[derive(Deserialize, GraphQLObject)]
#[graphql(name = "MondayImportRecord")]
pub(crate) struct GqlMondayImportRecord {
    id: Uuid,
    file_name: String,
    revision: i32,
    state: String,
    board_name: String,
    source_board_url: String,
    source_board_id: String,
    progress_stage: String,
    capture_items: i32,
    capture_posts: i32,
    capture_files: i32,
    warnings: Vec<String>,
    error: Option<String>,
    source_archive_path: Option<String>,
    content_hash: Option<String>,
    monday_import_set_id: Option<Uuid>,
    monday_import_set_resolved: bool,
    monday_import_set_error: Option<String>,
}

impl From<&monday::CaptureRecord> for GqlMondayImportRecord {
    fn from(record: &monday::CaptureRecord) -> Self {
        let state = match record.state {
            0 => "uploaded",
            1 => "invalid",
            2 => "ready",
            3 => "queued",
            4 => "running",
            5 => "completed",
            6 => "cancelled",
            7 => "failed",
            8 => "capture_queued",
            9 => "capturing",
            10 => "capture_pausing",
            11 => "capture_paused",
            _ => "unknown",
        };
        Self {
            id: record.id,
            file_name: record.file_name.clone(),
            revision: record.revision as i32,
            state: state.into(),
            board_name: record.board_name.clone(),
            source_board_url: record.source_board_url.clone(),
            source_board_id: record.source_board_id.clone(),
            progress_stage: record.progress_stage.clone(),
            capture_items: record.capture_items as i32,
            capture_posts: record.capture_posts as i32,
            capture_files: record.capture_files as i32,
            warnings: record.warnings.clone(),
            error: record.error.clone(),
            source_archive_path: record.source_archive_path.clone(),
            content_hash: record.content_hash.clone(),
            monday_import_set_id: record.monday_import_set_id,
            monday_import_set_resolved: record.monday_import_set_resolved,
            monday_import_set_error: record.monday_import_set_error.clone(),
        }
    }
}

#[derive(Serialize, GraphQLInputObject)]
#[graphql(name = "StartMondayCaptureInput")]
pub(crate) struct GqlStartMondayCapture {
    pub id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub source_board_url: String,
    pub board_name: String,
}

#[derive(Serialize, GraphQLInputObject)]
#[graphql(name = "MondaySetMemberInput")]
pub(crate) struct GqlMondaySetMember {
    pub source_board_id: String,
    pub source_board_url: String,
    pub board_name: String,
}

#[derive(Serialize, GraphQLInputObject)]
#[graphql(name = "BeginMondaySetInput")]
pub(crate) struct GqlBeginMondaySet {
    pub id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub source_board_url: String,
    pub board_name: String,
    #[graphql(default)]
    pub related: Vec<GqlMondaySetMember>,
}
