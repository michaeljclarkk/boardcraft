//! Protected transport for existing-board spreadsheet imports.
use crate::{ApiError, ApiResult, access, web_session};
use boardcraft_board::{BoardId, store::item_import as store};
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
    let rows=db.query("SELECT id,owner_id::text,file_name,state,format,source_board_url,source_board_id,
        revision,workspace_id,board_name,board_id,total_rows,processed_rows,
        total_posts,processed_posts,total_files,processed_files,progress_stage,ignored_rows,error_count,error_text,
        issues::text,warnings::text,
        to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'),
        to_char(updated_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')
        FROM board_item_imports WHERE owner_id=$1 AND ($2::uuid IS NULL OR id=$2)
        ORDER BY created_at DESC,id LIMIT 100",
        &[&owner,&id]).map_err(|_|503u16)?;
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
                7..=11 => Failed,
                _ => return Err(503),
            };
            Ok(GqlItemImportRecord {
                id: r.get(0),
                owner_id: r.get(1),
                file_name: r.get(2),
                state,
                format: if r.get::<_, i16>(4) == 1 {
                    BoardImportFormat::AccountArchive
                } else {
                    BoardImportFormat::Csv
                },
                source_board_url: r.get(5),
                source_board_id: r.get(6),
                revision: i32::try_from(r.get::<_, i64>(7)).map_err(|_| 503u16)?,
                workspace_id: r.get(8),
                board_name: r.get::<_, Option<String>>(9).unwrap_or_default(),
                board_id: r.get(10),
                total_rows: r.get(11),
                processed_rows: r.get(12),
                total_posts: r.get(13),
                processed_posts: r.get(14),
                total_files: r.get(15),
                processed_files: r.get(16),
                progress_stage: r.get::<_, Option<String>>(17).unwrap_or_default(),
                ignored_rows: r.get(18),
                error_count: r.get(19),
                error: r.get(20),
                issues: serde_json::from_str(r.get::<_, Option<&str>>(21).unwrap_or("[]"))
                    .map_err(|_| 503u16)?,
                warnings: serde_json::from_str(r.get::<_, Option<&str>>(22).unwrap_or("[]"))
                    .map_err(|_| 503u16)?,
                created_at: r.get(23),
                updated_at: r.get(24),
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
    last: Option<std::time::Instant>,
}

impl AccountProgress {
    pub(super) fn start(config: &postgres::Config, owner: Uuid) -> Result<Self, ApiError> {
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
        db.execute(
            "INSERT INTO account_import_progress(owner_id,stage) VALUES($1,'Reading ZIP')
            ON CONFLICT(owner_id) DO UPDATE SET stage=EXCLUDED.stage,cancelled=false,paused=false",
            &[&owner],
        )
        .map_err(|_| 503u16)?;
        Ok(Self {
            db,
            owner,
            last: None,
        })
    }

    pub(super) fn report(&mut self, label: &str, done: usize, total: usize) -> bool {
        if done != total
            && self
                .last
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500))
        {
            return true;
        }
        self.last = Some(std::time::Instant::now());
        let stage = format!("{label} · {done} of {total}");
        let mut state = self.db.query_opt(
            "UPDATE account_import_progress SET stage=$2 WHERE owner_id=$1 AND NOT cancelled RETURNING paused",
            &[&self.owner, &stage],
        );
        loop {
            match state {
                Ok(Some(row)) if !row.get::<_,bool>(0) => return true,
                Ok(Some(_)) => std::thread::sleep(std::time::Duration::from_millis(400)),
                _ => return false,
            }
            state = self.db.query_opt(
                "SELECT paused FROM account_import_progress WHERE owner_id=$1 AND NOT cancelled",
                &[&self.owner],
            );
        }
    }
}

impl Drop for AccountProgress {
    fn drop(&mut self) {
        let _ = self.db.execute(
            "DELETE FROM account_import_progress WHERE owner_id=$1",
            &[&self.owner],
        );
    }
}

/// Preserve the server inbox file before validation. Never accept a client path.
pub(super) fn preserve_account_zip(
    name: &str,
    progress: &mut AccountProgress,
) -> Result<(std::path::PathBuf, String), ApiError> {
    use std::{fs, io, path::Path};
    let bad = |message: &str| ApiError::ItemImportRejected(422, message.to_owned());
    if name.is_empty()
        || name.contains(['/', '\\', ':', '\0'])
        || !name.to_ascii_lowercase().ends_with(".zip")
        || name.chars().any(char::is_control)
    {
        return Err(bad("Choose a ZIP file from the server import folder."));
    }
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
                    && hash_file(&path, None, "Verifying saved ZIP (MiB)")? == digest =>
            {
                ()
            }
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
