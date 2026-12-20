//! Protected transport for existing-board spreadsheet imports.
use crate::{ApiError, ApiResult, access, web_session};
use boardcraft_api::{ITEM_IMPORT_SIZE_MESSAGE, MAXIMUM_ITEM_IMPORT_BYTES};
use boardcraft_board::{BoardId, store::item_import as store};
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
}

#[derive(Deserialize, GraphQLObject)]
#[graphql(name = "ItemImportPreview")]
struct GqlItemImportPreview {
    sheets: Vec<String>,
    sheet: Option<String>,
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
    sheet: Option<String>,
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

#[derive(Clone, Copy, Default, Deserialize, GraphQLEnum)]
enum BoardImportFormat {
    #[default]
    Csv,
    AccountArchive,
}

pub(crate) fn import_records(
    db: &mut Client,
    owner: Uuid,
    id: Option<Uuid>,
) -> Result<Vec<GqlItemImportRecord>, u16> {
    let rows = store::list_records(db, owner, id).map_err(|_| 503u16)?;
    rows.into_iter()
        .map(|r| {
            use store::ItemImportState as State;
            let state = match r.state {
                State::Uploaded => GqlItemImportState::Uploaded,
                State::Invalid => GqlItemImportState::Invalid,
                State::Ready => GqlItemImportState::Ready,
                State::Queued => GqlItemImportState::Queued,
                State::Running => GqlItemImportState::Running,
                State::Completed => GqlItemImportState::Completed,
                State::Cancelled => GqlItemImportState::Cancelled,
                State::Failed => GqlItemImportState::Failed,
            };
            Ok(GqlItemImportRecord {
                id: r.id,
                owner_id: r.owner_id.to_string(),
                file_name: r.file_name,
                state,
                format: match r.format {
                    store::ItemImportFormat::AccountArchive => BoardImportFormat::AccountArchive,
                    store::ItemImportFormat::Csv => BoardImportFormat::Csv,
                },
                source_board_url: r.source_board_url,
                source_board_id: r.source_board_id,
                revision: i32::try_from(r.revision).map_err(|_| 503u16)?,
                workspace_id: r.workspace_id,
                board_name: r.board_name,
                board_id: r.board_id,
                total_rows: r.total_rows,
                processed_rows: r.processed_rows,
                total_posts: r.total_posts,
                processed_posts: r.processed_posts,
                total_files: r.total_files,
                processed_files: r.processed_files,
                progress_stage: r.progress_stage,
                ignored_rows: r.ignored_rows,
                error_count: r.error_count,
                error: r.error,
                issues: r
                    .issues
                    .into_iter()
                    .map(|issue| GqlItemImportIssue {
                        row: issue.row,
                        column: issue.column,
                        value: issue.value,
                        message: issue.message,
                    })
                    .collect(),
                warnings: r.warnings,
                created_at: r.created_at,
                updated_at: r.updated_at,
                preview: None,
                configuration: None,
                receipt: None,
            })
        })
        .collect()
}

// A separate connection makes progress visible while publication remains atomic.
pub(super) struct AccountProgress {
    db: Client,
    owner: Uuid,
    pub(super) run: Uuid,
    failure: Option<String>,
    entries: Option<usize>,
    last: Option<std::time::Instant>,
}

impl AccountProgress {
    pub(super) fn start(
        config: &postgres::Config,
        owner: Uuid,
        file: &str,
        domain: &str,
    ) -> Result<Self, ApiError> {
        let mut db = config.connect(postgres::NoTls).map_err(|_| 503u16)?;
        if !db
            .query_one(
                "SELECT pg_try_advisory_lock(hashtextextended($1,0))",
                &[&format!("account-import:{owner}")],
            )
            .map_err(|_| 503u16)?
            .get::<_, bool>(0)
        {
            return Err(ApiError::ItemImportRejected(
                409,
                "An account import is already running.".into(),
            ));
        }
        let mut tx = db.transaction().map_err(|_| 503u16)?;
        let run = store::account::begin_run(&mut tx, owner, file, domain).map_err(|_| 503u16)?;
        tx.commit().map_err(|_| 503u16)?;
        Ok(Self {
            db,
            owner,
            run,
            failure: None,
            entries: None,
            last: None,
        })
    }

    pub(super) fn rejected(&mut self, error: ApiError) -> ApiError {
        if let ApiError::ItemImportRejected(_, message) = &error {
            self.failure = Some(message.clone());
        }
        error
    }

    pub(super) fn history_message(&self, message: &str) -> String {
        match self.entries {
            Some(1) => format!("1 ZIP entry · {message}"),
            Some(count) => format!("{count} ZIP entries · {message}"),
            None => message.to_owned(),
        }
    }

    pub(super) fn report(&mut self, label: &str, done: usize, total: usize) -> bool {
        if label == "Checking ZIP entries" {
            self.entries = Some(total);
        }
        if done != total
            && self
                .last
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500))
        {
            return true;
        }
        self.last = Some(std::time::Instant::now());
        let stage = format!("{label} · {done} of {total}");
        let mut state = store::account::update_progress_stage(&mut self.db, self.owner, &stage);
        loop {
            match state {
                Ok(Some(false)) => return true,
                Ok(Some(_)) => std::thread::sleep(std::time::Duration::from_millis(400)),
                _ => return false,
            }
            state = store::account::progress_paused(&mut self.db, self.owner);
        }
    }
}

impl Drop for AccountProgress {
    fn drop(&mut self) {
        let reason = self
            .failure
            .as_deref()
            .map(|message| self.history_message(message));
        let _ = store::account::abort_run(&mut self.db, self.owner, self.run, reason.as_deref());
    }
}

#[derive(GraphQLObject)]
pub(super) struct MondayAccountCatalog {
    files: Vec<String>,
    imports: Vec<MondayAccountRun>,
}

#[derive(GraphQLObject)]
struct MondayAccountRun {
    id: String,
    file_name: String,
    subdomain: String,
    state: String,
    message: String,
    created_at: String,
}

#[derive(GraphQLObject)]
pub(super) struct MondayAccountDetails {
    rows: Vec<MondayAccountDetail>,
    more: bool,
}

#[derive(GraphQLObject)]
struct MondayAccountDetail {
    title: String,
    subtitle: String,
    fields: Vec<String>,
}

pub(super) fn stream_account_file(db: &mut Client, mut req: tiny_http::Request) {
    use boardcraft_board::store::monday::account::AccountArchive;
    use tiny_http::{Header, Response, StatusCode};

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        run_id: String,
        path: String,
    }

    let lookup = (|| -> Result<_, ApiError> {
        let actor = access::Actor::Session(access::bearer(&req)?);
        let entry: Entry = crate::read_json_limit(&mut req, 32 * 1024)?;
        let mut tx = db.transaction().map_err(|_| 503u16)?;
        let account = actor.resolve(&mut tx)?;
        if account.role != boardcraft_account::Role::Owner {
            return Err(ApiError::Status(403));
        }
        tx.commit().map_err(|_| 503u16)?;
        let digest = completed_digest(db, account.id, &entry.run_id)?;
        Ok((archive_path(&digest), entry.path))
    })();
    let mut pending = Some(req);
    let result = lookup.and_then(|(archive, path)| {
        AccountArchive::stream_entry(&archive, &path, |reader, size| {
            let response = Response::new(
                StatusCode(200),
                vec![
                    Header::from_bytes("Content-Type", "application/octet-stream").unwrap(),
                    Header::from_bytes("Cache-Control", "no-store").unwrap(),
                ],
                reader,
                usize::try_from(size).ok(),
                None,
            )
            .with_chunked_threshold(usize::MAX);
            let _ = pending.take().unwrap().respond(response);
        })
        .map_err(import_error)
    });
    if let (Err(error), Some(req)) = (result, pending) {
        let _ = req.respond(Response::empty(error.wire().0));
    }
}

pub(super) fn completed_digest(
    db: &mut Client,
    owner: Uuid,
    run: &str,
) -> Result<String, ApiError> {
    store::account::completed_digest(db, owner, run).map_err(|error| match error {
        store::account::AccountImportError::Database(_) => 503u16.into(),
        _ => zip_error("The completed account import is unavailable."),
    })
}

pub(super) fn archive_path(digest: &str) -> std::path::PathBuf {
    inbox()
        .with_file_name("account-archives")
        .join(format!("{digest}.zip"))
}

pub(super) fn account_details(
    db: &mut Client,
    owner: Uuid,
    run: &str,
    team: bool,
    search: &str,
    offset: i32,
) -> Result<MondayAccountDetails, ApiError> {
    use boardcraft_board::store::monday::account::AccountArchive;
    let unavailable = || zip_error("The exported roster is unavailable.");
    if offset < 0 || search.len() > 4096 {
        return Err(zip_error("Check the search and page number."));
    }
    let digest = completed_digest(db, owner, run)?;
    let mut rows = Vec::new();
    if team {
        let workspace = AccountArchive::workspace_id(&digest);
        let profiles = store::account::roster_page(db, workspace, search, i64::from(offset))
            .map_err(|error| match error {
                store::account::AccountImportError::Database(_) => 503u16.into(),
                _ => unavailable(),
            })?;
        for mut profile in profiles {
            rows.push(MondayAccountDetail {
                title: profile.remove("Name").unwrap_or_default(),
                subtitle: profile.remove("Email").unwrap_or_default(),
                fields: profile
                    .into_iter()
                    .filter(|(_, v)| !v.is_empty())
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect(),
            });
        }
    } else {
        let path = archive_path(&digest);
        for (title, bytes) in
            AccountArchive::files(&path, search, offset as usize).map_err(import_error)?
        {
            rows.push(MondayAccountDetail {
                title,
                subtitle: format!("{bytes} bytes"),
                fields: Vec::new(),
            });
        }
    }
    let more = rows.len() > 100;
    rows.truncate(100);
    Ok(MondayAccountDetails { rows, more })
}

fn inbox() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/account-inbox")
}

fn zip_error(message: &str) -> ApiError {
    ApiError::ItemImportRejected(422, message.to_owned())
}

pub(super) fn check_zip_name(name: &str) -> Result<(), ApiError> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    if name.len() > 240
        || stem.is_empty()
        || name.trim() != name
        || name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        || !name.to_ascii_lowercase().ends_with(".zip")
        || name.chars().any(char::is_control)
        || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        return Err(zip_error(
            "Choose a ZIP file from the server import folder.",
        ));
    }
    Ok(())
}

pub(super) fn account_catalog(
    db: &mut Client,
    owner: Uuid,
) -> Result<MondayAccountCatalog, ApiError> {
    use std::fs;
    let mut files = Vec::new();
    match fs::read_dir(inbox()) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|_| 503u16)?;
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if check_zip_name(&name).is_ok()
                    && entry.file_type().is_ok_and(|kind| kind.is_file())
                {
                    files.push(name);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(zip_error("Could not read the server import folder.")),
    }
    files.sort_unstable();
    let imports = store::account::catalog(db, owner)
        .map_err(|_| 503u16)?
        .into_iter()
        .map(|run| MondayAccountRun {
            id: run.id,
            file_name: run.file_name,
            subdomain: run.subdomain,
            state: run.state,
            message: {
                match run.message.strip_prefix("1 ZIP entries · ") {
                    Some(reason) => format!("1 ZIP entry · {reason}"),
                    None => run.message,
                }
            },
            created_at: run.created_at,
        })
        .collect();
    Ok(MondayAccountCatalog { files, imports })
}

pub(super) fn upload_zip_chunk(
    owner: Uuid,
    id: Uuid,
    name: &str,
    offset: u64,
    total: u64,
    encoded: &str,
    cancel: bool,
) -> Result<String, ApiError> {
    use base64::Engine;
    use std::{fs, io::Write};
    check_zip_name(name)?;
    if total == 0 || total > 128 * 1024 * 1024 * 1024 || id.is_nil() {
        return Err(zip_error("Choose a nonempty ZIP up to 128 GiB."));
    }
    let dir = inbox();
    let staging = dir.join(".uploads");
    let digest = ring::digest::digest(&ring::digest::SHA256, name.as_bytes());
    let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
    let part = staging.join(format!("{owner}-{id}-{total}-{key}.part"));
    if cancel {
        match fs::remove_file(part) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(zip_error("Could not cancel the upload.")),
        }
        return Ok(String::new());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| zip_error("Could not read the upload chunk."))?;
    if bytes.is_empty()
        || bytes.len() > 1024 * 1024
        || offset >= total
        || bytes.len() as u64 > total - offset
    {
        return Err(zip_error("Invalid ZIP chunk size."));
    }
    let destination = dir.join(name);
    let duplicate = || {
        ApiError::ItemImportRejected(
            409,
            "That ZIP already exists. Choose it from the inbox or rename the file.".into(),
        )
    };
    if destination.exists() {
        return Err(duplicate());
    }
    fs::create_dir_all(&staging)
        .map_err(|_| zip_error("Could not open the server import folder."))?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(offset == 0)
        .open(&part)
        .map_err(|_| zip_error("Could not open the upload. Retry from the beginning."))?;
    file.lock()
        .map_err(|_| zip_error("Could not lock this upload."))?;
    if file.metadata().map_err(|_| 503u16)?.len() != offset {
        return Err(zip_error(
            "ZIP chunks arrived out of order. Retry the upload.",
        ));
    }
    use std::io::{Seek, SeekFrom};
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.write_all(&bytes))
        .map_err(|_| zip_error("Could not write the ZIP. Check available disk space."))?;
    if offset + bytes.len() as u64 != total {
        return Ok(String::new());
    }
    file.sync_all()
        .map_err(|_| zip_error("Could not finish writing the ZIP."))?;
    drop(file);
    // Publish only complete files, without overwriting a concurrent upload of the same name.
    let published = fs::hard_link(&part, destination);
    let _ = fs::remove_file(part);
    published.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            duplicate()
        } else {
            zip_error("Could not publish the ZIP to the server inbox.")
        }
    })?;
    Ok(name.to_owned())
}

/// Preserve the server inbox file before validation. Never accept a client path.
pub(super) fn preserve_account_zip(
    name: &str,
    progress: &mut AccountProgress,
) -> Result<(std::path::PathBuf, String), ApiError> {
    use std::{fs, io, path::Path};
    let bad = |message: &str| ApiError::ItemImportRejected(422, message.to_owned());
    check_zip_name(name)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local");
    let source = root.join("account-inbox").join(name);
    let meta = fs::symlink_metadata(&source)
        .map_err(|_| bad("The ZIP is missing from the server import folder."))?;
    let max = 128_u64 * 1024 * 1024 * 1024;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max {
        return Err(bad("Choose a nonempty local ZIP up to 128 GiB."));
    }
    let dir = root.join("account-archives");
    fs::create_dir_all(&dir).map_err(|_| bad("Could not create the private archive folder."))?;
    let temp = dir.join(format!("{}.upload", Uuid::new_v4()));
    let output =
        fs::File::create_new(&temp).map_err(|_| bad("Could not create the private archive."))?;
    let saved = (|| {
        use io::{Read, Write};
        let mut hash_file = |file: &Path, mut output: Option<fs::File>, stage: &str| {
            let mut input =
                fs::File::open(file).map_err(|_| bad("Could not read the account ZIP."))?;
            let mut n = 0u64;
            let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
            let mut buffer = vec![0; 256 * 1024];
            loop {
                if !progress.report(
                    stage,
                    (n >> 20) as usize,
                    meta.len().div_ceil(1024 * 1024) as usize,
                ) {
                    return Err(bad("Account import cancelled."));
                }
                let size = input
                    .read(&mut buffer)
                    .map_err(|_| bad("Could not read the account ZIP."))?;
                if size == 0 {
                    break;
                }
                n += size as u64;
                if n > meta.len() {
                    return Err(bad("The ZIP changed during import."));
                }
                hash.update(&buffer[..size]);
                if let Some(output) = output.as_mut() {
                    output.write_all(&buffer[..size]).map_err(|_| {
                        bad("Could not preserve the ZIP. Check available disk space.")
                    })?;
                }
            }
            drop(output);
            if n != meta.len() {
                return Err(bad(
                    "The ZIP changed during import. Retry with a complete copy.",
                ));
            }
            Ok(hash
                .finish()
                .as_ref()
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<String>())
        };
        let digest = hash_file(&source, Some(output), "Preserving ZIP (MiB)")?;
        let path = dir.join(format!("{digest}.zip"));
        match fs::hard_link(&temp, &path) {
            Ok(()) => (),
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    && hash_file(&path, None, "Verifying saved ZIP (MiB)")? == digest => {}
            _ => {
                return Err(bad(
                    "Could not preserve the source ZIP. Check the archive folder.",
                ));
            }
        }
        Ok((path, digest))
    })();
    let _ = fs::remove_file(temp);
    saved
}
