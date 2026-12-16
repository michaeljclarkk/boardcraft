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
#[graphql(name = "CsvImportRecord")]
pub(crate) struct GqlItemImportRecord {
    #[serde(default)]
    owner_id: String,
    #[serde(default)]
    format: BoardImportFormat,
    source_board_url: Option<String>,
    source_board_id: Option<String>,
    sync_board_id: Option<Uuid>,
    recovery_source_id: Option<Uuid>,
    monday_import_set_id: Option<Uuid>,
    #[serde(default)]
    monday_import_set_resolved: bool,
    monday_import_set_error: Option<String>,
    #[serde(default)]
    capture_items: i32,
    #[serde(default)]
    capture_posts: i32,
    #[serde(default)]
    capture_files: i32,
    workspace_id: Option<Uuid>,
    board_id: Option<Uuid>,
    #[serde(default)]
    board_name: String,
    #[serde(default)]
    total_rows: i32,
    #[serde(default)]
    processed_rows: i32,
    #[serde(default)]
    total_posts: i32,
    #[serde(default)]
    processed_posts: i32,
    #[serde(default)]
    total_files: i32,
    #[serde(default)]
    processed_files: i32,
    #[serde(default)]
    progress_stage: String,
    #[serde(default)]
    ignored_rows: i32,
    #[serde(default)]
    error_count: i32,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    updated_at: String,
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
#[graphql(name = "CsvImportState")]
#[serde(rename_all = "snake_case")]
enum GqlItemImportState {
    Uploaded,
    Invalid,
    Ready,
    Queued,
    Running,
    Completed,
    Cancelled,
    Failed,
    CaptureQueued,
    Capturing,
    CapturePausing,
    CapturePaused,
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
    pub board_id: Option<Uuid>,
    pub id: Uuid,
    pub revision: i32,
    pub configuration: GqlItemImportConfigInput,
}

#[derive(Serialize, GraphQLInputObject)]
#[graphql(name = "ItemImportConfigurationInput")]
pub(crate) struct GqlItemImportConfigInput {
    #[serde(skip)]
    pub board_id: Option<Uuid>,
    #[serde(skip)]
    pub delimiter: Option<String>,
    #[serde(skip)]
    pub sheet: Option<String>,
    board_revision: i32,
    group_id: Option<String>,
    header_row: Option<i32>,
    item_name_index: i32,
    duplicates: GqlItemImportDuplicates,
    match_column_id: Option<String>,
    columns: Option<Vec<GqlItemImportColumnInput>>,
}

#[derive(Serialize, GraphQLInputObject)]
#[graphql(name = "ItemImportColumnInput")]
struct GqlItemImportColumnInput {
    source_index: i32,
    column_id: Option<Uuid>,
    create_column: Option<bool>,
    date_format: Option<String>,
    number_format: Option<String>,
    people: Option<Vec<GqlItemImportPersonInput>>,
}

impl GqlItemImportConfigInput {
    pub fn apply_defaults(&mut self) {
        self.header_row.get_or_insert(1);
        self.match_column_id.get_or_insert_with(|| "$name".into());
        for column in self.columns.get_or_insert_default() {
            column.create_column.get_or_insert(false);
            column.date_format.get_or_insert_with(|| "iso".into());
            column.number_format.get_or_insert_with(|| "dot".into());
            column.people.get_or_insert_default();
        }
    }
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

#[derive(GraphQLObject)]
pub(crate) struct MondayImportConfiguration {
    configured: bool,
    message: String,
}
impl MondayImportConfiguration {
    pub(crate) fn read() -> Self {
        let configured = crate::monday_capture::configured();
        let message = if configured {
            "Monday connection is configured on this server."
        } else {
            "Configure MONDAY_API_TOKEN or MONDAY_API_KEY on the server, or in its private .env file, then restart Boardcraft."
        };
        Self {
            configured,
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, GraphQLEnum)]
enum BoardImportFormat {
    #[default]
    Csv,
    MondaySnapshot,
}

pub(crate) fn import_records(
    db: &mut Client,
    owner: Uuid,
    id: Option<Uuid>,
    set_id: Option<Uuid>,
) -> Result<Vec<GqlItemImportRecord>, u16> {
    let rows=db.query("SELECT id,owner_id::text,file_name,state,format,source_board_url,source_board_id,sync_board_id,
        recovery_source_id,monday_import_set_id,monday_import_set_resolved,monday_import_set_error,
        capture_items,capture_posts,capture_files,revision,workspace_id,board_name,board_id,total_rows,processed_rows,
        total_posts,processed_posts,total_files,processed_files,progress_stage,ignored_rows,error_count,error_text,
        issues::text,warnings::text,
        to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'),
        to_char(updated_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')
        FROM board_item_imports WHERE owner_id=$1 AND ($2::uuid IS NULL OR id=$2)
        AND ($3::uuid IS NULL OR monday_import_set_id=$3) ORDER BY created_at DESC,id LIMIT 100",
        &[&owner,&id,&set_id]).map_err(|_|503u16)?;
    rows.into_iter()
        .map(|r| {
            use GqlItemImportState::*;
            let state = match r.get::<_, i16>(3) {
                0 => Uploaded,
                1 => Invalid,
                2 => Ready,
                3 => Queued,
                4 => Running,
                5 => Completed,
                6 => Cancelled,
                7 => Failed,
                8 => CaptureQueued,
                9 => Capturing,
                10 => CapturePausing,
                11 => CapturePaused,
                _ => return Err(503),
            };
            Ok(GqlItemImportRecord {
                id: r.get(0),
                owner_id: r.get(1),
                file_name: r.get(2),
                state,
                format: if r.get::<_, i16>(4) == 1 {
                    BoardImportFormat::MondaySnapshot
                } else {
                    BoardImportFormat::Csv
                },
                source_board_url: r.get(5),
                source_board_id: r.get(6),
                sync_board_id: r.get(7),
                recovery_source_id: r.get(8),
                monday_import_set_id: r.get(9),
                monday_import_set_resolved: r.get(10),
                monday_import_set_error: r.get(11),
                capture_items: r.get(12),
                capture_posts: r.get(13),
                capture_files: r.get(14),
                revision: i32::try_from(r.get::<_, i64>(15)).map_err(|_| 503u16)?,
                workspace_id: r.get(16),
                board_name: r.get::<_, Option<String>>(17).unwrap_or_default(),
                board_id: r.get(18),
                total_rows: r.get(19),
                processed_rows: r.get(20),
                total_posts: r.get(21),
                processed_posts: r.get(22),
                total_files: r.get(23),
                processed_files: r.get(24),
                progress_stage: r.get::<_, Option<String>>(25).unwrap_or_default(),
                ignored_rows: r.get(26),
                error_count: r.get(27),
                error: r.get(28),
                issues: serde_json::from_str(r.get::<_, Option<&str>>(29).unwrap_or("[]"))
                    .map_err(|_| 503u16)?,
                warnings: serde_json::from_str(r.get::<_, Option<&str>>(30).unwrap_or("[]"))
                    .map_err(|_| 503u16)?,
                created_at: r.get(31),
                updated_at: r.get(32),
                preview: None,
                configuration: None,
                receipt: None,
            })
        })
        .collect()
}

pub(crate) fn archive_id(method: &Method, path: &str) -> Option<Uuid> {
    if method != &Method::Get {
        return None;
    }
    path.strip_prefix("/api/imports/")?
        .strip_suffix("/archive")?
        .parse()
        .ok()
}
pub(crate) fn download(db: &mut Client, actor: &access::Actor, id: Uuid) -> ApiResult {
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    if account.role != boardcraft_account::Role::Owner {
        return Err(403);
    }
    let r=tx.query_opt("SELECT source_archive_path,content_hash FROM board_item_imports
        WHERE id=$1 AND owner_id=$2 AND format=1 AND source_archive_path IS NOT NULL AND content_hash IS NOT NULL",
        &[&id,&account.id]).map_err(|_|503u16)?.ok_or(404u16)?;
    let path = std::path::Path::new(r.get::<_, &str>(0));
    if !archive_digest(path)
        .map_err(|_| 404u16)?
        .eq_ignore_ascii_case(r.get::<_, &str>(1))
    {
        return Err(409);
    }
    let bytes = std::fs::read(path).map_err(|_| 404u16)?;
    Ok((bytes, None))
}

#[derive(Deserialize, GraphQLObject)]
struct SnapshotCoverage {
    area: String,
    status: String,
    details: String,
}
#[derive(GraphQLObject)]
struct SnapshotSourceView {
    id: String,
    name: String,
    #[graphql(name = "type")]
    kind: String,
    status: String,
    view_id: Option<Uuid>,
    warnings: Vec<String>,
}
#[derive(GraphQLObject)]
struct SnapshotSourceAutomation {
    id: String,
    title: String,
    description: String,
    active: Option<bool>,
    kind: String,
    status: String,
    rule_id: Option<Uuid>,
    warnings: Vec<String>,
}
#[derive(GraphQLObject)]
pub(crate) struct SnapshotImportSummary {
    import_id: Uuid,
    source_board_id: String,
    source_board_name: String,
    captured_at: String,
    complete: bool,
    parents: i32,
    subitems: i32,
    active_parents: i32,
    active_subitems: i32,
    archived_items: i32,
    deleted_items: i32,
    updates: i32,
    replies: i32,
    reactions: i32,
    assets: i32,
    downloaded_assets: i32,
    unavailable_assets: i32,
    board_updates: i32,
    columns: i32,
    unsupported_columns: i32,
    source_automations: Vec<SnapshotSourceAutomation>,
    source_automation_count: i32,
    source_automation_coverage: String,
    source_views: Vec<SnapshotSourceView>,
    imported_view_count: i32,
    archived_view_count: i32,
    warnings: Vec<String>,
    coverage: Vec<SnapshotCoverage>,
    archive_url: String,
}

pub(crate) fn summary(
    db: &mut Client,
    owner: Uuid,
    id: Option<Uuid>,
    board: Option<Uuid>,
) -> Result<Option<SnapshotImportSummary>, ApiError> {
    let Some(row) = db
        .query_opt(
            "SELECT id,source_archive_path,content_hash,warnings::text,
        to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')
        ,board_id FROM board_item_imports WHERE format=1 AND owner_id=$1 AND source_archive_path IS NOT NULL
        AND (($2::uuid IS NOT NULL AND id=$2) OR ($3::uuid IS NOT NULL AND board_id=$3 AND state=5))
        ORDER BY updated_at DESC LIMIT 1",
            &[&owner, &id, &board],
        )
        .map_err(|_| 503u16)?
    else {
        return Ok(None);
    };
    let import_id: Uuid = row.get(0);
    let path = std::path::Path::new(row.get::<_, &str>(1));
    if !archive_digest(path)
        .map_err(import_error)?
        .eq_ignore_ascii_case(row.get::<_, &str>(2))
    {
        return Err(409u16.into());
    }
    let m = monday::SnapshotArchive::open(path)
        .map_err(import_error)?
        .manifest;
    let mut warnings: Vec<String> = serde_json::from_str(row.get(3)).map_err(|_| 503u16)?;
    let value = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
    let number = |v: &serde_json::Value| v.as_i64().unwrap_or_default() as i32;
    let stats = &m["counts"];
    let board = &m["board"];
    let mut source_views = board["views"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| SnapshotSourceView {
            id: value(&v["id"]),
            name: value(&v["name"]),
            kind: value(&v["type"]),
            status: "archived".into(),
            view_id: None,
            warnings: vec![],
        })
        .collect::<Vec<_>>();
    for view in &mut source_views {
        let key = monday::view_identity(import_id, &view.id);
        if db
            .query_opt(
                "SELECT FROM saved_views WHERE id=$1 AND board_id=$2 AND NOT deleted",
                &[&key, &row.get::<_, Option<Uuid>>(5)],
            )
            .map_err(|_| 503u16)?
            .is_some()
        {
            view.view_id = Some(key);
            view.status = "imported".into();
        }
    }
    let imported = source_views.iter().filter(|v| v.view_id.is_some()).count() as i32;
    let mut active_parents = 0;
    let mut active_subitems = 0;
    let mut archived_items = 0;
    let mut deleted_items = 0;
    for i in m["items"].as_array().into_iter().flatten() {
        match i["state"].as_str() {
            Some("archived") => archived_items += 1,
            Some("deleted") => deleted_items += 1,
            _ if i["parent_item"]["id"].is_null() => active_parents += 1,
            _ => active_subitems += 1,
        }
    }
    let cols = board["columns"].as_array().ok_or(422u16)?;
    let formulas = db.query(
        "SELECT monday_source_key FROM board_columns WHERE board_id=$1 AND kind='formula' AND state=0 AND monday_source_key IS NOT NULL",
        &[&row.get::<_, Option<Uuid>>(5)]
    ).map_err(|_| 503u16)?.into_iter().map(|r| r.get::<_,String>(0)).collect::<Vec<_>>();
    let unsupported = cols
        .iter()
        .filter(|v| {
            if v["type"] == "formula" && formulas.contains(&value(&v["id"])) {
                return false;
            }
            !matches!(
                v["type"].as_str(),
                Some(
                    "name"
                        | "subtasks"
                        | "text"
                        | "long_text"
                        | "text_content"
                        | "status"
                        | "color"
                        | "numbers"
                        | "number"
                        | "checkbox"
                        | "date"
                        | "link"
                        | "url"
                        | "email"
                        | "phone"
                        | "hour"
                        | "country"
                        | "week"
                        | "location"
                        | "timeline"
                        | "tags"
                        | "people"
                        | "files"
                        | "board_relation"
                        | "connect_boards"
                        | "dependency"
                )
            )
        })
        .count() as i32;
    if unsupported > 0 {
        warnings.push(format!(
            "{unsupported} source columns are preserved as text."
        ));
    }
    let assets = number(&stats["assets"]);
    let downloaded_assets = number(&stats["downloadedAssets"]);
    let captured_at=match m["capturedAt"].as_str(){
        Some(s) if s.contains('T')=>s.to_owned(),
        Some(s) if s.parse::<i64>().is_ok()=>db.query_one("SELECT to_char(to_timestamp($1::bigint) AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')",&[&s.parse::<i64>().unwrap()]).map_err(|_|503u16)?.get(0),
        _=>row.get(4),
    };
    Ok(Some(SnapshotImportSummary {
        import_id,
        source_board_id: value(&m["sourceBoardId"]),
        source_board_name: value(&board["name"]),
        captured_at,
        complete: m["complete"] == true,
        parents: number(&stats["parents"]),
        subitems: number(&stats["subitems"]),
        active_parents,
        active_subitems,
        archived_items,
        deleted_items,
        updates: number(&stats["updates"]),
        replies: number(&stats["replies"]),
        reactions: number(&stats["reactions"]),
        assets,
        downloaded_assets,
        unavailable_assets: assets - downloaded_assets,
        board_updates: m["boardUpdates"].as_array().map_or(0, |v| {
            v.iter().filter(|p| p["item_id"].is_null()).count() as i32
        }),
        columns: cols.len() as i32,
        unsupported_columns: unsupported,
        source_automations: vec![],
        source_automation_count: 0,
        source_automation_coverage: "not-supplied".into(),
        imported_view_count: imported,
        archived_view_count: source_views.len() as i32 - imported,
        source_views,
        warnings,
        coverage: serde_json::from_value(m["coverage"].clone()).map_err(|_| 422u16)?,
        archive_url: format!("/api/imports/{import_id}/archive"),
    }))
}

pub(crate) fn validate_snapshot(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    revision: i32,
    workspace: Uuid,
    name: &str,
    accept_gaps: bool,
    review: SnapshotImportSummary,
) -> Result<(), ApiError> {
    let name = name.trim();
    if name.is_empty() || name.encode_utf16().count() > 160 || name.chars().any(char::is_control) {
        return Err(ApiError::ItemImportRejected(
            422,
            "Choose a valid board name.".into(),
        ));
    }
    if tx
        .query_opt(
            "SELECT FROM workspaces WHERE id=$1 AND active FOR SHARE",
            &[&workspace],
        )
        .map_err(|_| 503u16)?
        .is_none()
    {
        return Err(404u16.into());
    }
    let row=tx.query_opt("SELECT revision,state,recovery_source_id FROM board_item_imports WHERE id=$1 AND owner_id=$2 AND format=1 FOR UPDATE",&[&review.import_id,&owner]).map_err(|_|503u16)?.ok_or(404u16)?;
    if row.get::<_, i64>(0) != i64::from(revision) {
        return Err(409u16.into());
    }
    if !matches!(row.get::<_, i16>(1), 0..=2) {
        return Err(ApiError::ItemImportRejected(
            422,
            "A started import keeps its accepted mapping.".into(),
        ));
    }
    let accepted = accept_gaps && row.get::<_, Option<Uuid>>(2).is_some();
    let valid = review.complete || accepted;
    let error=(!valid).then_some("The source capture is incomplete. Review captured data and explicitly accept its listed gaps before importing a recovery.");
    let config =
        serde_json::json!({"workspaceId":workspace,"boardName":name,"acceptSourceGaps":accepted})
            .to_string();
    tx.execute("UPDATE board_item_imports SET workspace_id=$2,board_name=$3,configuration=$4::text::jsonb,total_rows=$5,total_posts=$6,total_files=$7,
        error_text=$8,error_count=$9,state=$10,revision=revision+1,progress_stage='',updated_at=clock_timestamp() WHERE id=$1",
        &[&review.import_id,&workspace,&name,&config,&(review.active_parents+review.active_subitems),&(review.updates+review.replies),&review.downloaded_assets,&error,&i32::from(!valid),&(if valid{2i16}else{1})]).map_err(|_|503u16)?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum Transition {
    Start,
    Cancel,
    Retry,
}
pub(crate) fn transition(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    id: Uuid,
    revision: i32,
    action: Transition,
) -> Result<(), ApiError> {
    use Transition::*;
    let r=tx.query_opt("SELECT state,revision,source_archive_path IS NOT NULL,configuration IS NOT NULL,error_count FROM board_item_imports WHERE id=$1 AND owner_id=$2 AND format=1 FOR UPDATE",&[&id,&owner]).map_err(|_|503u16)?.ok_or(404u16)?;
    let state = r.get::<_, i16>(0);
    match (action, state) {
        (Start | Retry, 3..=5) | (Retry, 8 | 9) | (Cancel, 6) => return Ok(()),
        (Cancel, 5) => {
            return Err(ApiError::ItemImportRejected(
                422,
                "The import is complete. Manage its board from the workspace.".into(),
            ));
        }
        (Cancel, 3 | 4 | 8 | 9) => {}
        _ if r.get::<_, i64>(1) != i64::from(revision) => return Err(409u16.into()),
        _ => {}
    }
    let (next, stage, error) = match (action, state) {
        (Cancel, _) => (
            6i16,
            "Cancelled",
            Some("Import cancelled. Partial progress is retained for retry."),
        ),
        (Retry, 6 | 7 | 11) if !r.get::<_, bool>(2) => (8, "Waiting to capture", None),
        (Retry, 6 | 7) if !r.get::<_, bool>(3) => (0, "Uploaded", None),
        (Start, 2) | (Retry, 6 | 7) if r.get::<_, i32>(4) == 0 => {
            monday::queue_snapshot(tx, owner, id, i64::from(revision)).map_err(import_error)?;
            return Ok(());
        }
        _ => {
            return Err(ApiError::ItemImportRejected(
                422,
                "Review and validate the import before starting it.".into(),
            ));
        }
    };
    tx.execute("UPDATE board_item_imports SET state=$2,progress_stage=$3,error_text=$4,revision=revision+1,lease_id=NULL,lease_until=NULL,updated_at=clock_timestamp() WHERE id=$1",&[&id,&next,&stage,&error]).map_err(|_|503u16)?;
    Ok(())
}

fn archive_digest(path: &std::path::Path) -> Result<String, store::ItemImportError> {
    use std::io::Read;
    let error = |_: std::io::Error| {
        store::ItemImportError::Rejected("The snapshot archive is unreadable.".into())
    };
    let mut file = std::fs::File::open(path).map_err(error)?;
    let mut bytes = vec![0; 128 * 1024];
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    loop {
        let n = file.read(&mut bytes).map_err(error)?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
    }
    Ok(hash
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[derive(Clone, Copy, GraphQLEnum)]
pub(crate) enum BoardViewKind {
    Table,
    Charts,
    Form,
    Calendar,
    Kanban,
    Timeline,
    Gantt,
    Map,
}
pub(crate) fn reconstruct(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    board: BoardId,
    selected: Option<(&str, BoardViewKind)>,
) -> Result<(i32,i32), ApiError> {
    use BoardViewKind::*;
    let row=tx.query_opt("SELECT id,source_archive_path,content_hash,source_board_id FROM board_item_imports WHERE board_id=$1 AND format=1 AND state=5 AND sync_board_id IS NULL AND owner_id=$2 ORDER BY updated_at DESC LIMIT 1 FOR UPDATE",&[&board.as_uuid(),&owner]).map_err(|_|503u16)?.ok_or(404u16)?;
    let import: Uuid = row.get(0);
    let path = std::path::Path::new(row.get::<_, &str>(1));
    if !archive_digest(path)
        .map_err(import_error)?
        .eq_ignore_ascii_case(row.get::<_, &str>(2))
    {
        return Err(409u16.into());
    }
    let mut manifest = monday::SnapshotArchive::open(path)
        .map_err(import_error)?
        .manifest;
    let source = &mut manifest["board"];
    // Early captures used the deprecated, empty settings fields. Accept the
    // board's supplemental view definitions only for matching source IDs.
    let supplement = path.with_file_name("source-views.json");
    if supplement.is_file() {
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(supplement).map_err(|_| 503u16)?)
                .map_err(|_| 422u16)?;
        if data["id"] != row.get::<_, &str>(3) {
            return Err(409u16.into());
        }
        for view in source["views"].as_array_mut().ok_or(422u16)? {
            if let Some(extra) = data["views"]
                .as_array()
                .ok_or(422u16)?
                .iter()
                .find(|v| v["id"] == view["id"])
            {
                for key in ["filter", "settings", "sort"] {
                    view[key] = extra[key].clone()
                }
            }
        }
    }
    let chosen = selected.map(|(id, kind)| {
        (
            id,
            match kind {
                Table => "table",
                Charts => "charts",
                Form => "form",
                Calendar => "calendar",
                Kanban => "kanban",
                Timeline => "timeline",
                Gantt => "gantt",
                Map => "map",
            },
        )
    });
    monday::rebuild_configuration(tx, import, board, owner, source, chosen).map_err(import_error)?;
    let ids = source["views"].as_array().into_iter().flatten()
        .filter_map(|view| view["id"].as_str())
        .map(|id| monday::view_identity(import, id))
        .collect::<Vec<_>>();
    let saved=tx.query_one("SELECT count(*)::int FROM saved_views WHERE board_id=$1 AND NOT deleted AND id=ANY($2)",&[&board.as_uuid(),&ids]).map_err(|_|503u16)?.get(0);
    Ok((ids.len() as i32,saved))
}

#[derive(GraphQLObject)]
pub(crate) struct MondayImportSetRecord {
    id: Uuid,
    imports: Vec<GqlItemImportRecord>,
    state: String,
    unresolved_relationships: i32,
    error: Option<String>,
}

pub(crate) fn selection(
    db: &mut Client,
    owner: Uuid,
    id: Uuid,
) -> Result<MondayImportSetRecord, u16> {
    use GqlItemImportState::*;
    let mut imports = import_records(db, owner, None, Some(id))?;
    let main = imports.iter().find(|r| r.id == id).ok_or(404u16)?;
    let error = main.monday_import_set_error.clone();
    let state = if error.is_some()
        || imports
            .iter()
            .any(|m| matches!(m.state, Failed | Cancelled | Invalid))
    {
        "Needs attention"
    } else if imports.iter().all(|m| matches!(m.state, Completed)) {
        if main.monday_import_set_resolved {
            "Completed"
        } else {
            "Connecting selected boards"
        }
    } else if imports
        .iter()
        .any(|m| matches!(m.state, CaptureQueued | Capturing))
    {
        "Capturing selected boards"
    } else if imports.iter().any(|m| matches!(m.state, CapturePausing)) {
        "Pausing selected captures"
    } else if imports.iter().any(|m| matches!(m.state, CapturePaused)) {
        "Selected captures paused"
    } else if imports.iter().any(|m| matches!(m.state, Queued | Running)) {
        "Creating selected boards"
    } else {
        "Review each selected board"
    };
    imports.sort_by_key(|r| (r.id != id, r.board_name.clone()));
    let unresolved_relationships=db.query_one("SELECT count(*)::int FROM imported_relationship_edges e JOIN board_item_imports i ON i.board_id=e.source_board_id WHERE i.monday_import_set_id=$1 AND i.owner_id=$2 AND i.state=5 AND e.resolution<>'Resolved'",&[&id,&owner]).map_err(|_|503u16)?.get(0);
    Ok(MondayImportSetRecord {
        id,
        imports,
        state: state.into(),
        unresolved_relationships,
        error,
    })
}
