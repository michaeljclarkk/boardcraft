//! Monday capture work records and snapshot publication.
//!
//! The capture engine itself lives in the host (it needs HTTP). This module owns
//! the durable record, the lease/pause state machine and the snapshot archive
//! reader/writer so the same rules are used by the worker, the API and tests.
use crate::{
    BoardId, ItemId,
    store::{
        self, CellValue, ColumnError, ColumnKind, CountryValue, DateValue, EmailValue, LinkValue,
        LocationValue, PhoneValue, TagsValue, TimelineValue,
    },
};
use postgres::{Client, Row, Transaction};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::Path,
};
use uuid::Uuid;

use super::item_import::{ItemImportError, rejected};

pub const MAXIMUM_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub const MAXIMUM_MANIFEST_BYTES: u64 = 512 * 1024 * 1024;
pub const MAXIMUM_ASSET_BYTES: u64 = 512 * 1024 * 1024;
pub const MAXIMUM_CAPTURE_REQUESTS: u32 = 5_000;

const CAPTURE_UPLOADED: i16 = 0;
const CAPTURE_QUEUED: i16 = 8;
const CAPTURING: i16 = 9;
const CAPTURE_PAUSING: i16 = 10;
const CAPTURE_PAUSED: i16 = 11;
const IMPORT_QUEUED: i16 = 3;
const IMPORT_COMPLETED: i16 = 5;
const IMPORT_FAILED: i16 = 7;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaptureProgress {
    pub stage: String,
    pub completed: u32,
    pub total: u32,
    pub items: u32,
    pub posts: u32,
    pub files: u32,
}

impl Default for CaptureProgress {
    fn default() -> Self {
        Self {
            stage: "Capturing selected Monday board".into(),
            completed: 0,
            total: 0,
            items: 0,
            posts: 0,
            files: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaptureRecord {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub board_name: String,
    pub source_board_url: String,
    pub source_board_id: String,
    pub state: i16,
    pub revision: i64,
    pub progress_stage: String,
    pub capture_items: u32,
    pub capture_posts: u32,
    pub capture_files: u32,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub source_archive_path: Option<String>,
    pub content_hash: Option<String>,
    pub file_name: String,
    pub monday_import_set_id: Option<Uuid>,
    pub monday_import_set_resolved: bool,
    pub monday_import_set_error: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct CaptureClaim {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub lease_id: Uuid,
    pub revision: i64,
}

#[derive(Clone, Debug, Default)]
pub struct CaptureOutcome {
    pub archive_path: String,
    pub content_hash: String,
    pub items: u32,
    pub posts: u32,
    pub files: u32,
    pub warnings: Vec<String>,
    pub complete: bool,
    pub error: Option<String>,
}

const CAPTURE_FIELDS: &str = "id,owner_id,workspace_id,board_name,source_board_url,source_board_id,state,revision,progress_stage,capture_items,capture_posts,capture_files,warnings::text,error_text,source_archive_path,content_hash,file_name,monday_import_set_id,monday_import_set_resolved,monday_import_set_error";

fn capture_record(row: &Row) -> Result<CaptureRecord, ItemImportError> {
    Ok(CaptureRecord {
        id: row.get(0),
        owner_id: row.get(1),
        workspace_id: row.get(2),
        board_name: row.get(3),
        source_board_url: row.get(4),
        source_board_id: row.get(5),
        state: row.get(6),
        revision: row.get(7),
        progress_stage: row.get(8),
        capture_items: row.get::<_, i32>(9).max(0) as u32,
        capture_posts: row.get::<_, i32>(10).max(0) as u32,
        capture_files: row.get::<_, i32>(11).max(0) as u32,
        warnings: serde_json::from_str(row.get(12)).unwrap_or_default(),
        error: row.get(13),
        source_archive_path: row.get(14),
        content_hash: row.get(15),
        file_name: row.get(16),
        monday_import_set_id: row.get(17),
        monday_import_set_resolved: row.get(18),
        monday_import_set_error: row.get(19),
    })
}

/// Create the durable capture intent. The URL and numeric board id are already
/// validated by the caller; the row is the work receipt from this transaction on.
pub fn start_capture(
    tx: &mut Transaction<'_>,
    id: Uuid,
    owner: Uuid,
    workspace: Option<Uuid>,
    source_board_url: &str,
    source_board_id: &str,
    board_name: &str,
) -> Result<CaptureRecord, ItemImportError> {
    if id.is_nil() || source_board_id.is_empty() || board_name.trim().is_empty() {
        return Err(rejected("Choose a Monday board and a board name."));
    }
    let row = tx.query_opt(
        &format!(
            "INSERT INTO board_item_imports(
                id,board_id,owner_id,file_name,content,state,format,board_name,workspace_id,
                source_board_url,source_board_id,progress_stage,configuration)
             VALUES($1,NULL,$2,$3,''::bytea,$4,1,$3,$5,$6,$7,'Waiting to capture',NULL)
             ON CONFLICT(id) DO NOTHING
             RETURNING {CAPTURE_FIELDS}"
        ),
        &[
            &id,
            &owner,
            &board_name.trim(),
            &CAPTURE_QUEUED,
            &workspace,
            &source_board_url,
            &source_board_id,
        ],
    )?;
    if let Some(row) = row {
        return capture_record(&row);
    }
    let existing = tx.query_opt(
        &format!("SELECT {CAPTURE_FIELDS} FROM board_item_imports WHERE id=$1 AND owner_id=$2"),
        &[&id, &owner],
    )?;
    existing
        .as_ref()
        .map(capture_record)
        .transpose()?
        .ok_or(ItemImportError::Missing)
}

pub fn read_capture(
    db: &mut impl postgres::GenericClient,
    owner: Uuid,
    id: Uuid,
) -> Result<CaptureRecord, ItemImportError> {
    db.query_opt(
        &format!(
            "SELECT {CAPTURE_FIELDS} FROM board_item_imports
             WHERE id=$1 AND owner_id=$2 AND format=1"
        ),
        &[&id, &owner],
    )?
    .as_ref()
    .map(capture_record)
    .transpose()?
    .ok_or(ItemImportError::Missing)
}

pub fn recent_captures(
    db: &mut impl postgres::GenericClient,
    owner: Uuid,
    workspace: Option<Uuid>,
) -> Result<Vec<CaptureRecord>, ItemImportError> {
    db.query(
        &format!(
            "SELECT {CAPTURE_FIELDS} FROM board_item_imports
             WHERE owner_id=$1 AND format=1 AND ($2::uuid IS NULL OR workspace_id=$2)
             ORDER BY updated_at DESC,id DESC LIMIT 50"
        ),
        &[&owner, &workspace],
    )?
    .iter()
    .map(capture_record)
    .collect()
}

/// Ask a running capture to stop at its next checkpoint. A queued capture can/// pause immediately; a paused capture keeps its revision and progress.
pub fn request_pause(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    id: Uuid,
) -> Result<CaptureRecord, ItemImportError> {
    let row = tx.query_opt(
        &format!(
            "SELECT {CAPTURE_FIELDS} FROM board_item_imports
             WHERE id=$1 AND owner_id=$2 AND format=1 FOR UPDATE"
        ),
        &[&id, &owner],
    )?;
    let record = row
        .as_ref()
        .map(capture_record)
        .transpose()?
        .ok_or(ItemImportError::Missing)?;
    let state = match record.state {
        CAPTURE_QUEUED => CAPTURE_PAUSED,
        CAPTURING => CAPTURE_PAUSING,
        CAPTURE_PAUSING | CAPTURE_PAUSED => return Ok(record),
        _ => {
            return Err(ItemImportError::Conflict(
                "Only a queued or running capture can be paused.".into(),
            ));
        }
    };
    let row = tx.query_one(
        &format!(
            "UPDATE board_item_imports SET state=$2::smallint,revision=revision+1,
             lease_id=CASE WHEN $2::smallint=$3::smallint THEN lease_id ELSE NULL END,
             lease_until=CASE WHEN $2::smallint=$3::smallint THEN lease_until ELSE NULL END,
             progress_stage=$4,updated_at=clock_timestamp()
             WHERE id=$1 RETURNING {CAPTURE_FIELDS}"
        ),
        &[
            &id,
            &state,
            &CAPTURE_PAUSING,
            &(if state == CAPTURE_PAUSED {
                "Capture paused"
            } else {
                "Pausing capture at the next checkpoint"
            }),
        ],
    )?;
    capture_record(&row)
}

/// Resume a paused capture by putting it back on the queue. The saved private
/// checkpoints are reused by the capture engine through the same capture id.
pub fn resume_capture(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    id: Uuid,
) -> Result<CaptureRecord, ItemImportError> {
    let row = tx.query_opt(
        &format!(
            "SELECT {CAPTURE_FIELDS} FROM board_item_imports
             WHERE id=$1 AND owner_id=$2 AND format=1 FOR UPDATE"
        ),
        &[&id, &owner],
    )?;
    let record = row
        .as_ref()
        .map(capture_record)
        .transpose()?
        .ok_or(ItemImportError::Missing)?;
    if record.state == CAPTURE_QUEUED {
        return Ok(record);
    }
    if !matches!(record.state, CAPTURE_PAUSED | CAPTURE_PAUSING) {
        return Err(ItemImportError::Conflict(
            "Only a paused capture can resume.".into(),
        ));
    }
    let row = tx.query_one(
        &format!(
            "UPDATE board_item_imports SET state=$2,revision=revision+1,
             lease_id=NULL,lease_until=NULL,error_text=NULL,
             progress_stage='Waiting to capture',updated_at=clock_timestamp()
             WHERE id=$1 RETURNING {CAPTURE_FIELDS}"
        ),
        &[&id, &CAPTURE_QUEUED],
    )?;
    capture_record(&row)
}

/// Claim one queued capture or an expired running one. The two-minute lease is
/// committed before the capture starts, exactly like the spreadsheet worker.
pub fn claim_capture(db: &mut Client) -> Result<Option<CaptureClaim>, ItemImportError> {
    let mut tx = db.transaction()?;
    let lease = Uuid::new_v4();
    let row = tx.query_opt(
        "WITH due AS (
             SELECT id FROM board_item_imports
             WHERE format=1
               AND (state=$1 OR (state=$2 AND lease_until < now()))
             ORDER BY updated_at, id
             LIMIT 1
             FOR UPDATE SKIP LOCKED
         )
         UPDATE board_item_imports i
         SET state=$2, lease_id=$3, lease_until=now()+interval '2 minutes',
             revision=i.revision+1, error_text=NULL,
             progress_stage='Capturing selected Monday board', updated_at=clock_timestamp()
         FROM due WHERE i.id=due.id
         RETURNING i.id,i.owner_id,i.lease_id,i.revision",
        &[&CAPTURE_QUEUED, &CAPTURING, &lease],
    )?;
    tx.commit()?;
    Ok(row.map(|row| CaptureClaim {
        id: row.get(0),
        owner_id: row.get(1),
        lease_id: row.get(2),
        revision: row.get(3),
    }))
}

/// Extend the lease and publish bounded progress. Returns false when the lease
/// was lost, so the capture can be cancelled before it writes its archive.
pub fn renew_capture(
    db: &mut Client,
    claim: CaptureClaim,
    progress: &CaptureProgress,
) -> Result<bool, ItemImportError> {
    let stage = if progress.total > 0 {
        format!(
            "{} ({}/{})",
            progress.stage, progress.completed, progress.total
        )
    } else if progress.completed > 0 {
        format!("{} ({} captured)", progress.stage, progress.completed)
    } else {
        progress.stage.clone()
    };
    let updated = db.execute(
        "UPDATE board_item_imports
         SET lease_until=now()+interval '2 minutes',progress_stage=$4,
             capture_items=$5,capture_posts=$6,capture_files=$7,
             revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state=$2 AND lease_id=$3 AND lease_until > now()",
        &[
            &claim.id,
            &CAPTURING,
            &claim.lease_id,
            &stage,
            &(progress.items as i32),
            &(progress.posts as i32),
            &(progress.files as i32),
        ],
    )?;
    Ok(updated > 0)
}

/// A paused capture stops without publishing a mutable archive. The counts stay
/// at the last verified progress and the same private checkpoints are resumed.
pub fn acknowledge_pause(
    db: &mut Client,
    claim: CaptureClaim,
    progress: &CaptureProgress,
) -> Result<(), ItemImportError> {
    db.execute(
        "UPDATE board_item_imports
         SET state=$4,lease_id=NULL,lease_until=NULL,
             capture_items=$5,capture_posts=$6,capture_files=$7,
             progress_stage='Capture paused',revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state=$2 AND lease_id=$3",
        &[
            &claim.id,
            &CAPTURE_PAUSING,
            &claim.lease_id,
            &CAPTURE_PAUSED,
            &(progress.items as i32),
            &(progress.posts as i32),
            &(progress.files as i32),
        ],
    )?;
    Ok(())
}

/// The immutable archive and its verified receipt become the capture result.
pub fn complete_capture(
    db: &mut Client,
    claim: CaptureClaim,
    outcome: CaptureOutcome,
) -> Result<bool, ItemImportError> {
    let warnings = serde_json::to_string(&outcome.warnings)
        .map_err(|_| rejected("Could not save the capture warnings."))?;
    let (state, error) = if outcome.complete {
        (CAPTURE_UPLOADED, None)
    } else {
        (IMPORT_FAILED, outcome.error)
    };
    let updated = db.execute(
        "UPDATE board_item_imports
         SET state=$4,source_archive_path=$5,content_hash=$6,capture_items=$7,
             capture_posts=$8,capture_files=$9,warnings=$10::text::jsonb,
             error_text=$11,error_count=$12,lease_id=NULL,lease_until=NULL,
             progress_stage=$13,revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state=$2 AND lease_id=$3 AND lease_until > now()",
        &[
            &claim.id,
            &CAPTURING,
            &claim.lease_id,
            &state,
            &outcome.archive_path,
            &outcome.content_hash,
            &(outcome.items as i32),
            &(outcome.posts as i32),
            &(outcome.files as i32),
            &warnings,
            &error,
            &(i32::from(error.is_some())),
            &(if outcome.complete {
                "Capture saved — review and validate the snapshot"
            } else {
                "Incomplete capture — source checkpoints retained"
            }),
        ],
    )?;
    Ok(updated > 0)
}

pub fn fail_capture(
    db: &mut Client,
    claim: CaptureClaim,
    message: &str,
) -> Result<(), ItemImportError> {
    db.execute(
        "UPDATE board_item_imports
         SET state=$4,revision=revision+1,error_text=$5,error_count=1,
             lease_id=NULL,lease_until=NULL,progress_stage='Capture needs attention',
             updated_at=clock_timestamp()
         WHERE id=$1 AND state=$2 AND lease_id=$3",
        &[
            &claim.id,
            &CAPTURING,
            &claim.lease_id,
            &IMPORT_FAILED,
            &message,
        ],
    )?;
    Ok(())
}

/// A process that stopped while pausing leaves an independent record that the
/// next worker can safely move to the paused state.
pub fn recover_paused(db: &mut Client) -> Result<usize, ItemImportError> {
    Ok(db.execute(
        "UPDATE board_item_imports
         SET state=$2,lease_id=NULL,lease_until=NULL,revision=revision+1,
             updated_at=clock_timestamp()
         WHERE format=1 AND state=$1 AND (lease_until IS NULL OR lease_until < now())",
        &[&CAPTURE_PAUSING, &CAPTURE_PAUSED],
    )? as usize)
}

/// Queue a captured snapshot for publication. Validation is deliberately small
/// here; the worker re-reads and verifies the immutable archive.
pub fn queue_snapshot(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    id: Uuid,
    expected_revision: i64,
) -> Result<CaptureRecord, ItemImportError> {
    let row = tx.query_opt(
        &format!(
            "SELECT {CAPTURE_FIELDS},state,revision FROM board_item_imports
             WHERE id=$1 AND owner_id=$2 AND format=1 FOR UPDATE"
        ),
        &[&id, &owner],
    )?;
    let Some(row) = row else {
        return Err(ItemImportError::Missing);
    };
    let record = capture_record(&row)?;
    if record.state == IMPORT_COMPLETED {
        return Ok(record);
    }
    if record.revision != expected_revision {
        return Err(ItemImportError::Conflict(
            "This capture changed. Reload it and try again.".into(),
        ));
    }
    let Some(path) = record.source_archive_path.as_deref() else {
        return Err(rejected(
            "Capture the Monday board successfully before importing it.",
        ));
    };
    if !Path::new(path).is_file() {
        return Err(rejected(
            "The preserved snapshot archive is unavailable. Restore the archive directory before retrying.",
        ));
    }
    let row = tx.query_one(
        &format!(
            "UPDATE board_item_imports SET state=$2,revision=revision+1,error_text=NULL,
             lease_id=NULL,lease_until=NULL,progress_stage='Queued',
             processed_rows=0,processed_posts=0,processed_files=0,updated_at=clock_timestamp()
             WHERE id=$1 RETURNING {CAPTURE_FIELDS}"
        ),
        &[&id, &IMPORT_QUEUED],
    )?;
    capture_record(&row)
}

/// Read a snapshot ZIP into its manifest and asset bytes without trusting sizes
/// or paths. The archive stays the immutable source of record.
pub struct SnapshotArchive {
    pub manifest: serde_json::Value,
    assets: HashMap<String, usize>,
    zip: std::cell::RefCell<zip::ZipArchive<fs::File>>,
}

impl SnapshotArchive {
    fn original(&self, id: &str) -> Result<Option<Vec<u8>>, ItemImportError> {
        let Some(index) = self.assets.get(id) else {
            return Ok(None);
        };
        let mut zip = self.zip.borrow_mut();
        let file = zip
            .by_index(*index)
            .map_err(|_| rejected("The snapshot file entry is missing."))?;
        let size = file.size();
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| rejected("The original file is unreadable."))?;
        if bytes.len() as u64 != size {
            return Err(rejected("The original file size changed."));
        }
        Ok(Some(bytes))
    }
    pub fn open(path: &Path) -> Result<Self, ItemImportError> {
        let file = fs::File::open(path)
            .map_err(|_| rejected("The preserved snapshot ZIP could not be opened."))?;
        let mut zip = zip::ZipArchive::new(file)
            .map_err(|_| rejected("The preserved snapshot ZIP is malformed."))?;
        let mut assets = HashMap::new();
        let mut manifest: Option<serde_json::Value> = None;
        let mut expanded = 0u64;
        if zip.is_empty() || zip.len() > 100_001 {
            return Err(rejected(
                "The snapshot ZIP must contain snapshot.json and at most 100,000 assets.",
            ));
        }
        for index in 0..zip.len() {
            let entry = zip
                .by_index(index)
                .map_err(|_| rejected("The preserved snapshot ZIP is malformed."))?;
            let name = entry.name().to_owned();
            let expected = entry.size();
            if name.contains('\\')
                || name.starts_with('/')
                || name
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
            {
                return Err(rejected("The snapshot ZIP contains an unsafe path."));
            }
            let limit = if name == "snapshot.json" {
                MAXIMUM_MANIFEST_BYTES
            } else if let Some(id) = name.strip_prefix("assets/") {
                if id.is_empty() {
                    return Err(rejected(
                        "The snapshot ZIP contains an empty asset identity.",
                    ));
                }
                MAXIMUM_ASSET_BYTES
            } else {
                return Err(rejected(
                    "The snapshot ZIP contains undeclared files. Only snapshot.json and assets/ are accepted.",
                ));
            };
            if expected > limit || expanded > MAXIMUM_ARCHIVE_BYTES - expected {
                return Err(rejected(
                    "The snapshot exceeds the 16 GiB expanded or per-entry source bound.",
                ));
            }
            expanded += expected;
            if name != "snapshot.json" {
                if assets.insert(name[7..].to_owned(), index).is_some() {
                    return Err(rejected("Duplicate asset identity."));
                }
                continue;
            }
            if manifest.is_some() {
                return Err(rejected("Duplicate snapshot manifest."));
            }
            let mut bytes = Vec::with_capacity(expected as usize);
            let mut reader = entry.take(expected + 1);
            reader
                .read_to_end(&mut bytes)
                .map_err(|_| rejected("The snapshot ZIP ended before its declared size."))?;
            if bytes.len() as u64 != expected {
                return Err(rejected(
                    "The snapshot ZIP expands beyond its declared entry size.",
                ));
            }
            if name == "snapshot.json" {
                manifest = Some(
                    serde_json::from_slice(&bytes)
                        .map_err(|_| rejected("The snapshot manifest is malformed."))?,
                );
            }
        }
        let manifest =
            manifest.ok_or_else(|| rejected("The snapshot ZIP has no snapshot.json."))?;
        let format = manifest.get("format").and_then(|value| value.as_str());
        if format != Some("reference.monday-board.v1")
            && format != Some("boardcraft.monday-board.v1")
        {
            return Err(rejected("Choose a Monday board snapshot ZIP."));
        }
        Ok(Self {
            manifest,
            assets,
            zip: std::cell::RefCell::new(zip),
        })
    }
}

/// Write the manifest and verified original bytes as one stored ZIP. Writing to
/// a temporary sibling and renaming keeps a failed capture from becoming the
/// accepted archive.
pub fn write_archive(
    destination: &Path,
    manifest: &serde_json::Value,
    assets: &[(String, std::path::PathBuf)],
) -> Result<(String, String), ItemImportError> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|_| rejected("The snapshot archive directory could not be created."))?;
    }
    let pending = destination.with_extension("zip.pending");
    let bytes = serde_json::to_vec(manifest)
        .map_err(|_| rejected("The snapshot manifest could not be encoded."))?;
    if bytes.len() as u64 > MAXIMUM_MANIFEST_BYTES {
        return Err(rejected("The snapshot manifest exceeds the 512 MiB bound."));
    }
    {
        let file = fs::File::create(&pending)
            .map_err(|_| rejected("The snapshot archive could not be created."))?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("snapshot.json", options)
            .map_err(|_| rejected("The snapshot archive could not be written."))?;
        zip.write_all(&bytes)
            .map_err(|_| rejected("The snapshot archive could not be written."))?;
        for (id, content) in assets {
            zip.start_file(format!("assets/{id}"), options)
                .map_err(|_| rejected("The snapshot archive could not be written."))?;
            let mut input = fs::File::open(content)
                .map_err(|_| rejected("The original file checkpoint is missing."))?;
            std::io::copy(&mut input, &mut zip)
                .map_err(|_| rejected("The snapshot archive could not be written."))?;
        }
        zip.finish()
            .map_err(|_| rejected("The snapshot archive could not be finished."))?;
    }
    let hash = sha256_file(&pending)?;
    if destination.exists() {
        let existing = sha256_file(destination)?;
        if existing.eq_ignore_ascii_case(&hash) {
            let _ = fs::remove_file(&pending);
            return Ok((existing, destination.display().to_string()));
        }
        let _ = fs::remove_file(&pending);
        return Err(rejected(
            "This capture identity already has a different preserved archive. Start a new capture.",
        ));
    }
    fs::rename(&pending, destination)
        .map_err(|_| rejected("The snapshot archive could not be accepted."))?;
    Ok((hash, destination.display().to_string()))
}

pub fn sha256_file(path: &Path) -> Result<String, ItemImportError> {
    let mut file =
        fs::File::open(path).map_err(|_| rejected("The snapshot archive could not be read."))?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; 81920];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|_| rejected("The snapshot archive could not be read."))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(format!("{:X}", digest.finalize()))
}

/// Persist a whole selected Monday board set in one transaction. The root is the
/// set identity; related members share it and are captured by the same worker.
pub fn begin_set(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    root_id: Uuid,
    workspace: Option<Uuid>,
    board_url: &str,
    source_id: &str,
    board_name: &str,
    related: &[(String, String, String)],
) -> Result<Vec<CaptureRecord>, ItemImportError> {
    if root_id.is_nil() || related.len() > 25 {
        return Err(rejected("Choose at most 25 distinct related boards."));
    }
    let mut requested = HashSet::from([source_id.to_owned()]);
    if related
        .iter()
        .any(|(id, _, _)| !requested.insert(id.clone()))
        || board_name.trim().is_empty()
        || board_name.chars().count() > 160
    {
        return Err(rejected("Choose a valid name and distinct source boards."));
    }
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&root_id.to_string()],
    )?;
    let prior = set_members(tx, root_id)?;
    if !prior.is_empty() {
        if prior
            .iter()
            .all(|m| m.owner_id == owner && m.workspace_id == workspace)
            && prior.iter().any(|m| {
                m.id == root_id && m.source_board_url == board_url && m.board_name == board_name
            })
            && prior
                .iter()
                .map(|m| m.source_board_id.clone())
                .collect::<HashSet<_>>()
                == requested
        {
            return Ok(prior);
        }
        return Err(rejected("The saved selection differs from this request."));
    }
    let mut records = Vec::new();
    records.push(insert_set_member(
        tx, owner, root_id, root_id, workspace, board_url, source_id, board_name,
    )?);
    for (related_id, url, name) in related {
        let member = stable(root_id, "related-board", related_id);
        records.push(insert_set_member(
            tx, owner, member, root_id, workspace, url, related_id, name,
        )?);
    }
    Ok(records)
}

#[allow(clippy::too_many_arguments)]
fn insert_set_member(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    id: Uuid,
    set: Uuid,
    workspace: Option<Uuid>,
    url: &str,
    source_id: &str,
    name: &str,
) -> Result<CaptureRecord, ItemImportError> {
    let file_name = format!("monday-{source_id}-{id}.zip");
    let row = tx.query_opt(
        &format!(
            "INSERT INTO board_item_imports(
                id,board_id,owner_id,file_name,content,state,format,board_name,workspace_id,
                source_board_url,source_board_id,monday_import_set_id,progress_stage,configuration)
             VALUES($1,NULL,$2,$3,''::bytea,$4,1,$5,$6,$7,$8,$9,'Queued to capture selected Monday board',NULL)
             ON CONFLICT(id) DO NOTHING
             RETURNING {CAPTURE_FIELDS}"
        ),
        &[
            &id,
            &owner,
            &file_name,
            &CAPTURE_QUEUED,
            &name.chars().take(255).collect::<String>(),
            &workspace,
            &url,
            &source_id,
            &set,
        ],
    )?;
    if let Some(row) = row {
        return capture_record(&row);
    }
    tx.query_opt(
        &format!("SELECT {CAPTURE_FIELDS} FROM board_item_imports WHERE id=$1 AND owner_id=$2 AND monday_import_set_id=$3 AND source_board_id=$4"),
        &[&id,&owner,&set,&source_id],
    )?
    .as_ref()
    .map(capture_record)
    .transpose()?
    .ok_or(ItemImportError::Missing)
}

pub fn set_members(
    tx: &mut impl postgres::GenericClient,
    root: Uuid,
) -> Result<Vec<CaptureRecord>, ItemImportError> {
    tx.query(
        &format!(
            "SELECT {CAPTURE_FIELDS} FROM board_item_imports
             WHERE monday_import_set_id=$1 ORDER BY created_at,id"
        ),
        &[&root],
    )?
    .iter()
    .map(capture_record)
    .collect()
}

/// Resolve sets whose members have all reached a terminal state. A failed or
/// cancelled member leaves the set in "needs attention" with a durable reason;
/// a fully published set is marked resolved exactly once. The query only returns
/// roots that have no member still capturing or importing, so one pass cannot
/// spin on the same pending set.
pub fn resolve_sets(db: &mut Client, maximum: usize) -> Result<usize, ItemImportError> {
    let mut resolved = 0;
    for _ in 0..maximum {
        let mut tx = db.transaction()?;
        let root = tx.query_opt(
            "SELECT i.id FROM board_item_imports i
             WHERE i.format=1 AND i.monday_import_set_id=i.id
               AND NOT i.monday_import_set_resolved
               AND i.monday_import_set_error IS NULL
               AND NOT EXISTS (
                   SELECT 1 FROM board_item_imports m
                   WHERE m.monday_import_set_id=i.id AND m.state NOT IN (5,6,7)
               )
             ORDER BY i.updated_at, i.id
             LIMIT 1
             FOR UPDATE SKIP LOCKED",
            &[],
        )?;
        let Some(root) = root else {
            tx.commit()?;
            break;
        };
        let id: Uuid = root.get(0);
        let members = tx.query(
            "SELECT state FROM board_item_imports WHERE monday_import_set_id=$1",
            &[&id],
        )?;
        let failed = members
            .iter()
            .any(|row| matches!(row.get::<_, i16>(0), 6 | 7));
        if failed {
            tx.execute(
                "UPDATE board_item_imports
                 SET monday_import_set_error=$2,updated_at=clock_timestamp()
                 WHERE id=$1",
                &[
                    &id,
                    &"A selected board could not be captured or imported. Review its error, retry it and resolve the set again.",
                ],
            )?;
        } else {
            let boards = tx.query("SELECT board_id FROM board_item_imports WHERE monday_import_set_id=$1 AND state=5 AND board_id IS NOT NULL ORDER BY board_id", &[&id])?
                .iter().map(|r|r.get::<_,Uuid>(0)).collect::<Vec<_>>();
            for source in &boards {
                for target in &boards {
                    if tx.query_opt("SELECT FROM imported_relationship_columns c JOIN board_item_imports i ON i.board_id=$2 AND i.source_board_id=ANY(c.target_source_board_ids) WHERE c.board_id=$1 AND i.state=5 LIMIT 1",&[source,target])?.is_some() {
                        resolve_connections(&mut tx,*source,*target,None)?;
                    }
                }
            }
            tx.execute(
                "UPDATE board_item_imports
                 SET monday_import_set_resolved=true,monday_import_set_error=NULL,
                     updated_at=clock_timestamp()
                 WHERE id=$1",
                &[&id],
            )?;
            resolved += 1;
        }
        tx.commit()?;
    }
    Ok(resolved)
}

// ---------------------------------------------------------------------------
// Snapshot publication
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SnapshotReceipt {
    pub board_id: Uuid,
    pub groups: u32,
    pub columns: u32,
    pub items: u32,
    pub posts: u32,
    pub files: u32,
    pub refreshed: u32,
    pub preserved: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    LongText,
    Status,
    Number,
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
    Tags,
    People,
    Files,
    Connect,
}

fn monday_kind(value: &str) -> Kind {
    match value {
        "long_text" | "text_content" => Kind::LongText,
        "status" | "color" => Kind::Status,
        "numbers" | "number" => Kind::Number,
        "checkbox" => Kind::Checkbox,
        "date" => Kind::Date,
        "link" | "url" => Kind::Link,
        "email" => Kind::Email,
        "phone" => Kind::Phone,
        "hour" => Kind::Hour,
        "country" => Kind::Country,
        "week" => Kind::Week,
        "location" => Kind::Location,
        "timeline" => Kind::Timeline,
        "tags" => Kind::Tags,
        "people" => Kind::People,
        "files" => Kind::Files,
        "board_relation" | "connect_boards" | "dependency" => Kind::Connect,
        _ => Kind::Text,
    }
}

fn column_kind(kind: Kind) -> ColumnKind {
    match kind {
        Kind::Text | Kind::Connect => ColumnKind::Text,
        Kind::People => ColumnKind::People,
        Kind::LongText => ColumnKind::LongText,
        Kind::Status => ColumnKind::Status,
        Kind::Number => ColumnKind::Number,
        Kind::Checkbox => ColumnKind::Checkbox,
        Kind::Date => ColumnKind::Date,
        Kind::Link => ColumnKind::Link,
        Kind::Email => ColumnKind::Email,
        Kind::Phone => ColumnKind::Phone,
        Kind::Hour => ColumnKind::Hour,
        Kind::Country => ColumnKind::Country,
        Kind::Week => ColumnKind::Week,
        Kind::Location => ColumnKind::Location,
        Kind::Timeline => ColumnKind::Timeline,
        Kind::Tags => ColumnKind::Tags,
        Kind::Files => ColumnKind::Files,
    }
}

fn text(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|value| match value {
            serde_json::Value::String(text) => Some(text.clone()),
            serde_json::Value::Null => None,
            other => Some(other.to_string()),
        })
        .unwrap_or_default()
}

fn array<'a>(value: &'a serde_json::Value, key: &str) -> &'a [serde_json::Value] {
    value
        .get(key)
        .and_then(|value| value.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// A cell value from Monday's stringified JSON. Monday returns display text in
/// `text` and the machine value in `value`; both are captured, and publication
/// uses the machine value first.
fn parse_cell(value: &serde_json::Value) -> serde_json::Value {
    let raw = match value.get("value") {
        Some(serde_json::Value::String(text)) => text,
        Some(other) => return other.clone(),
        None => return serde_json::Value::Null,
    };
    serde_json::from_str(raw).unwrap_or_else(|_| serde_json::Value::String(raw.clone()))
}

fn stable(import: Uuid, kind: &str, source: &str) -> Uuid {
    let digest = Sha256::digest(format!("{import}:{kind}:{source}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

fn group_id(value: &str, used: &mut HashSet<String>) -> String {
    let mut id: String = value
        .chars()
        .filter(|value| value.is_ascii_alphanumeric() || *value == '-')
        .take(64)
        .collect();
    if id.is_empty() {
        id = "group".into();
    }
    let base = id.clone();
    let mut number = 1;
    while !used.insert(id.clone()) {
        id = format!("{base}-{number}");
        number += 1;
    }
    id
}

fn match_people(
    tx: &mut Transaction<'_>,
    manifest: &serde_json::Value,
) -> Result<HashMap<String, Uuid>, ItemImportError> {
    let mut identities = HashMap::new();
    if array(manifest, "people").is_empty()
        || !tx
            .query_one("SELECT to_regclass('monday_people') IS NOT NULL", &[])?
            .get::<_, bool>(0)
    {
        return Ok(identities);
    }
    for person in array(manifest, "people") {
        let source = text(person, "id");
        let name = text(person, "name").trim().to_string();
        let email = text(person, "email").trim().to_string();
        if source.is_empty() || !source.bytes().all(|b| b.is_ascii_digit()) || name.is_empty() {
            continue;
        }
        if let Some(row) = tx.query_opt(
            "SELECT account_id FROM monday_people WHERE source_id=$1",
            &[&source],
        )? {
            identities.insert(source, row.get(0));
            continue;
        }
        let existing = tx.query_opt(
            "SELECT id FROM accounts WHERE (email<>'' AND lower(email)=lower($1)) OR username=$2
            ORDER BY (email<>'' AND lower(email)=lower($1)) DESC LIMIT 1 FOR SHARE",
            &[&email, &name],
        )?;
        let account = if let Some(row) = existing {
            row.get(0)
        } else {
            let account = stable(Uuid::nil(), "monday-person", &source);
            if tx.execute("INSERT INTO accounts(id,username,email,active,role) VALUES($1,$2,$3,false,'member') ON CONFLICT DO NOTHING",&[&account,&name,&email])?==0{
                return Err(rejected("A directory identity conflicts with a referenced Monday person. Review the matching name or email before retrying."));
            }
            account
        };
        tx.execute(
            "INSERT INTO monday_people(source_id,account_id) VALUES($1,$2)",
            &[&source, &account],
        )?;
        identities.insert(source, account);
    }
    Ok(identities)
}

fn save_status_labels(
    tx: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    source: &serde_json::Value,
) -> Result<HashMap<String, String>, ItemImportError> {
    let settings = text(source, "settings");
    let parsed: serde_json::Value =
        serde_json::from_str(&settings).unwrap_or(serde_json::Value::Null);
    let mut colors = HashMap::new();
    let mut labels = parsed["labels"].as_object().cloned().unwrap_or_default();
    for entry in array(&parsed, "labels") {
        let index = text(entry, "index");
        if !index.is_empty() {
            colors.insert(index.clone(), text(entry, "hex"));
            labels.insert(index, entry["label"].clone());
        }
    }
    let mut by_text = HashMap::new();
    for (key, label) in labels {
        let name = label.as_str().unwrap_or(&key).trim();
        if name.is_empty() {
            continue;
        }
        let accepted = match name {
            "Done" => Some(("done", "#00c875")),
            "Working on it" => Some(("working", "#fdab3d")),
            "Stuck" => Some(("stuck", "#e2445c")),
            _ => None,
        };
        let (accepted_key, color) = match accepted {
            Some(value) => (value.0.to_owned(), value.1),
            None => {
                let id = stable(Uuid::nil(), "label", &format!("{column}:{key}"));
                (format!("l-{id}"), "#579bfc")
            }
        };
        let color = colors
            .get(&key)
            .map(String::as_str)
            .filter(|s| {
                s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
            })
            .unwrap_or(color);
        crate::columns::save_status_label(
            tx,
            board,
            column,
            &accepted_key,
            Some(name),
            Some(color),
        )
        .map_err(|error| match error {
            crate::columns::Error::Store(error) => ItemImportError::Database(error),
            _ => rejected("A source status label could not be recreated."),
        })?;
        tx.execute(
            "UPDATE status_labels SET monday_source_index=$3 WHERE column_id=$1 AND key=$2",
            &[&column, &accepted_key, &key],
        )?;
        by_text.insert(name.to_owned(), accepted_key);
    }
    Ok(by_text)
}

fn cell_value(
    kind: Kind,
    value: &serde_json::Value,
    source: &serde_json::Value,
    status_keys: &HashMap<String, String>,
) -> Option<CellValue> {
    let _ = value;
    let parsed = parse_cell(source);
    let display = text(source, "text");
    let value_text = match &parsed {
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Null => display.clone(),
        other => other.to_string(),
    };
    match kind {
        Kind::Text | Kind::People | Kind::Connect => {
            if kind == Kind::People {
                let names = array(&parsed, "persons_and_teams")
                    .iter()
                    .map(|value| text(value, "id"))
                    .collect::<Vec<_>>();
                let names = if names.is_empty() {
                    display.clone()
                } else {
                    names.join(", ")
                };
                return (!names.is_empty()).then_some(CellValue::Text(Some(names)));
            }
            let text = if display.is_empty() {
                value_text.clone()
            } else {
                display.clone()
            };
            (!text.is_empty()).then_some(CellValue::Text(Some(text)))
        }
        Kind::LongText => {
            let text = if display.is_empty() {
                value_text
            } else {
                display
            };
            (!text.is_empty()).then_some(CellValue::LongText(Some(text)))
        }
        Kind::Status => {
            let label = if !display.is_empty() {
                display
            } else {
                parsed
                    .get("label")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_owned()
            };
            if label.is_empty() {
                return None;
            }
            let key = status_keys
                .get(&label)
                .cloned()
                .or_else(|| match label.as_str() {
                    "Done" => Some("done".into()),
                    "Working on it" => Some("working".into()),
                    "Stuck" => Some("stuck".into()),
                    _ => None,
                })?;
            Some(CellValue::Status(Some(key)))
        }
        Kind::Number => {
            let number = parsed
                .get("number")
                .map(|value| value.to_string())
                .or_else(|| {
                    parsed
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| (!display.is_empty()).then_some(display))
                })
                .filter(|value| !value.is_empty() && *value != "null");
            number.map(|number| CellValue::Number(Some(number)))
        }
        Kind::Checkbox => {
            let checked = parsed
                .get("checked")
                .and_then(|value| value.as_bool())
                .or_else(|| match display.as_str() {
                    "v" | "true" | "1" => Some(true),
                    "false" | "0" | "" => Some(false),
                    _ => None,
                })?;
            (checked || display == "v").then_some(CellValue::Checkbox(Some(checked)))
        }
        Kind::Date => {
            let date = parsed
                .get("date")
                .and_then(|value| value.as_str())
                .map(str::to_owned)
                .or_else(|| (display.len() >= 10).then(|| display[..10].to_owned()))?;
            if date.len() < 10 {
                return None;
            }
            Some(CellValue::Date(Some(DateValue::new(
                date[..10].to_owned(),
                parsed
                    .get("time")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned),
            ))))
        }
        Kind::Link => {
            let (url, label) = if let Some(value) = parsed.as_object() {
                (
                    text(&serde_json::Value::Object(value.clone()), "url"),
                    Some(text(&serde_json::Value::Object(value.clone()), "text")),
                )
            } else if let Some(value) = parsed.as_str() {
                (value.to_owned(), None)
            } else {
                (display, None)
            };
            (!url.is_empty()).then_some(CellValue::Link(Some(LinkValue::new(
                url,
                label.filter(|label| !label.is_empty()),
            ))))
        }
        Kind::Email => {
            let address = if display.is_empty() {
                value_text
            } else {
                display
            };
            (!address.is_empty()).then_some(CellValue::Email(Some(EmailValue::new(address, None))))
        }
        Kind::Phone => {
            let number = parsed
                .get("phone")
                .and_then(|value| value.as_str())
                .map(str::to_owned)
                .unwrap_or(display);
            (!number.is_empty()).then_some(CellValue::Phone(Some(PhoneValue::new(number, None))))
        }
        Kind::Hour => (!value_text.is_empty()).then_some(CellValue::Hour(Some(value_text))),
        Kind::Country => {
            let code = parsed
                .get("countryCode")
                .and_then(|value| value.as_str())
                .unwrap_or(&display)
                .to_owned();
            (!code.is_empty()).then_some(CellValue::Country(Some(CountryValue::new(
                code.clone(),
                code,
            ))))
        }
        Kind::Week => {
            let week = if display.is_empty() {
                value_text
            } else {
                display
            };
            (!week.is_empty()).then_some(CellValue::Week(Some(week)))
        }
        Kind::Location => {
            let address = parsed
                .get("address")
                .and_then(|value| value.as_str())
                .unwrap_or(&display)
                .to_owned();
            (!address.is_empty()).then_some(CellValue::Location(Some(LocationValue::new(
                address,
                parsed
                    .get("lat")
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                parsed
                    .get("lng")
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            ))))
        }
        Kind::Timeline => {
            let start = parsed
                .get("from")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_owned();
            let end = parsed
                .get("to")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_owned();
            (!start.is_empty() && !end.is_empty())
                .then_some(CellValue::Timeline(Some(TimelineValue::new(start, end))))
        }
        Kind::Tags => {
            let tags = parsed
                .get("tags")
                .and_then(|value| value.as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            (!tags.is_empty()).then_some(CellValue::Tags(Some(TagsValue::new(tags))))
        }
        Kind::Files => None,
    }
}

/// Publish the captured snapshot into a new board in the caller's transaction./// Groups, columns and items keep the source order; unsupported column types are
/// preserved as text and reported in the import warnings by the caller.
pub fn apply_snapshot(
    tx: &mut Transaction<'_>,
    import: Uuid,
    actor: Uuid,
    archive: &SnapshotArchive,
) -> Result<SnapshotReceipt, ItemImportError> {
    let manifest = &archive.manifest;
    let board_json = manifest
        .get("board")
        .ok_or_else(|| rejected("The snapshot has no board definition."))?;
    let source_id = text(manifest, "sourceBoardId");
    if text(board_json, "id") != source_id || source_id.is_empty() {
        return Err(rejected(
            "The snapshot board identity differs from its source identity.",
        ));
    }
    let name = text(board_json, "name");
    if name.trim().is_empty() {
        return Err(rejected("The source board has no name."));
    }
    let sync=tx.query_opt("SELECT sync_board_id FROM board_item_imports WHERE id=$1 AND sync_board_id IS NOT NULL",&[&import])?.map(|r|r.get::<_,Uuid>(0));
    let import = if let Some(target) = sync {
        tx.query_one("SELECT id FROM boards WHERE id=$1 FOR UPDATE", &[&target])?;
        tx.query_opt("SELECT original.id FROM board_item_imports original JOIN board_item_imports current_run
          ON current_run.id=$1 AND current_run.source_board_url=original.source_board_url
          WHERE original.board_id=$2 AND original.source_board_id=$3 AND original.state=5 AND original.sync_board_id IS NULL
          AND NOT EXISTS(SELECT FROM board_item_imports newer WHERE newer.sync_board_id=$2 AND newer.state=5 AND newer.created_at>current_run.created_at)
          ORDER BY original.created_at LIMIT 1",&[&import,&target,&source_id])?.ok_or_else(||rejected("The source differs or a newer sync was already applied."))?.get(0)
    } else {
        import
    };
    let board = BoardId::new(stable(import, "board", &source_id))
        .ok_or_else(|| rejected("Could not allocate the imported board identity."))?;
    if let Some(target) = sync {
        if board.as_uuid() != target {
            return Err(rejected("The target does not match this source."));
        }
    } else {
        if tx
            .query_opt("SELECT 1 FROM boards WHERE id=$1", &[&board.as_uuid()])?
            .is_some()
        {
            return Err(ItemImportError::Conflict(
                "This snapshot was already published to a board.".into(),
            ));
        }
        tx.execute(
            "INSERT INTO boards(id,revision) VALUES($1,1)",
            &[&board.as_uuid()],
        )?;
        if !array(board_json, "columns")
            .iter()
            .any(|c| monday_kind(&text(c, "type")) == Kind::Status)
        {
            tx.execute(
                "INSERT INTO board_columns(board_id) VALUES($1)",
                &[&board.as_uuid()],
            )?;
        }
    }
    let identities = match_people(tx, manifest)?;
    let mut used_groups = HashSet::new();
    let mut groups = Vec::new();
    for (position, group) in array(board_json, "groups").iter().enumerate() {
        let source = text(group, "id");
        if sync.is_some() {
            if let Some(r)=tx.query_opt("SELECT id FROM board_groups WHERE board_id=$1 AND monday_source_key=$2 AND active AND NOT deleted",&[&board.as_uuid(),&source])?{
                groups.push((source,r.get::<_,String>(0)));
            }
            continue;
        }
        let id = group_id(&source, &mut used_groups);
        let title = text(group, "title");
        let colour = text(group, "color");
        tx.execute(
            "INSERT INTO board_groups(board_id,id,name,position,active,colour,deleted,monday_source_key)
             VALUES($1,$2,$3,$4,true,$5,false,$6)",
            &[
                &board.as_uuid(),
                &id,
                &(if title.is_empty() {
                    format!("Group {}", position + 1)
                } else {
                    title
                }),
                &(position as i64),
                &(if colour.starts_with('#') {
                    colour
                } else {
                    "#579bfc".into()
                }),
                &source,
            ],
        )?;
        groups.push((source, id));
    }
    if groups.is_empty() {
        if sync.is_some() {
            return Err(rejected(
                "No active source groups are available on this board.",
            ));
        }
        tx.execute(
            "INSERT INTO board_groups(board_id,id,name,position,active,colour,deleted)
             VALUES($1,'main','Items',0,true,'#579bfc',false)",
            &[&board.as_uuid()],
        )?;
    }
    let default_group = groups
        .first()
        .map(|(_, id)| id.clone())
        .unwrap_or_else(|| "main".into());
    let group_map: HashMap<_, _> = groups.into_iter().collect();

    let mut columns = Vec::new();
    let mut position = 0i64;
    for source in array(board_json, "columns") {
        let source_id = text(source, "id");
        let title = text(source, "title");
        if source_id.is_empty()
            || title.trim().is_empty()
            || matches!(text(source, "type").as_str(), "name" | "subtasks")
        {
            continue;
        }
        let kind = monday_kind(&text(source, "type"));
        if sync.is_some() {
            let Some(r)=tx.query_opt("SELECT id FROM board_columns WHERE board_id=$1 AND monday_source_key=$2 AND state=0 AND kind=$3",&[&board.as_uuid(),&source_id,&column_kind(kind).as_str()])? else {continue};
            let id: Uuid = r.get(0);
            let keys = tx
                .query(
                    "SELECT label,key FROM status_labels WHERE column_id=$1 AND state=0",
                    &[&id],
                )?
                .iter()
                .map(|r| (r.get::<_, String>(0), r.get::<_, String>(1)))
                .collect::<HashMap<_, _>>();
            columns.push((source_id, id, kind, keys));
            continue;
        }
        let id = stable(import, "column", &source_id);
        // The import owns a brand-new board, so it writes the definition
        // directly. Cell values still go through the typed `save_cell` rules.
        tx.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position,width,is_imported_connection,monday_source_key)
             VALUES($1,$2,$3,$4,$5,180,$6,$7)",
            &[
                &board.as_uuid(),
                &id,
                &title.chars().take(160).collect::<String>(),
                &column_kind(kind).as_str(),
                &position,
                &(kind==Kind::Connect),
                &source_id,
            ],
        )?;
        if kind == Kind::Connect {
            let mut settings = source["settings"].clone();
            if let Some(raw) = settings.as_str() {
                settings = serde_json::from_str(raw).unwrap_or_default()
            }
            let mut targets = array(&settings, "boardIds")
                .iter()
                .chain([&settings["boardId"]])
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                })
                .filter(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
                .collect::<Vec<_>>();
            if text(source, "type") == "dependency" {
                targets.push(text(board_json, "id"))
            }
            targets.sort();
            targets.dedup();
            tx.execute("INSERT INTO imported_relationship_columns(board_id,column_id,target_source_board_ids) VALUES($1,$2,$3)",&[&board.as_uuid(),&id,&targets])?;
        }
        let status_keys = if kind == Kind::Status {
            save_status_labels(tx, board, id, source)?
        } else {
            HashMap::new()
        };
        columns.push((source_id, id, kind, status_keys));
        position += 1;
    }
    let column_map: HashMap<_, _> = columns
        .iter()
        .map(|(source, id, kind, keys)| (source.clone(), (*id, *kind, keys.clone())))
        .collect();

    let mut items = Vec::new();
    let mut positions: HashMap<String, i64> = HashMap::new();
    let mut preserved = HashSet::new();
    let mut refreshed = HashSet::new();
    if sync.is_some() {
        for row in tx.query(
            "SELECT group_id,max(position)+1 FROM board_items WHERE board_id=$1 GROUP BY group_id",
            &[&board.as_uuid()],
        )? {
            positions.insert(row.get(0), row.get(1));
        }
    }
    for source in array(manifest, "items") {
        let source_id = text(source, "id");
        if source_id.is_empty() {
            continue;
        }
        let parent = source
            .get("parent_item")
            .map(|value| text(value, "id"))
            .unwrap_or_default();
        let group_source = source
            .get("group")
            .map(|value| text(value, "id"))
            .unwrap_or_default();
        let group = group_map
            .get(&group_source)
            .cloned()
            .unwrap_or_else(|| default_group.clone());
        let id = stable(import, "item", &source_id);
        if sync.is_some() {
            if let Some(row)=tx.query_opt("SELECT i.state,i.revision,coalesce(s.revision,1),i.title FROM board_items i LEFT JOIN monday_synced_items s ON i.id=s.item_id WHERE i.id=$1 AND i.board_id=$2 AND i.source_id=$3 FOR UPDATE OF i",&[&id,&board.as_uuid(),&source_id])?{
                if row.get::<_,i32>(0)!=0 {continue}
                if row.get::<_,i64>(1)!=row.get::<_,i64>(2) || matches!(text(source,"state").as_str(),"archived"|"deleted"){
                    preserved.insert(id);
                }else{
                    refreshed.insert(id);
                    let title=text(source,"name").chars().take(255).collect::<String>();
                    if !title.trim().is_empty() {
                        tx.execute("UPDATE board_items SET title=$2,revision=revision+1 WHERE id=$1",&[&id,&title])?;
                    }
                }
                items.push((source_id,ItemId::new(id).unwrap(),source));
                continue
            }
            if matches!(text(source, "state").as_str(), "archived" | "deleted")
                || !group_map.contains_key(&group_source)
            {
                continue;
            }
        }
        let position = positions.entry(group.clone()).or_insert(0);
        let parent_id = if parent.is_empty() {
            None
        } else {
            Some(stable(import, "item", &parent))
        };
        tx.execute(
            "INSERT INTO board_items(id,board_id,group_id,creation_group_id,created_by,title,
                creation_title,position,parent_item_id,state,source_id)
             VALUES($1,$2,$3,$3,$4,$5,$5,$6,$7,0,$8)",
            &[
                &id,
                &board.as_uuid(),
                &group,
                identities
                    .get(&text(source, "creator_id"))
                    .unwrap_or(&actor),
                &text(source, "name").chars().take(255).collect::<String>(),
                position,
                &parent_id,
                &source_id,
            ],
        )?;
        *position += 1;
        items.push((
            source_id,
            ItemId::new(id).ok_or_else(|| rejected("Invalid item identity."))?,
            source,
        ));
    }

    let mut receipt = SnapshotReceipt {
        board_id: board.as_uuid(),
        groups: group_map.len().max(1) as u32,
        columns: columns.len() as u32,
        items: (items.len() - refreshed.len() - preserved.len()) as u32,
        refreshed: refreshed.len() as u32,
        preserved: preserved.len() as u32,
        ..SnapshotReceipt::default()
    };
    let mut initial_cells = Vec::new();
    for (_, item, source) in &items {
        if preserved.contains(&item.as_uuid()) {
            continue;
        }
        for value in array(source, "column_values") {
            let column_source = text(value, "id");
            let Some((column, kind, keys)) = column_map.get(&column_source) else {
                continue;
            };
            if *kind == Kind::Connect {
                let parsed = parse_cell(value);
                for linked in array(&parsed, "linkedPulseIds")
                    .iter()
                    .chain(array(value, "linked_item_ids"))
                {
                    let target = if linked.is_object() {
                        text(linked, "linkedPulseId")
                    } else {
                        linked
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| linked.to_string())
                    };
                    if target.is_empty() || !target.bytes().all(|c| c.is_ascii_digit()) {
                        continue;
                    }
                    let edge = stable(
                        import,
                        "relationship",
                        &format!("{}:{column}:{target}", item.as_uuid()),
                    );
                    tx.execute("INSERT INTO imported_relationship_edges(id,column_id,source_board_id,source_item_id,target_source_item_id)
                        VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&edge,column,&board.as_uuid(),&item.as_uuid(),&target])?;
                }
            }
            let mapped = if *kind == Kind::People {
                let parsed = parse_cell(value);
                let mut people = array(&parsed, "personsAndTeams")
                    .iter()
                    .filter(|person| text(person, "kind") == "person")
                    .filter_map(|person| identities.get(&text(person, "id")).map(Uuid::to_string))
                    .collect::<Vec<_>>();
                people.sort();
                people.dedup();
                (!people.is_empty())
                    .then(|| CellValue::People(Some(store::PeopleValue::new(people))))
            } else {
                cell_value(*kind, value, value, keys)
            };
            if let Some(value) = mapped {
                // These are the initial field values of unpublished rows. Keep their
                // original revision and avoid replaying tens of thousands of edits.
                let initial = match &value {
                    CellValue::Status(Some(key)) if keys.values().any(|v| v == key) => {
                        Some(serde_json::json!({"kind":"status","value":key}))
                    }
                    CellValue::People(Some(people)) => {
                        Some(serde_json::json!({"kind":"people","people":people.people()}))
                    }
                    CellValue::Checkbox(Some(checked)) => {
                        Some(serde_json::json!({"kind":"checkbox","checked_value":checked}))
                    }
                    CellValue::Date(Some(date))
                        if date.time.is_none() && store::columns::valid_date(&date.date) =>
                    {
                        Some(serde_json::json!({"kind":"date","date_value":date.date}))
                    }
                    _ => None,
                };
                if let Some(mut row) = initial {
                    row["item_id"] = serde_json::json!(item.as_uuid());
                    row["column_id"] = serde_json::json!(column);
                    initial_cells.push(row);
                    continue;
                }
                let revision: i64 = tx
                    .query_one(
                        "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
                        &[&board.as_uuid(), &item.as_uuid()],
                    )?
                    .get(0);
                store::columns::save_cell(tx, board, *column, *item, revision, value).map_err(
                    |error| match error {
                        ColumnError::Database(error) => ItemImportError::Database(error),
                        _ => rejected("A captured cell could not be recreated."),
                    },
                )?;
            }
        }
    }

    for batch in initial_cells.chunks(1000) {
        let data =
            serde_json::to_string(batch).map_err(|_| rejected("Could not read source cells."))?;
        tx.execute("WITH inserted AS (
            INSERT INTO item_cells(board_id,column_id,item_id,kind,value,people,checked_value,date_value,revision)
            SELECT $1,c.column_id,c.item_id,c.kind,c.value,c.people,c.checked_value,c.date_value,i.revision
            FROM jsonb_to_recordset($2::text::jsonb) AS c(column_id uuid,item_id uuid,kind text,value text,people text[],checked_value bool,date_value date)
            JOIN board_items i ON i.board_id=$1 AND i.id=c.item_id
            ON CONFLICT(column_id,item_id) DO UPDATE SET value=EXCLUDED.value,people=EXCLUDED.people,
                date_value=EXCLUDED.date_value,checked_value=EXCLUDED.checked_value,revision=EXCLUDED.revision
                WHERE item_cells.kind=EXCLUDED.kind AND (item_cells.value,item_cells.people,item_cells.date_value,item_cells.checked_value)
                 IS DISTINCT FROM (EXCLUDED.value,EXCLUDED.people,EXCLUDED.date_value,EXCLUDED.checked_value)
            RETURNING board_id,item_id,column_id,revision)
            INSERT INTO item_field_revisions(board_id,item_id,field,revision)
            SELECT board_id,item_id,'cell:'||column_id::text,revision FROM inserted
            ON CONFLICT(item_id,field) DO UPDATE SET revision=EXCLUDED.revision",&[&board.as_uuid(),&data])?;
    }
    drop(initial_cells);
    // Keep the source IDs immutable. A source author must never inherit the
    // importing Admin's privileges or become a local sign-in by name matching.
    let item_ids: HashMap<_, _> = items
        .iter()
        .map(|(key, id, _)| (key.as_str(), id.as_uuid()))
        .collect();
    let mut posts = Vec::new();
    let mut post_files = Vec::new();
    for update in array(manifest, "boardUpdates") {
        let Some(item) = item_ids.get(text(update, "item_id").as_str()) else {
            continue;
        };
        let root = text(update, "id");
        if root.is_empty() {
            continue;
        }
        for (parent, post) in std::iter::once((None, update)).chain(
            array(update, "replies")
                .iter()
                .map(|r| (Some(stable(import, "post", &root)), r)),
        ) {
            let key = text(post, "id");
            if key.is_empty() {
                continue;
            }
            let mut body = text(post, "text_body");
            if body.trim().is_empty() {
                body = array(post, "assets")
                    .iter()
                    .map(|file| text(file, "name"))
                    .collect::<Vec<_>>()
                    .join(", ");
                if body.trim().is_empty() {
                    body = "Update".into()
                }
            }
            for file in array(post, "assets") {
                post_files.push((item, stable(import, "post", &key), file));
            }
            posts.push(serde_json::json!({
                "id":stable(import,"post",&key),"item_id":item,"parent_id":parent,
                "author_id":identities.get(&text(post,"creator_id")).copied().unwrap_or_else(||stable(import,"author",&text(post,"creator_id"))),
                "body":body.chars().take(100000).collect::<String>(),"source_id":key,
                "created_at":post["created_at"],"updated_at":post["updated_at"]
            }));
        }
    }
    for batch in posts.chunks(500) {
        let data = serde_json::to_string(batch)
            .map_err(|_| rejected("Unable to read source conversations."))?;
        receipt.posts+=tx.execute(
            "INSERT INTO item_updates(id,board_id,item_id,parent_id,author_id,body,source_id,created_at,updated_at)
             SELECT id,$1,item_id,parent_id,author_id,body,source_id,COALESCE(created_at,now()),COALESCE(updated_at,created_at,now())
             FROM jsonb_to_recordset($2::text::jsonb) AS p(id uuid,item_id uuid,parent_id uuid,author_id uuid,body text,source_id text,created_at timestamptz,updated_at timestamptz)
             ON CONFLICT (id) DO NOTHING",&[&board.as_uuid(),&data])? as u32;
    }

    // Stable file IDs belong to the original import. Replaying a capture must
    // not inflate and transmit gigabytes of originals already on the board.
    let mut existing_files = HashSet::new();
    if sync.is_some() {
        for row in tx.query("SELECT id FROM column_files WHERE board_id=$1", &[&board.as_uuid()])? {
            existing_files.insert(row.get::<_,Uuid>(0));
        }
    }
    for (item, post, asset) in post_files {
        let id = text(asset, "id");
        let file = stable(import, "attachment", &format!("{post}:{id}"));
        if existing_files.contains(&file) { continue; }
        let Some(content) = archive.original(&id)? else {
            continue;
        };
        if content.is_empty() || content.len() > super::files::MAXIMUM_BYTES {
            continue;
        }
        let name = text(asset, "name").chars().take(240).collect::<String>();
        receipt.files+=tx.execute("INSERT INTO column_files(id,board_id,item_id,post_id,owner_id,name,size,content_type,content,created_at)
            SELECT $1,$2,$3,$4,author_id,$5,$6,$7,$8,created_at FROM item_updates WHERE id=$4 ON CONFLICT(id) DO NOTHING",
            &[&file,&board.as_uuid(),item,&post,&name,&(content.len() as i64),&super::files::content_type(&content),&content])? as u32;
    }
    // Preserve original files in a Files column when the capture downloaded them.
    for (_, item, source) in &items {
        let file_column = column_map
            .iter()
            .find(|(_, (_, kind, _))| *kind == Kind::Files)
            .map(|(_, (id, _, _))| *id);
        let Some(column) = file_column else { continue };
        for asset in array(source, "assets") {
            let id = text(asset, "id");
            let file = stable(import, "file", &format!("{}:{id}", text(source, "id")));
            if existing_files.contains(&file) { continue; }
            let Some(content) = archive.original(&id)? else {
                continue;
            };
            let name = text(asset, "name");
            if content.is_empty() || content.len() > super::files::MAXIMUM_BYTES || name.is_empty()
            {
                continue;
            }
            receipt.files += tx.execute(
                "INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,
                    owner_id,name,content,content_type,size,created_at)
                 VALUES($1,$2,$3,$4,$4,$5,$6,$7,'application/octet-stream',$8,clock_timestamp())
                 ON CONFLICT(id) DO NOTHING",
                &[
                    &file,
                    &board.as_uuid(),
                    &item.as_uuid(),
                    &column,
                    &actor,
                    &name.chars().take(240).collect::<String>(),
                    &content,
                    &(content.len() as i64),
                ],
            )? as u32;
        }
    }

    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    let tracked = items
        .iter()
        .map(|(_, id, _)| id.as_uuid())
        .filter(|id| !preserved.contains(id))
        .collect::<Vec<_>>();
    tx.execute("INSERT INTO monday_synced_items(item_id,revision) SELECT id,revision FROM board_items WHERE board_id=$1 AND id=ANY($2) ON CONFLICT(item_id) DO UPDATE SET revision=EXCLUDED.revision",&[&board.as_uuid(),&tracked])?;
    Ok(receipt)
}

pub fn view_identity(import: Uuid, key: &str) -> Uuid {
    stable(import, "view", key)
}

/// Restore supported source definitions on an already published snapshot without
/// replaying the item import or replacing edits to an existing saved view.
pub fn rebuild_configuration(
    tx: &mut Transaction<'_>,
    import: Uuid,
    board: BoardId,
    actor: Uuid,
    source: &serde_json::Value,
    selected: Option<(&str, &str)>,
) -> Result<(), ItemImportError> {
    use crate::views::{
        self, ViewFilter, ViewFilterOperator, ViewRelativeDate, ViewSettings, ViewSort,
        ViewSortDirection, VisualViewDraft,
    };
    let board_id = board.as_uuid();
    let columns:HashMap<String,Uuid>=tx.query("SELECT monday_source_key,id FROM board_columns WHERE board_id=$1 AND monday_source_key IS NOT NULL AND state=0",&[&board_id])?.into_iter().map(|r|(r.get(0),r.get(1))).collect();
    if selected.is_none() {
        for col in array(source, "columns") {
            if text(col, "type") != "formula" {
                continue;
            }
            let Some(id) = columns.get(&text(col, "id")) else {
                continue;
            };
            let formula = text(&col["settings"], "formula");
            let Some(key) = formula
                .trim()
                .strip_prefix("FORMAT_DATE({")
                .and_then(|s| s.strip_suffix("}, \"YYYY-MM-DD\")"))
            else {
                continue;
            };
            let Some(date) = columns.get(key) else {
                continue;
            };
            let expression = format!("FORMAT_DATE({{{date}}}, \"YYYY-MM-DD\")");
            if tx.query_opt("SELECT FROM board_columns WHERE id=$1 AND board_id=$2 AND kind='date' AND state=0",&[date,&board_id])?.is_none(){continue}
            if tx.execute("UPDATE board_columns SET kind='formula',formula_expression=$2,revision=revision+1 WHERE id=$1 AND board_id=$3 AND kind='text' AND revision=1 AND NOT EXISTS(SELECT FROM item_cells WHERE column_id=$1)",&[id,&expression,&board_id])?>0{
                tx.execute("UPDATE boards SET revision=revision+1 WHERE id=$1",&[&board_id])?;
            }
        }
    }
    let mut found = false;
    for view in array(source, "views") {
        let key = text(view, "id");
        let kind = if let Some((wanted, kind)) = selected {
            if wanted != key {
                continue;
            }
            kind
        } else {
            match text(view, "type").as_str() {
                "TableBoardView" | "table" => "table",
                "KanbanBoardView" => "kanban",
                _ if !array(&view["settings"], "chart_widgets").is_empty() => "charts",
                _ => continue,
            }
        };
        found = true;
        let id = view_identity(import, &key);
        let name = text(view, "name");
        if tx
            .query_opt(
                "SELECT FROM saved_views WHERE board_id=$1 AND id=$2 AND NOT deleted",
                &[&board_id, &id],
            )?
            .is_some()
        {
            reconcile_preset(tx, board_id, id, &name, kind)?;
            continue;
        }
        let mut settings = ViewSettings::default();
        if kind == "charts" && !array(&view["settings"], "chart_widgets").is_empty() {
            settings.chart_widgets =
                serde_json::from_value(view["settings"]["chart_widgets"].clone())
                    .map_err(|_| rejected("Invalid dashboard widget configuration."))?;
        }
        for k in array(&view["settings"]["columns"], "column_order") {
            if let Some(uuid) = k.as_str().and_then(|s| columns.get(s)) {
                let value = uuid.to_string();
                if !settings.column_order.contains(&value) {
                    settings.column_order.push(value)
                }
            }
        }
        for group in array(&view["filter"], "groups") {
            for rule in array(group, "rules") {
                let Some(column) = columns.get(&text(rule, "column_id")) else {
                    continue;
                };
                let mut filter = ViewFilter::new(column.to_string(), ViewFilterOperator::Equals);
                let values = array(rule, "compare_value");
                match (
                    text(rule, "operator").as_str(),
                    values.first().and_then(|v| v.as_str()),
                ) {
                    ("ANY_OF", Some("assigned_to_me")) => {
                        filter.current_user = true;
                        filter.operator = ViewFilterOperator::Contains
                    }
                    ("LOWER_THAN_OR_EQUAL", Some("TODAY")) => {
                        filter.operator = ViewFilterOperator::OnOrBefore;
                        filter.relative_date = Some(ViewRelativeDate::Today)
                    }
                    _ => {
                        return Err(rejected(
                            "A source filter needs a supported comparison before this view can be rebuilt.",
                        ));
                    }
                }
                settings.filters.push(filter);
            }
        }
        for sort in array(view, "sort") {
            if let Some(column) = columns.get(&text(sort, "column_id")) {
                let mut order = ViewSort::new(column.to_string());
                if text(sort, "direction") == "DESC" {
                    order.direction = ViewSortDirection::Desc
                }
                settings.sorts.push(order)
            }
        }
        views::save_board_view(
            tx,
            board,
            actor,
            true,
            VisualViewDraft {
                id,
                name: text(view, "name"),
                kind: kind.into(),
                expected_revision: 0,
                settings,
            },
        )
        .map_err(|error| match error {
            views::ViewError::Database(e) => ItemImportError::Database(e),
            other => rejected(&format!(
                "The source view cannot be reconstructed: {other:?}"
            )),
        })?;
        reconcile_preset(tx, board_id, id, &name, kind)?;
    }
    if selected.is_some() && !found {
        return Err(ItemImportError::Missing);
    }
    Ok(())
}

// A board matching the legacy layout may already have factory tabs. Preserve
// personal tabs, edited definitions and each viewer's choice and order.
fn reconcile_preset(
    tx: &mut Transaction<'_>,
    board: Uuid,
    id: Uuid,
    name: &str,
    kind: &str,
) -> Result<(), ItemImportError> {
    let Some(row) = tx.query_opt(
        "UPDATE saved_views p SET deleted=true,revision=p.revision+1
         WHERE p.board_id=$1 AND p.name=$2 AND p.kind=$3 AND p.is_preset AND NOT p.is_main
         AND p.revision=1 AND NOT p.deleted AND p.id<>$4
         AND EXISTS(SELECT FROM saved_views v WHERE v.id=$4 AND v.board_id=p.board_id
           AND v.shared AND NOT v.deleted AND v.name=p.name AND v.kind=p.kind AND v.revision=1)
         RETURNING p.id,p.position",
        &[&board, &name, &kind, &id],
    )?
    else {
        return Ok(());
    };
    let old: Uuid = row.get(0);
    tx.execute(
        "UPDATE saved_views SET position=$2 WHERE id=$1",
        &[&id, &row.get::<_, i64>(1)],
    )?;
    tx.execute("UPDATE view_selections SET view_id=CASE WHEN view_id=$2 THEN $3 ELSE view_id END,
        view_order=CASE WHEN $3=ANY(view_order) THEN array_remove(view_order,$2) ELSE array_replace(view_order,$2,$3) END,
        revision=revision+1 WHERE board_id=$1 AND (view_id=$2 OR $2=ANY(view_order))", &[&board,&old,&id])?;
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board],
    )?;
    Ok(())
}

pub fn resolve_connections(
    tx: &mut Transaction<'_>,
    source: Uuid,
    target: Uuid,
    selected: Option<(Uuid, i64, bool)>,
) -> Result<(i32, i32, i32, i32), ItemImportError> {
    tx.query(
        "SELECT id FROM boards WHERE id IN ($1,$2) ORDER BY id FOR UPDATE",
        &[&source, &target],
    )?;
    let schema:String=tx.query_opt("SELECT source_board_id FROM board_item_imports WHERE board_id=$1 AND format=1 AND state=5 AND source_board_id IS NOT NULL ORDER BY created_at DESC LIMIT 1",&[&target])?.ok_or(ItemImportError::Missing)?.get(0);
    let wanted = selected.map(|s| s.0);
    let columns=tx.query("SELECT c.id,c.revision,c.kind,c.connected_board_ids FROM imported_relationship_columns r
        JOIN board_columns c ON c.id=r.column_id WHERE r.board_id=$1 AND $2=ANY(r.target_source_board_ids)
        AND c.state=0 AND ($3::uuid IS NULL OR c.id=$3) ORDER BY c.id FOR UPDATE OF c",&[&source,&schema,&wanted])?;
    if columns.is_empty() {
        return Err(rejected("Choose an exact captured target board."));
    }
    let mut restored = 0;
    let mut preserved = 0;
    let mut linked = 0;
    let mut unresolved = 0;
    for row in columns {
        let col: Uuid = row.get(0);
        if selected.is_some_and(|(_, rev, _)| rev != row.get::<_, i64>(1)) {
            return Err(ItemImportError::Conflict(
                "Review the changed column.".into(),
            ));
        }
        let mut targets: Vec<Uuid> = row.get(3);
        if !matches!(row.get::<_, &str>(2), "text" | "connect_boards") {
            return Err(rejected(
                "The imported column was converted to a different type.",
            ));
        }
        if !targets.contains(&target) {
            if targets.len() >= 50 {
                return Err(rejected("Too many connected boards."));
            }
            targets.push(target);
            tx.execute("UPDATE board_columns SET kind='connect_boards',connected_board_ids=$2,revision=revision+1 WHERE id=$1",&[&col,&targets])?;
        }
        tx.execute("WITH matches AS (SELECT e.id,array_agg(t.id ORDER BY t.id) FILTER (WHERE t.id IS NOT NULL) AS ids
            FROM imported_relationship_edges e LEFT JOIN board_items t ON t.board_id=$2 AND t.source_id=e.target_source_item_id AND t.state=0
            WHERE e.column_id=$1 GROUP BY e.id)
            UPDATE imported_relationship_edges e SET
            resolution=CASE WHEN cardinality(m.ids)>1 THEN 'AmbiguousTarget' WHEN m.ids IS NULL THEN 'MissingTarget' ELSE 'Resolved' END,
            target_board_id=CASE WHEN cardinality(m.ids)=1 THEN $2 END,
            target_item_id=CASE WHEN cardinality(m.ids)=1 THEN m.ids[1] END
            FROM matches m WHERE m.id=e.id AND (e.target_board_id IS NULL OR e.target_board_id=$2)",&[&col,&target])?;
        for cell in tx.query("SELECT i.id,EXISTS(SELECT FROM item_connection_overrides o WHERE o.column_id=$1 AND o.item_id=i.id)
            FROM board_items i WHERE i.board_id=$2 AND i.state=0 AND EXISTS(SELECT FROM imported_relationship_edges e
            WHERE e.column_id=$1 AND e.source_item_id=i.id AND e.target_item_id IS NOT NULL)
            ORDER BY i.id FOR UPDATE",&[&col,&source])?{
            let item:Uuid=cell.get(0);
            if cell.get::<_,bool>(1){
                if !selected.is_some_and(|s|s.2){preserved+=1;continue}
                tx.execute("DELETE FROM item_connection_overrides WHERE column_id=$1 AND item_id=$2",&[&col,&item])?;
                restored+=1;
            }
            let deleted=tx.execute("DELETE FROM item_connections c WHERE c.column_id=$1 AND c.item_id=$2 AND NOT EXISTS(SELECT FROM imported_relationship_edges e WHERE e.column_id=$1 AND e.source_item_id=$2 AND e.target_item_id=c.target_item_id)",&[&col,&item])?;
            let added=tx.execute("INSERT INTO item_connections(board_id,column_id,item_id,target_item_id)
              SELECT source_board_id,column_id,source_item_id,target_item_id FROM imported_relationship_edges WHERE column_id=$1 AND source_item_id=$2 AND target_item_id IS NOT NULL ON CONFLICT DO NOTHING",&[&col,&item])?;
            if deleted+added>0 {tx.execute("UPDATE board_items SET revision=revision+1 WHERE id=$1",&[&item])?;}
        }
        let counts=tx.query_one("SELECT count(*) FILTER(WHERE resolution='Resolved')::int,count(*) FILTER(WHERE resolution<>'Resolved')::int FROM imported_relationship_edges WHERE column_id=$1",&[&col])?;
        linked += counts.get::<_, i32>(0);
        unresolved += counts.get::<_, i32>(1);
    }
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&source],
    )?;
    Ok((linked, unresolved, restored, preserved))
}
