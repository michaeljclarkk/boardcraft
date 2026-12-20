//! Durable spreadsheet review and atomic publication to existing or new boards.
use crate::BoardId;
use postgres::{Client, Row, Transaction};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

pub use boardcraft_core::MAXIMUM_ITEM_IMPORT_BYTES;
pub use boardcraft_core::MAXIMUM_ITEM_IMPORT_BYTES as MAX_ITEM_IMPORT_BYTES;

pub mod account;
pub(super) mod csv;
mod mapping;

const MAX_ROWS: usize = 1_000;
const STALE_REVIEW: &str = "This import changed. Reload the review and try again.";
const STALE_BOARD: &str =
    "The board structure changed. Reload the board and review your mapping again.";

#[derive(Debug)]
pub enum ItemImportError {
    Missing,
    Conflict(String),
    Rejected(String),
    Database(postgres::Error),
}

impl From<postgres::Error> for ItemImportError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

pub(super) fn rejected(message: impl Into<String>) -> ItemImportError {
    ItemImportError::Rejected(message.into())
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
pub enum ItemImportState {
    Uploaded,
    Invalid,
    Ready,
    Queued,
    Running,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemImportFormat {
    Csv,
    AccountArchive,
}

/// One saved validation issue as listed to the owner.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ItemImportListingIssue {
    pub row: i32,
    pub column: String,
    pub value: String,
    pub message: String,
}

/// One durable import record in an owner's listing across boards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemImportListing {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub file_name: String,
    pub state: ItemImportState,
    pub format: ItemImportFormat,
    pub source_board_url: Option<String>,
    pub source_board_id: Option<String>,
    pub revision: i64,
    pub workspace_id: Option<Uuid>,
    pub board_name: String,
    pub board_id: Option<Uuid>,
    pub total_rows: i32,
    pub processed_rows: i32,
    pub total_posts: i32,
    pub processed_posts: i32,
    pub total_files: i32,
    pub processed_files: i32,
    pub progress_stage: String,
    pub ignored_rows: i32,
    pub error_count: i32,
    pub error: Option<String>,
    pub issues: Vec<ItemImportListingIssue>,
    pub warnings: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemImportRecord {
    pub id: String,
    pub file_name: String,
    pub revision: i64,
    pub state: ItemImportState,
    pub preview: Option<ItemImportPreview>,
    pub configuration: Option<ItemImportConfig>,
    pub issues: Vec<ItemImportIssue>,
    pub error: Option<String>,
    pub receipt: Option<ItemImportReceipt>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemImportPreview {
    pub sheets: Vec<String>,
    pub sheet: Option<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub distinct_values: Vec<Vec<String>>,
    pub total_rows: u32,
    pub header_row: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemImportIssue {
    pub row: u32,
    pub column: String,
    pub value: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ItemImportReceipt {
    pub added: u32,
    pub updated: u32,
    pub skipped: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_item: Option<Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemImportConfig {
    #[serde(default)]
    pub sheet: Option<String>,
    pub board_revision: i64,
    pub group_id: Option<String>,
    pub header_row: u32,
    pub item_name_index: u32,
    pub duplicates: ItemImportDuplicates,
    pub match_column_id: String,
    pub columns: Vec<ItemImportColumn>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemImportDuplicates {
    Add,
    Skip,
    Update,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemImportColumn {
    pub source_index: u32,
    pub column_id: Option<String>,
    pub create_column: bool,
    pub date_format: String,
    pub number_format: String,
    pub people: Vec<ItemImportPerson>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemImportPerson {
    pub source: String,
    pub person_ids: Vec<String>,
}

const RECORD_FIELDS: &str =
    "id,file_name,revision,state,configuration::text,issues::text,error_text,receipt::text";

fn decode<T: DeserializeOwned>(json: &str) -> Result<T, ItemImportError> {
    serde_json::from_str(json).map_err(|_| rejected("Could not read the saved import."))
}

fn record(row: &Row) -> Result<ItemImportRecord, ItemImportError> {
    let state = match row.get::<_, i16>(3) {
        0 => ItemImportState::Uploaded,
        1 => ItemImportState::Invalid,
        2 => ItemImportState::Ready,
        3 => ItemImportState::Queued,
        4 => ItemImportState::Running,
        5 => ItemImportState::Completed,
        6 => ItemImportState::Cancelled,
        7 => ItemImportState::Failed,
        _ => return Err(rejected("Could not read the saved import.")),
    };
    Ok(ItemImportRecord {
        id: row.get::<_, Uuid>(0).to_string(),
        file_name: row.get(1),
        revision: row.get(2),
        state,
        preview: None,
        configuration: row.get::<_, Option<&str>>(4).map(decode).transpose()?,
        issues: decode(row.get(5))?,
        error: row.get(6),
        receipt: row.get::<_, Option<&str>>(7).map(decode).transpose()?,
    })
}

fn read_row(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    locked: bool,
) -> Result<Row, ItemImportError> {
    let lock = if locked { " FOR UPDATE" } else { "" };
    tx.query_opt(
        &format!(
            "SELECT {RECORD_FIELDS},content,csv_delimiter,board_name,workspace_id FROM board_item_imports
            WHERE board_id=$1 AND owner_id=$2 AND id=$3 AND format=0{lock}"
        ),
        &[&board.as_uuid(), &actor, &id],
    )?
    .ok_or(ItemImportError::Missing)
}

pub fn upload(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    file_name: &str,
    content: &[u8],
) -> Result<ItemImportRecord, ItemImportError> {
    let file_name = file_name.trim();
    if id.is_nil()
        || file_name.is_empty()
        || file_name.encode_utf16().count() > 255
        || file_name.contains(['/', '\\', '\0'])
    {
        return Err(rejected("Choose a valid spreadsheet file name."));
    }
    if !file_name.rsplit_once('.').is_some_and(|(_, ext)| {
        ["csv", "tsv", "xlsx"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
    }) {
        return Err(rejected("Choose a CSV, XLSX or TSV spreadsheet."));
    }
    if content.is_empty() || content.len() as u64 > MAXIMUM_ITEM_IMPORT_BYTES {
        return Err(rejected("Choose a nonempty file up to 50 MB."));
    }
    // Validate the spreadsheet before creating a durable, recoverable draft.
    let preview = csv::parse(content, file_name, 1)?.preview();
    let inserted = tx.query_opt(
        &format!(
            "INSERT INTO board_item_imports(id,board_id,owner_id,file_name,content)
            VALUES($1,$2,$3,$4,$5) ON CONFLICT(id) DO NOTHING RETURNING {RECORD_FIELDS}"
        ),
        &[&id, &board.as_uuid(), &actor, &file_name, &content],
    )?;
    if let Some(row) = inserted {
        let mut result = record(&row)?;
        result.preview = Some(preview);
        return Ok(result);
    }
    let row = read_row(tx, board, actor, id, false)?;
    let mut result = record(&row)?;
    if result.file_name != file_name || row.get::<_, &[u8]>(8) != content {
        return Err(ItemImportError::Conflict(
            "This import already contains a different file.".into(),
        ));
    }
    if result.state != ItemImportState::Completed {
        let header = result
            .configuration
            .as_ref()
            .map_or(1, |config| config.header_row);
        let sheet = result
            .configuration
            .as_ref()
            .and_then(|c| c.sheet.as_deref());
        result.preview = Some(
            if header == 1 && sheet.is_none() && row.get::<_, Option<&str>>(9).is_none() {
                preview
            } else {
                csv::parse_delimited(content, file_name, header, row.get(9), sheet)?.preview()
            },
        );
    }
    Ok(result)
}

pub fn read(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    header_row: u32,
) -> Result<ItemImportRecord, ItemImportError> {
    read_sheet(tx, board, actor, id, header_row, None)
}

pub fn read_sheet(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    header_row: u32,
    sheet: Option<&str>,
) -> Result<ItemImportRecord, ItemImportError> {
    let row = read_row(tx, board, actor, id, false)?;
    let mut result = record(&row)?;
    if result.state != ItemImportState::Completed {
        let sheet = sheet.or_else(|| {
            result
                .configuration
                .as_ref()
                .and_then(|c| c.sheet.as_deref())
        });
        result.preview = Some(
            csv::parse_delimited(row.get(8), &result.file_name, header_row, row.get(9), sheet)?
                .preview(),
        );
    }
    Ok(result)
}

/// One source row: source row number, cells, source group, and optional parent row.
pub type CsvPreviewRow = (u32, Vec<String>, Option<String>, Option<u32>);

pub struct CsvPreview {
    pub sheets: Vec<String>,
    pub sheet: Option<String>,
    pub file_name: String,
    pub delimiter: char,
    pub rows: Vec<CsvPreviewRow>,
    pub columns: Vec<(String, &'static str, Vec<String>)>,
    pub total_rows: usize,
    pub excluded_rows: usize,
    pub suggested_monday_layout: bool,
    pub warnings: Vec<String>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "Carries the selected import settings and owning scope into one preview transaction"
)]
pub fn preview_delimited(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    header: u32,
    delimiter: &str,
    grouped: bool,
    sheet: Option<&str>,
) -> Result<CsvPreview, ItemImportError> {
    let row = read_row(tx, board, actor, id, false)?;
    let file_name = row.get::<_, String>(1);
    let table = csv::parse_table(
        row.get(8),
        &file_name,
        header,
        Some(delimiter),
        grouped,
        25_000,
        sheet,
    )?;
    let columns = table
        .headers
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let mut seen = std::collections::HashSet::new();
            let values = table
                .rows
                .iter()
                .map(|r| &r.values[i])
                .filter(|v| !v.is_empty() && seen.insert(*v))
                .take(100)
                .cloned()
                .collect::<Vec<_>>();
            let kind = if values.is_empty() {
                "TEXT"
            } else if values.iter().all(|v| super::columns::valid_date(v)) {
                "DATE"
            } else if values
                .iter()
                .all(|v| matches!(v.as_str(), "true" | "false"))
            {
                "CHECKBOX"
            } else {
                "TEXT"
            };
            (name, kind, values)
        })
        .collect();
    Ok(CsvPreview {
        sheets: table.sheets,
        sheet: table.sheet,
        file_name,
        columns,
        delimiter: table.delimiter,
        total_rows: table.rows.len(),
        rows: table
            .rows
            .into_iter()
            .take(20)
            .map(|r| (r.number, r.values, r.group, r.parent))
            .collect(),
        excluded_rows: table.excluded_rows,
        suggested_monday_layout: table.suggested_monday_layout,
        warnings: table.warnings,
    })
}

pub fn recent(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
) -> Result<Vec<ItemImportRecord>, ItemImportError> {
    tx.query(
        &format!(
            "SELECT {RECORD_FIELDS} FROM board_item_imports WHERE board_id=$1 AND owner_id=$2 AND format=0
            ORDER BY updated_at DESC,id DESC LIMIT 10"
        ),
        &[&board.as_uuid(), &actor],
    )?
    .iter()
    .map(record)
    .collect()
}

/// List an owner's durable import records newest first, optionally narrowed to
/// one id. The listing is capped at 100 records.
pub fn list_records(
    db: &mut Client,
    owner: Uuid,
    id: Option<Uuid>,
) -> Result<Vec<ItemImportListing>, ItemImportError> {
    let rows = db.query(
        "SELECT id,owner_id,file_name,state,format,source_board_url,source_board_id,
        revision,workspace_id,board_name,board_id,total_rows,processed_rows,
        total_posts,processed_posts,total_files,processed_files,progress_stage,ignored_rows,error_count,error_text,
        issues::text,warnings::text,
        to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'),
        to_char(updated_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')
        FROM board_item_imports WHERE owner_id=$1 AND ($2::uuid IS NULL OR id=$2)
        ORDER BY created_at DESC,id LIMIT 100",
        &[&owner, &id],
    )?;
    rows.iter().map(listing_record).collect()
}

fn listing_record(row: &Row) -> Result<ItemImportListing, ItemImportError> {
    let state = match row.get::<_, i16>(3) {
        0 => ItemImportState::Uploaded,
        1 => ItemImportState::Invalid,
        2 => ItemImportState::Ready,
        3 => ItemImportState::Queued,
        4 => ItemImportState::Running,
        5 => ItemImportState::Completed,
        6 => ItemImportState::Cancelled,
        7..=11 => ItemImportState::Failed,
        _ => return Err(rejected("Could not read the saved import.")),
    };
    let format = if row.get::<_, i16>(4) == 1 {
        ItemImportFormat::AccountArchive
    } else {
        ItemImportFormat::Csv
    };
    let issues: Vec<ItemImportListingIssue> =
        decode(row.get::<_, Option<&str>>(21).unwrap_or("[]"))?;
    let warnings: Vec<String> = decode(row.get::<_, Option<&str>>(22).unwrap_or("[]"))?;
    Ok(ItemImportListing {
        id: row.get(0),
        owner_id: row.get(1),
        file_name: row.get(2),
        state,
        format,
        source_board_url: row.get(5),
        source_board_id: row.get(6),
        revision: row.get(7),
        workspace_id: row.get(8),
        board_name: row.get::<_, Option<String>>(9).unwrap_or_default(),
        board_id: row.get(10),
        total_rows: row.get(11),
        processed_rows: row.get(12),
        total_posts: row.get(13),
        processed_posts: row.get(14),
        total_files: row.get(15),
        processed_files: row.get(16),
        progress_stage: row.get::<_, Option<String>>(17).unwrap_or_default(),
        ignored_rows: row.get(18),
        error_count: row.get(19),
        error: row.get(20),
        issues,
        warnings,
        created_at: row.get(23),
        updated_at: row.get(24),
    })
}

/// Store a reviewer-chosen delimiter for an unapplied spreadsheet import.
///
/// The update only applies to the owner's CSV import at the reviewed revision
/// before a receipt exists; every other row is left untouched.
pub fn set_csv_delimiter(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    expected_revision: i64,
    delimiter: &str,
) -> Result<u64, postgres::Error> {
    tx.execute(
        "UPDATE board_item_imports SET csv_delimiter=$1 WHERE id=$2 AND owner_id=$3
         AND board_id=$4 AND revision=$5 AND format=0 AND receipt IS NULL",
        &[
            &delimiter,
            &id,
            &actor,
            &board.as_uuid(),
            &expected_revision,
        ],
    )
}

pub fn validate(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    expected_revision: i64,
    config: ItemImportConfig,
) -> Result<ItemImportRecord, ItemImportError> {
    validate_destination(tx, board, actor, id, expected_revision, config, None)
}

pub fn validate_destination(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    expected_revision: i64,
    config: ItemImportConfig,
    new_board_name: Option<&str>,
) -> Result<ItemImportRecord, ItemImportError> {
    let row = read_row(tx, board, actor, id, true)?;
    let previous = record(&row)?;
    if previous.state == ItemImportState::Completed {
        return Ok(previous);
    }
    if matches!(
        previous.state,
        ItemImportState::Queued | ItemImportState::Running
    ) {
        return Err(ItemImportError::Conflict(
            "This import is already processing.".into(),
        ));
    }
    if previous.revision != expected_revision {
        return Err(ItemImportError::Conflict(STALE_REVIEW.into()));
    }
    let table = csv::parse_delimited(
        row.get(8),
        &previous.file_name,
        config.header_row,
        row.get(9),
        config.sheet.as_deref(),
    )?;
    let mut config = config;
    let name = new_board_name.map(str::trim);
    let mut workspace: Option<Uuid> = None;
    let prepared = if let Some(name) = name {
        if name.is_empty() || name.contains('\0') || name.encode_utf16().count() > 160 {
            return Err(rejected("Enter a board name of up to 160 characters."));
        }
        workspace = Some(
            tx.query_opt(
                "SELECT w.id FROM board_policies b JOIN workspaces w ON b.workspace_id=w.id
             WHERE b.board_id=$1 AND b.active AND w.active FOR SHARE",
                &[&board.as_uuid()],
            )?
            .ok_or_else(|| rejected("Choose a board in an active workspace."))?
            .get(0),
        );
        // Validate against the exact empty destination without publishing a board.
        config.board_revision = 1;
        let mut review = tx.transaction()?;
        let target = spreadsheet_board(&mut review, id)?;
        let prepared = mapping::prepare(&mut review, target, id, &table, &config, false)?;
        review.rollback()?;
        prepared
    } else {
        mapping::prepare(tx, board, id, &table, &config, false)?
    };
    let state = if prepared.issue_count == 0 {
        ItemImportState::Ready
    } else {
        ItemImportState::Invalid
    };
    let error_text = (prepared.issue_count > 0).then(|| {
        format!(
            "Correct {} validation errors and review the mapping again.",
            prepared.issue_count
        )
    });
    let config =
        serde_json::to_string(&config).map_err(|_| rejected("Could not save the mapping."))?;
    let issues = serde_json::to_string(&prepared.issues)
        .map_err(|_| rejected("Could not save the mapping."))?;
    let mut result = record(&tx.query_one(
        &format!("UPDATE board_item_imports SET state=$2,revision=revision+1,
            configuration=$3::text::jsonb,issues=$4::text::jsonb,error_text=$5,board_name=$6,workspace_id=$7,updated_at=clock_timestamp()
            WHERE id=$1 RETURNING {RECORD_FIELDS}"),
        &[&id, &(state as i16), &config, &issues, &error_text, &name.unwrap_or(""), &workspace],
    )?)?;
    result.preview = Some(table.preview());
    Ok(result)
}

fn spreadsheet_board(tx: &mut Transaction<'_>, id: Uuid) -> Result<BoardId, ItemImportError> {
    let board = BoardId::new(id).ok_or_else(|| rejected("Invalid import identity."))?;
    if tx.execute(
        "INSERT INTO boards(id) VALUES($1) ON CONFLICT DO NOTHING",
        &[&id],
    )? != 1
    {
        return Err(rejected(
            "This board already exists. Start a new spreadsheet import.",
        ));
    }
    Ok(board)
}

/// Apply a ready (or already claimed running) import in the caller's
/// transaction. The API queues first and the worker calls this after claiming;
/// tests use it directly to cover the existing atomic publication.
pub fn apply_now(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    actor_name: &str,
    id: Uuid,
    expected_revision: i64,
) -> Result<ItemImportRecord, ItemImportError> {
    let row = read_row(tx, board, actor, id, true)?;
    let previous = record(&row)?;
    if previous.state == ItemImportState::Completed {
        return Ok(previous);
    }
    if previous.revision != expected_revision {
        return Err(ItemImportError::Conflict(STALE_REVIEW.into()));
    }
    let Some(config) = previous.configuration.filter(|_| {
        matches!(
            previous.state,
            ItemImportState::Ready | ItemImportState::Running
        )
    }) else {
        return Err(rejected(
            "Review the complete spreadsheet successfully before importing.",
        ));
    };
    let table = csv::parse_delimited(
        row.get(8),
        &previous.file_name,
        config.header_row,
        row.get(9),
        config.sheet.as_deref(),
    )?;
    let name: &str = row.get(10);
    let board = if name.is_empty() {
        board
    } else {
        let workspace: Uuid = row
            .get::<_, Option<Uuid>>(11)
            .ok_or_else(|| rejected(STALE_BOARD))?;
        tx.query_opt(
            "SELECT 1 FROM workspaces w JOIN board_policies b ON w.id=b.workspace_id
            WHERE w.id=$1 AND w.active AND b.board_id=$2 AND b.active FOR UPDATE",
            &[&workspace, &board.as_uuid()],
        )?
        .ok_or_else(|| rejected(STALE_BOARD))?;
        let target = spreadsheet_board(tx, id)?;
        tx.execute(
            "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
            SELECT $1,$2,$3,COALESCE(MAX(position)+1,0),'private',$4,true
            FROM board_policies WHERE workspace_id=$2",
            &[&id, &workspace, &name, &actor],
        )?;
        tx.execute(
            "INSERT INTO board_owners(board_id,account_id) VALUES($1,$2)",
            &[&id, &actor],
        )?;
        target
    };
    let prepared = mapping::prepare(tx, board, id, &table, &config, true)?;
    if prepared.issue_count > 0 {
        return Err(rejected(
            "The saved mapping no longer validates. Review it again before importing.",
        ));
    }
    let receipt = mapping::apply(tx, board, actor, actor_name, id, &config, prepared)?;
    let processed = receipt.added + receipt.updated + receipt.skipped;
    let receipt = serde_json::to_string(&receipt)
        .map_err(|_| rejected("Could not save the import receipt."))?;
    record(&tx.query_one(
        &format!(
            "UPDATE board_item_imports SET state=5,revision=revision+1,
            receipt=$2::text::jsonb,lease_id=NULL,lease_until=NULL,error_text=NULL,
            progress_stage='Complete',processed_rows=$3,updated_at=clock_timestamp()
            WHERE id=$1 RETURNING {RECORD_FIELDS}"
        ),
        &[&id, &receipt, &(processed as i32)],
    )?)
}

/// Accept the ready import into the durable queue. The row is the work receipt;
/// the recurring worker or the caller's nudge claims it afterwards.
pub fn queue(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    expected_revision: i64,
) -> Result<ItemImportRecord, ItemImportError> {
    let row = read_row(tx, board, actor, id, true)?;
    let previous = record(&row)?;
    if previous.state == ItemImportState::Completed {
        return Ok(previous);
    }
    if previous.revision != expected_revision {
        return Err(ItemImportError::Conflict(STALE_REVIEW.into()));
    }
    if previous.state != ItemImportState::Ready || previous.configuration.is_none() {
        return Err(rejected(
            "Review the complete spreadsheet successfully before importing.",
        ));
    }
    record(&tx.query_one(
        &format!(
            "UPDATE board_item_imports SET state=3,revision=revision+1,error_text=NULL,
            lease_id=NULL,lease_until=NULL,progress_stage='Queued',processed_rows=0,
            updated_at=clock_timestamp()
            WHERE id=$1 RETURNING {RECORD_FIELDS}"
        ),
        &[&id],
    )?)
}

#[derive(Clone, Copy, Debug)]
pub struct ImportClaim {
    pub id: Uuid,
    pub lease_id: Uuid,
    pub revision: i64,
}

/// Claim one queued import, or an expired running import, with
/// `FOR UPDATE SKIP LOCKED`. The lease is committed before processing.
pub fn claim_one(
    db: &mut Client,
    id: Option<Uuid>,
) -> Result<Option<ImportClaim>, ItemImportError> {
    let mut tx = db.transaction()?;
    let lease = Uuid::new_v4();
    let row = tx.query_opt(
        "WITH due AS (
             SELECT id FROM board_item_imports
             WHERE format=0 AND (id=$1 OR $1 IS NULL)
               AND (state=3 OR (state=4 AND lease_until < now()))
             ORDER BY updated_at, id
             LIMIT 1
             FOR UPDATE SKIP LOCKED
         )
         UPDATE board_item_imports i
         SET state=4, lease_id=$2, lease_until=now()+interval '2 minutes',
             revision=i.revision+1, error_text=NULL, progress_stage='Importing items',
             processed_rows=0, updated_at=clock_timestamp()
         FROM due WHERE i.id=due.id
         RETURNING i.id, i.lease_id, i.revision",
        &[&id, &lease],
    )?;
    tx.commit()?;
    Ok(row.map(|row| ImportClaim {
        id: row.get(0),
        lease_id: row.get(1),
        revision: row.get(2),
    }))
}

/// Process a claimed import and record its terminal receipt or failure.
pub fn process_claimed(db: &mut Client, claim: ImportClaim) -> Result<(), ItemImportError> {
    match process_claim_transaction(db, claim) {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = processing_message(&error);
            if let ItemImportError::Database(database) = &error {
                log::error!(
                    "item import {} failed sqlstate={:?}",
                    claim.id,
                    database.code()
                );
            }
            fail_claim(db, claim, &message)?;
            Ok(())
        }
    }
}

fn process_claim_transaction(db: &mut Client, claim: ImportClaim) -> Result<(), ItemImportError> {
    let mut tx = db.transaction()?;
    let row = tx.query_opt(
        "SELECT board_id,owner_id,revision FROM board_item_imports
         WHERE id=$1 AND state=4 AND lease_id=$2 AND lease_until > now()
         FOR UPDATE",
        &[&claim.id, &claim.lease_id],
    )?;
    let Some(row) = row else {
        tx.rollback()?;
        return Ok(());
    };
    let board =
        BoardId::new(row.get(0)).ok_or_else(|| rejected("The saved import has no board."))?;
    let owner: Uuid = row.get(1);
    let revision: i64 = row.get(2);
    // The host always supplies accounts; the board-only schema tests do not, so
    // resolve the display name only when the table exists.
    let has_accounts: bool = tx
        .query_one("SELECT to_regclass('accounts') IS NOT NULL", &[])?
        .get(0);
    let actor_name: String = if has_accounts {
        tx.query_opt(
            "SELECT username FROM accounts WHERE id=$1 AND active AND role='owner' FOR SHARE",
            &[&owner],
        )?
        .ok_or_else(|| rejected("Only an active owner can import a spreadsheet."))?
        .get::<_, String>(0)
    } else {
        "Owner".into()
    };
    apply_now(&mut tx, board, owner, &actor_name, claim.id, revision)?;
    tx.commit()?;
    Ok(())
}

fn fail_claim(db: &mut Client, claim: ImportClaim, message: &str) -> Result<(), ItemImportError> {
    let mut tx = db.transaction()?;
    tx.execute(
        "UPDATE board_item_imports
         SET state=7, revision=revision+1, error_text=$3, lease_id=NULL, lease_until=NULL,
             progress_stage='Failed', updated_at=clock_timestamp()
         WHERE id=$1 AND state=4 AND lease_id=$2",
        &[&claim.id, &claim.lease_id, &message],
    )?;
    tx.commit()?;
    Ok(())
}

fn processing_message(error: &ItemImportError) -> String {
    match error {
        ItemImportError::Missing => "The saved import is unavailable.".into(),
        ItemImportError::Conflict(message) | ItemImportError::Rejected(message) => message.clone(),
        ItemImportError::Database(_) => {
            "Processing failed. Retry resumes the saved file and mapping without duplicating accepted rows.".into()
        }
    }
}

/// Claim and process the named import. The API calls this after committing the
/// queue row; the recurring job calls [`process_due`] without an identity.
pub fn process_one(db: &mut Client, id: Uuid) -> Result<bool, ItemImportError> {
    let Some(claim) = claim_one(db, Some(id))? else {
        return Ok(false);
    };
    process_claimed(db, claim)?;
    Ok(true)
}

/// Claim up to `maximum` imports, matching the application worker's bounded sweep.
pub fn process_due(db: &mut Client, maximum: usize) -> Result<usize, ItemImportError> {
    let mut processed = 0;
    for _ in 0..maximum {
        let Some(claim) = claim_one(db, None)? else {
            break;
        };
        process_claimed(db, claim)?;
        processed += 1;
    }
    Ok(processed)
}
