//! Durable account-export import state: runs, progress, completed archives and
//! archived roster pages. Filesystem exchange, upload handling and background
//! orchestration stay in the server.
use postgres::{Client, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Board-native failures for account import state. The server maps these to
/// its existing API errors and messages.
#[derive(Debug)]
pub enum AccountImportError {
    /// The requested completed run or its validated archive digest is absent.
    Unavailable,
    /// A stored roster profile cannot be decoded.
    InvalidRoster,
    Database(postgres::Error),
}

impl From<postgres::Error> for AccountImportError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

/// One account import run as shown in the owner's run catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountImportRun {
    pub id: String,
    pub file_name: String,
    pub subdomain: String,
    pub state: String,
    pub message: String,
    pub created_at: String,
}

/// The visible progress row for an owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountImportProgress {
    pub stage: String,
    pub cancelled: bool,
    pub paused: bool,
}

fn progress_row(row: Row) -> AccountImportProgress {
    AccountImportProgress {
        stage: row.get(0),
        cancelled: row.get(1),
        paused: row.get(2),
    }
}

/// Mark earlier running runs interrupted, insert a new running run and reset
/// the owner's progress row to `Reading ZIP`, clearing pause and cancel.
pub fn begin_run(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    file_name: &str,
    subdomain: &str,
) -> Result<Uuid, AccountImportError> {
    tx.execute(
        "UPDATE account_import_runs SET state='Failed',message='Import interrupted.'
         WHERE owner_id=$1 AND state='Running'",
        &[&owner],
    )?;
    let run = Uuid::new_v4();
    tx.execute(
        "INSERT INTO account_import_runs(id,owner_id,file_name,subdomain,state)
         VALUES($1,$2,$3,$4,'Running')",
        &[&run, &owner, &file_name, &subdomain],
    )?;
    tx.execute(
        "INSERT INTO account_import_progress(owner_id,stage) VALUES($1,'Reading ZIP')
         ON CONFLICT(owner_id) DO UPDATE SET stage=EXCLUDED.stage,cancelled=false,paused=false",
        &[&owner],
    )?;
    Ok(run)
}

/// Finish a still-running run from the owner's progress row and remove that
/// progress row. Both statements are always attempted; the first failure is
/// returned and callers that ignore errors keep the previous behaviour.
pub fn abort_run(
    db: &mut Client,
    owner: Uuid,
    run: Uuid,
    reason: Option<&str>,
) -> Result<(), AccountImportError> {
    let finished = db.execute(
        "UPDATE account_import_runs SET state=CASE WHEN p.cancelled THEN 'Cancelled' ELSE 'Failed' END,
         message=COALESCE($3,p.stage) FROM account_import_progress p
         WHERE p.owner_id=$1 AND id=$2 AND state='Running'",
        &[&owner, &run, &reason],
    );
    let cleared = db.execute(
        "DELETE FROM account_import_progress WHERE owner_id=$1",
        &[&owner],
    );
    finished?;
    cleared?;
    Ok(())
}

/// Mark a run completed with its final history message and archive digest.
pub fn complete_run(
    tx: &mut Transaction<'_>,
    run: Uuid,
    message: &str,
    digest: &str,
) -> Result<(), AccountImportError> {
    tx.execute(
        "UPDATE account_import_runs SET state='Completed',message=$2,archive_digest=$3 WHERE id=$1",
        &[&run, &message, &digest],
    )?;
    Ok(())
}

/// Update the live stage for an owner's unfinished import. Returns `Some(paused)`
/// while the progress row is visible, or `None` when it was cancelled or absent.
pub fn update_progress_stage(
    db: &mut Client,
    owner: Uuid,
    stage: &str,
) -> Result<Option<bool>, AccountImportError> {
    let row = db.query_opt(
        "UPDATE account_import_progress SET stage=$2 WHERE owner_id=$1 AND NOT cancelled RETURNING paused",
        &[&owner, &stage],
    )?;
    Ok(row.map(|row| row.get(0)))
}

/// Poll whether an owner's visible progress row is paused.
pub fn progress_paused(db: &mut Client, owner: Uuid) -> Result<Option<bool>, AccountImportError> {
    let row = db.query_opt(
        "SELECT paused FROM account_import_progress WHERE owner_id=$1 AND NOT cancelled",
        &[&owner],
    )?;
    Ok(row.map(|row| row.get(0)))
}

/// Read the owner's progress row for display.
pub fn progress(
    db: &mut Client,
    owner: Uuid,
) -> Result<Option<AccountImportProgress>, AccountImportError> {
    let row = db.query_opt(
        "SELECT stage,cancelled,paused FROM account_import_progress WHERE owner_id=$1",
        &[&owner],
    )?;
    Ok(row.map(progress_row))
}

/// Cancel/pause or resume the owner's progress row and return its new state.
pub fn set_progress(
    db: &mut Client,
    owner: Uuid,
    cancel: bool,
    paused: Option<bool>,
) -> Result<Option<AccountImportProgress>, AccountImportError> {
    let row = db.query_opt(
        "UPDATE account_import_progress SET cancelled=cancelled OR $2,paused=COALESCE($3,paused)
         WHERE owner_id=$1 RETURNING stage,cancelled,paused",
        &[&owner, &cancel, &paused],
    )?;
    Ok(row.map(progress_row))
}

/// Delete an owner's progress row only once it is neither paused nor cancelled.
/// Returns whether the row was removed; false asks the caller to try again.
pub fn clear_finished_progress(
    tx: &mut Transaction<'_>,
    owner: Uuid,
) -> Result<bool, AccountImportError> {
    Ok(tx.execute(
        "DELETE FROM account_import_progress WHERE owner_id=$1 AND NOT paused AND NOT cancelled",
        &[&owner],
    )? > 0)
}

/// Read the validated archive digest of an owner's completed run.
pub fn completed_digest(
    db: &mut Client,
    owner: Uuid,
    run: &str,
) -> Result<String, AccountImportError> {
    let id = Uuid::parse_str(run).map_err(|_| AccountImportError::Unavailable)?;
    let row = db.query_opt(
        "SELECT archive_digest FROM account_import_runs WHERE owner_id=$1 AND id=$2
         AND state='Completed' AND archive_digest ~ '^[A-F0-9]{64}$'",
        &[&owner, &id],
    )?;
    row.map(|row| row.get(0))
        .ok_or(AccountImportError::Unavailable)
}

/// Read one roster page for a workspace. Search matches the profile's Name or
/// Email case-insensitively, ordered by source row. At most 101 profiles are
/// returned so the caller can tell whether another page exists.
pub fn roster_page(
    db: &mut Client,
    workspace: Uuid,
    search: &str,
    offset: i64,
) -> Result<Vec<BTreeMap<String, String>>, AccountImportError> {
    let rows = db.query(
        "SELECT profile::text FROM account_import_roster WHERE workspace_id=$1
         AND strpos(lower(concat_ws(' ',profile->>'Name',profile->>'Email')),lower($2))>0
         ORDER BY source_row LIMIT 101 OFFSET $3",
        &[&workspace, &search, &offset],
    )?;
    rows.iter()
        .map(|row| {
            let profile: BTreeMap<String, String> =
                serde_json::from_str(row.get(0)).map_err(|_| AccountImportError::InvalidRoster)?;
            Ok(profile)
        })
        .collect()
}

/// List an owner's account import runs newest first, with the live progress
/// stage shown for running runs. The raw messages are returned unnormalised.
pub fn catalog(db: &mut Client, owner: Uuid) -> Result<Vec<AccountImportRun>, AccountImportError> {
    let rows = db.query(
        "SELECT r.file_name,r.subdomain,r.state,
         CASE WHEN r.state='Running' THEN COALESCE(p.stage,r.message) ELSE r.message END,
         to_char(r.created_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS UTC'),r.id::text
         FROM account_import_runs r LEFT JOIN account_import_progress p ON p.owner_id=r.owner_id
         WHERE r.owner_id=$1 ORDER BY r.created_at DESC LIMIT 100",
        &[&owner],
    )?;
    Ok(rows
        .iter()
        .map(|row| AccountImportRun {
            file_name: row.get(0),
            subdomain: row.get(1),
            state: row.get(2),
            message: row.get(3),
            created_at: row.get(4),
            id: row.get(5),
        })
        .collect())
}
