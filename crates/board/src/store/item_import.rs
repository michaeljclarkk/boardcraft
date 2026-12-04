//! Durable spreadsheet review and application on an existing board.
use crate::BoardId;
use postgres::{Row, Transaction};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

mod csv;
mod mapping;

pub const MAX_ITEM_IMPORT_BYTES: usize = 50 * 1024 * 1024;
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

fn rejected(message: impl Into<String>) -> ItemImportError {
    ItemImportError::Rejected(message.into())
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
pub enum ItemImportState {
    Uploaded,
    Invalid,
    Ready,
    Completed,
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
        3 => ItemImportState::Completed,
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
            "SELECT {RECORD_FIELDS},content FROM board_item_imports
            WHERE board_id=$1 AND owner_id=$2 AND id=$3{lock}"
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
    if !file_name
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("csv") || ext.eq_ignore_ascii_case("tsv"))
    {
        return Err(rejected("Choose a CSV or TSV spreadsheet."));
    }
    if content.is_empty() || content.len() > MAX_ITEM_IMPORT_BYTES {
        return Err(rejected("Choose a nonempty file up to 50 MB."));
    }
    // Validate the text before creating a durable, recoverable draft.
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
        result.preview = Some(if header == 1 {
            preview
        } else {
            csv::parse(content, file_name, header)?.preview()
        });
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
    let row = read_row(tx, board, actor, id, false)?;
    let mut result = record(&row)?;
    if result.state != ItemImportState::Completed {
        result.preview = Some(csv::parse(row.get(8), &result.file_name, header_row)?.preview());
    }
    Ok(result)
}

pub fn recent(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
) -> Result<Vec<ItemImportRecord>, ItemImportError> {
    tx.query(
        &format!(
            "SELECT {RECORD_FIELDS} FROM board_item_imports WHERE board_id=$1 AND owner_id=$2
            ORDER BY updated_at DESC,id DESC LIMIT 10"
        ),
        &[&board.as_uuid(), &actor],
    )?
    .iter()
    .map(record)
    .collect()
}

pub fn validate(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    id: Uuid,
    expected_revision: i64,
    config: ItemImportConfig,
) -> Result<ItemImportRecord, ItemImportError> {
    let row = read_row(tx, board, actor, id, true)?;
    let previous = record(&row)?;
    if previous.state == ItemImportState::Completed {
        return Ok(previous);
    }
    if previous.revision != expected_revision {
        return Err(ItemImportError::Conflict(STALE_REVIEW.into()));
    }
    let table = csv::parse(row.get(8), &previous.file_name, config.header_row)?;
    let prepared = mapping::prepare(tx, board, id, &table, &config, false)?;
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
            configuration=$3::text::jsonb,issues=$4::text::jsonb,error_text=$5,updated_at=clock_timestamp()
            WHERE id=$1 RETURNING {RECORD_FIELDS}"),
        &[&id, &(state as i16), &config, &issues, &error_text],
    )?)?;
    result.preview = Some(table.preview());
    Ok(result)
}

pub fn apply(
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
    let Some(config) = previous
        .configuration
        .filter(|_| previous.state == ItemImportState::Ready)
    else {
        return Err(rejected(
            "Review the complete spreadsheet successfully before importing.",
        ));
    };
    let table = csv::parse(row.get(8), &previous.file_name, config.header_row)?;
    let prepared = mapping::prepare(tx, board, id, &table, &config, true)?;
    if prepared.issue_count > 0 {
        return Err(rejected(
            "The saved mapping no longer validates. Review it again before importing.",
        ));
    }
    let receipt = mapping::apply(tx, board, actor, actor_name, id, &config, prepared)?;
    let receipt = serde_json::to_string(&receipt)
        .map_err(|_| rejected("Could not save the import receipt."))?;
    record(&tx.query_one(
        &format!(
            "UPDATE board_item_imports SET state=3,revision=revision+1,
            receipt=$2::text::jsonb,updated_at=clock_timestamp()
            WHERE id=$1 RETURNING {RECORD_FIELDS}"
        ),
        &[&id, &receipt],
    )?)
}
