//! Persistent board organization metadata in the caller's transaction.
//!
//! The caller resolves the actor, enforces access policy and owns the outer
//! transaction. Each operation locks the board revision row, checks the
//! expected revision, validates and applies the metadata change, records the
//! structure history, advances the board revision and returns the accepted
//! record. History and the revision bump commit or roll back with the edit.

use crate::{
    BoardId,
    store::{self, ReorderError},
};
use postgres::Transaction;
use std::collections::BTreeMap;
use uuid::Uuid;

const NAME_LIMIT: usize = 160;
const SUBSCRIBER_LIMIT: usize = 2000;

/// The accepted board organization record read after the change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardMetadata {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub position: i32,
    pub revision: i64,
    pub state: String,
    pub kind: String,
    pub folder: Option<String>,
    pub is_template: bool,
    pub favorite: bool,
    pub subscriber_ids: Vec<Uuid>,
}

/// What a duplicate command copies from the source board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuplicateContent {
    /// Columns, groups, views and settings without items.
    Structure,
    /// The structure plus every item and its cells.
    Items,
    /// An unrecognized wire value, rejected at the command's normal validation point.
    Invalid,
}

/// The outcome of creating a board in a workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedBoard {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    /// False when this call recovered the board an earlier save already created.
    pub created: bool,
}

#[derive(Debug)]
pub enum OrganizationError {
    /// No board in an active workspace, or a requested target does not exist.
    Missing,
    /// The caller's expected board revision is stale.
    Conflict,
    /// The value or state transition is rejected.
    Invalid,
    /// The post-effect read could not see the row that was just written.
    Inconsistent,
    /// Stored structure could not be represented for its history entry.
    HistoryUnavailable,
    /// The structure copy failed; callers map it as a reorder failure.
    Structure(ReorderError),
    Database(postgres::Error),
}

impl From<postgres::Error> for OrganizationError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

impl From<ReorderError> for OrganizationError {
    fn from(error: ReorderError) -> Self {
        Self::Structure(error)
    }
}

const METADATA_SQL: &str = "SELECT b.board_id,b.workspace_id,b.name,b.position,r.revision,b.state,
        b.kind,b.folder,b.is_template,(f.account_id IS NOT NULL),
        coalesce(array(SELECT s.account_id FROM board_subscribers s
                       WHERE s.board_id=b.board_id ORDER BY s.account_id), ARRAY[]::uuid[])
 FROM board_policies b
 JOIN boards r ON r.id=b.board_id
 JOIN workspaces w ON w.id=b.workspace_id AND w.active
 LEFT JOIN board_favorites f ON f.board_id=b.board_id AND f.account_id=$1
 WHERE b.board_id=$2";

fn read(
    tx: &mut Transaction<'_>,
    board: Uuid,
    viewer: Uuid,
) -> Result<Option<BoardMetadata>, postgres::Error> {
    Ok(tx
        .query_opt(METADATA_SQL, &[&viewer, &board])?
        .map(metadata))
}

fn lock(
    tx: &mut Transaction<'_>,
    board: Uuid,
    viewer: Uuid,
) -> Result<Option<BoardMetadata>, postgres::Error> {
    let sql = format!("{METADATA_SQL} FOR UPDATE OF b,r");
    Ok(tx.query_opt(&sql, &[&viewer, &board])?.map(metadata))
}

fn metadata(row: postgres::Row) -> BoardMetadata {
    BoardMetadata {
        id: row.get(0),
        workspace_id: row.get(1),
        name: row.get(2),
        position: row.get(3),
        revision: row.get(4),
        state: row.get(5),
        kind: row.get(6),
        folder: row.get(7),
        is_template: row.get(8),
        favorite: row.get(9),
        subscriber_ids: row.get(10),
    }
}

fn check_revision(current: i64, expected: i64) -> Result<(), OrganizationError> {
    if current == expected {
        Ok(())
    } else {
        Err(OrganizationError::Conflict)
    }
}

fn bump(tx: &mut Transaction<'_>, board: Uuid) -> Result<(), postgres::Error> {
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board],
    )?;
    Ok(())
}

fn finish(
    tx: &mut Transaction<'_>,
    board: Uuid,
    actor: Uuid,
    before: Structure,
) -> Result<BoardMetadata, OrganizationError> {
    bump(tx, board)?;
    let saved = read(tx, board, actor)?.ok_or(OrganizationError::Missing)?;
    before.record(tx, actor)?;
    Ok(saved)
}

/// Trim and validate a board name, returning the value to store.
pub fn validate_board_name(raw: &str) -> Result<String, OrganizationError> {
    let name = raw.trim();
    if name.is_empty() || name.contains('\0') || name.encode_utf16().count() > NAME_LIMIT {
        return Err(OrganizationError::Invalid);
    }
    Ok(name.to_owned())
}

fn validate_folder(raw: &str) -> Result<String, OrganizationError> {
    let name = raw.trim();
    if name.is_empty() || name.contains('\0') || name.encode_utf16().count() > NAME_LIMIT {
        return Err(OrganizationError::Invalid);
    }
    Ok(name.to_owned())
}

fn parse_state(raw: &str) -> Result<&'static str, OrganizationError> {
    match raw {
        "active" => Ok("active"),
        "archived" => Ok("archived"),
        "deleted" => Ok("deleted"),
        _ => Err(OrganizationError::Invalid),
    }
}

/// Rename a board and optionally move it inside its organization order.
///
/// `workspace_id` is the workspace the caller drafted the rename in. A draft
/// for another workspace is rejected without touching the board.
#[allow(clippy::too_many_arguments)]
pub fn rename_board(
    tx: &mut Transaction<'_>,
    board: Uuid,
    actor: Uuid,
    expected_revision: i64,
    workspace_id: Option<Uuid>,
    name: &str,
    position: Option<i32>,
) -> Result<BoardMetadata, OrganizationError> {
    let current = lock(tx, board, actor)?.ok_or(OrganizationError::Missing)?;
    let before = Structure::capture(tx, board)?;
    if workspace_id.is_some_and(|id| id != current.workspace_id) {
        return Err(OrganizationError::Invalid);
    }
    check_revision(current.revision, expected_revision)?;
    let name = validate_board_name(name)?;
    tx.execute(
        "UPDATE board_policies SET name=$2,position=COALESCE($3,position),modified_at=now() WHERE board_id=$1",
        &[&board, &name, &position],
    )?;
    finish(tx, board, actor, before)
}

/// Move a board between active, archived and deleted lifecycle states.
pub fn set_board_state(
    tx: &mut Transaction<'_>,
    board: Uuid,
    actor: Uuid,
    expected_revision: i64,
    state: &str,
) -> Result<BoardMetadata, OrganizationError> {
    let current = lock(tx, board, actor)?.ok_or(OrganizationError::Missing)?;
    let before = Structure::capture(tx, board)?;
    check_revision(current.revision, expected_revision)?;
    let state = parse_state(state)?;
    tx.execute(
        "UPDATE board_policies SET state=$2,active=$2='active',modified_at=now()
         WHERE board_id=$1",
        &[&board, &state],
    )?;
    finish(tx, board, actor, before)
}

/// Set or clear the board's folder label.
pub fn set_board_folder(
    tx: &mut Transaction<'_>,
    board: Uuid,
    actor: Uuid,
    expected_revision: i64,
    folder: Option<&str>,
) -> Result<BoardMetadata, OrganizationError> {
    let current = lock(tx, board, actor)?.ok_or(OrganizationError::Missing)?;
    let before = Structure::capture(tx, board)?;
    check_revision(current.revision, expected_revision)?;
    let folder = folder.map(validate_folder).transpose()?;
    tx.execute(
        "UPDATE board_policies SET folder=$2,modified_at=now() WHERE board_id=$1",
        &[&board, &folder],
    )?;
    finish(tx, board, actor, before)
}

/// Move a board to another workspace and clear its workspace-local folder.
///
/// The caller supplies the policy check for the target workspace. It runs
/// under the board lock after the revision check and before the write, so a
/// rejected target leaves the board unchanged.
pub fn move_board_to_workspace<F>(
    tx: &mut Transaction<'_>,
    board: Uuid,
    actor: Uuid,
    expected_revision: i64,
    workspace_id: Uuid,
    authorize_workspace: F,
) -> Result<BoardMetadata, OrganizationError>
where
    F: FnOnce(&mut Transaction<'_>) -> Result<(), OrganizationError>,
{
    let current = lock(tx, board, actor)?.ok_or(OrganizationError::Missing)?;
    let before = Structure::capture(tx, board)?;
    check_revision(current.revision, expected_revision)?;
    if workspace_id.is_nil() {
        return Err(OrganizationError::Invalid);
    }
    authorize_workspace(tx)?;
    tx.execute(
        "UPDATE board_policies
         SET workspace_id=$2,folder=NULL,modified_at=now() WHERE board_id=$1",
        &[&board, &workspace_id],
    )?;
    finish(tx, board, actor, before)
}

/// Mark a board as a template or an ordinary board.
pub fn set_board_template(
    tx: &mut Transaction<'_>,
    board: Uuid,
    actor: Uuid,
    expected_revision: i64,
    template: bool,
) -> Result<BoardMetadata, OrganizationError> {
    let current = lock(tx, board, actor)?.ok_or(OrganizationError::Missing)?;
    let before = Structure::capture(tx, board)?;
    check_revision(current.revision, expected_revision)?;
    tx.execute(
        "UPDATE board_policies SET is_template=$2,modified_at=now() WHERE board_id=$1",
        &[&board, &template],
    )?;
    finish(tx, board, actor, before)
}

/// Replace the board's access kind and subscriber list.
///
/// Subscriber ids are sorted and deduplicated; the Main kind has no
/// subscribers. The caller supplies the subscriber eligibility check, which
/// runs after the revision check and before the stored list changes.
#[allow(clippy::too_many_arguments)]
pub fn set_board_access<F>(
    tx: &mut Transaction<'_>,
    board: Uuid,
    actor: Uuid,
    expected_revision: i64,
    kind: &str,
    subscriber_ids: &[Uuid],
    validate: F,
) -> Result<BoardMetadata, OrganizationError>
where
    F: FnOnce(&mut Transaction<'_>, &str, &[Uuid]) -> Result<(), OrganizationError>,
{
    let current = lock(tx, board, actor)?.ok_or(OrganizationError::Missing)?;
    let before = Structure::capture(tx, board)?;
    check_revision(current.revision, expected_revision)?;
    let kind = match kind {
        "main" => "main",
        "private" => "private",
        "shareable" => "shareable",
        _ => return Err(OrganizationError::Invalid),
    };
    let mut ids = subscriber_ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() > SUBSCRIBER_LIMIT || ids.iter().any(Uuid::is_nil) {
        return Err(OrganizationError::Invalid);
    }
    if kind == "main" {
        ids.clear();
    }
    validate(tx, kind, &ids)?;
    tx.execute(
        "UPDATE board_policies SET kind=$2,modified_at=now() WHERE board_id=$1",
        &[&board, &kind],
    )?;
    tx.execute("DELETE FROM board_subscribers WHERE board_id=$1", &[&board])?;
    if !ids.is_empty() {
        tx.execute(
            "INSERT INTO board_subscribers(board_id,account_id)
             SELECT $1,unnest($2::uuid[])",
            &[&board, &ids],
        )?;
    }
    finish(tx, board, actor, before)
}

/// Record the account that created a new board as its owner.
///
/// Only an active account with the Owner role and a stored sign-in credential
/// becomes the founding owner, matching the eligibility rule used when a
/// personal board is created. Returns whether an ownership row was inserted.
pub fn add_founding_owner(
    tx: &mut Transaction<'_>,
    board: Uuid,
    account: Uuid,
) -> Result<u64, postgres::Error> {
    tx.execute(
        "INSERT INTO board_owners(board_id,account_id)
         SELECT $1,id FROM accounts WHERE id=$2 AND active AND role='owner'
         AND password_verifier IS NOT NULL",
        &[&board, &account],
    )
}

/// Duplicate an active board's structure, and optionally its items, into a new
/// board identity in the source workspace.
///
/// The copy receives the source access kind, folder and subscriber list, a new
/// active lifecycle state and revision 1. The caller records any ownership
/// grant for the copy in the same transaction.
#[allow(clippy::too_many_arguments)]
pub fn duplicate_board(
    tx: &mut Transaction<'_>,
    source: Uuid,
    actor: Uuid,
    expected_revision: i64,
    copy: Uuid,
    name: &str,
    content: DuplicateContent,
    template: bool,
) -> Result<BoardMetadata, OrganizationError> {
    let source_metadata = lock(tx, source, actor)?.ok_or(OrganizationError::Missing)?;
    if source_metadata.state != "active" {
        return Err(OrganizationError::Invalid);
    }
    check_revision(source_metadata.revision, expected_revision)?;
    let copy = BoardId::new(copy).ok_or(OrganizationError::Invalid)?;
    let name = validate_board_name(name)?;
    if tx
        .query_opt(
            "SELECT 1 FROM board_policies WHERE board_id=$1",
            &[&copy.as_uuid()],
        )?
        .is_some()
    {
        return Err(OrganizationError::Conflict);
    }
    let source_board = BoardId::new(source).ok_or(OrganizationError::Missing)?;
    let include_items = match content {
        DuplicateContent::Structure => false,
        DuplicateContent::Items => true,
        DuplicateContent::Invalid => return Err(OrganizationError::Invalid),
    };
    store::duplicate_board_structure(tx, source_board, copy, include_items, actor)?;
    tx.execute(
        "INSERT INTO board_policies
         (board_id,workspace_id,name,position,kind,creator_id,active,state,
          folder,is_template,created_at,modified_at)
         VALUES($1,$2,$3,0,$4,$5,true,'active',$6,$7,now(),now())",
        &[
            &copy.as_uuid(),
            &source_metadata.workspace_id,
            &name,
            &source_metadata.kind,
            &actor,
            &source_metadata.folder,
            &template,
        ],
    )?;
    if source_metadata.kind != "main" {
        tx.execute(
            "INSERT INTO board_subscribers(board_id,account_id)
             SELECT $1,account_id FROM board_subscribers WHERE board_id=$2
             ON CONFLICT DO NOTHING",
            &[&copy.as_uuid(), &source],
        )?;
    }
    read(tx, copy.as_uuid(), actor)?.ok_or(OrganizationError::Inconsistent)
}

/// Create a board's structures and organization metadata in a workspace.
///
/// A retried save recovers the accepted name of the board the creator already
/// owns there instead of creating a second structure. `created` is false in
/// that case, so the caller does not repeat ownership-only effects.
pub fn create_board(
    tx: &mut Transaction<'_>,
    board: Uuid,
    workspace: Uuid,
    name: &str,
    position: i32,
    creator: Uuid,
) -> Result<CreatedBoard, OrganizationError> {
    let id = BoardId::new(board).ok_or(OrganizationError::Invalid)?;
    let name = validate_board_name(name)?;
    let created = store::create_empty_board(tx, id)?;
    let name = if created {
        tx.execute(
            "INSERT INTO board_policies
             (board_id,workspace_id,name,position,kind,creator_id,active,created_at,modified_at)
             VALUES ($1,$2,$3,$5,'main',$4,true,now(),now())",
            &[&board, &workspace, &name, &creator, &position],
        )?;
        name
    } else {
        tx.query_opt(
            "SELECT name FROM board_policies
             WHERE board_id=$1 AND workspace_id=$2 AND creator_id=$3 AND kind='main' AND active",
            &[&board, &workspace, &creator],
        )?
        .ok_or(OrganizationError::Conflict)?
        .get(0)
    };
    Ok(CreatedBoard {
        id: board,
        workspace_id: workspace,
        name,
        created,
    })
}

/// Grant an account ownership of a board.
///
/// Returns true when this call inserted the ownership row and false when the
/// account already owned the board. The caller owns the board locks, the
/// revision check and which accounts are eligible to receive ownership.
pub fn grant_board_owner(
    tx: &mut Transaction<'_>,
    board: Uuid,
    account: Uuid,
) -> Result<bool, postgres::Error> {
    Ok(tx.execute(
        "INSERT INTO board_owners(board_id,account_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
        &[&board, &account],
    )? == 1)
}

/// The user-facing fields of a board and its structure that changed in one
/// explicit organization command, captured under the board lock.
type StructureFields = BTreeMap<String, String>;

/// User-facing fields of a board and its structure captured under the board
/// lock before an explicit organization command, then compared with the final
/// state to record structure history.
pub struct Structure {
    board: Uuid,
    rows: BTreeMap<(String, String), StructureFields>,
}

impl Structure {
    /// Snapshot the fields that a structure edit should describe in history.
    pub fn capture(tx: &mut Transaction<'_>, board: Uuid) -> Result<Self, OrganizationError> {
        if tx
            .query_opt("SELECT id FROM boards WHERE id=$1 FOR UPDATE", &[&board])?
            .is_none()
        {
            return Err(OrganizationError::Missing);
        }
        let mut rows = BTreeMap::new();
        for row in tx.query(
            "SELECT 'board',board_id::text,jsonb_build_object('Name',name,'WorkspaceId',workspace_id,'State',state,'Position',position)::text FROM board_policies WHERE board_id=$1
             UNION ALL SELECT 'group',id,jsonb_build_object('Name',name,'Color',colour,'State',CASE WHEN deleted THEN 'Deleted' WHEN active THEN 'Active' ELSE 'Archived' END,'Position',position)::text FROM board_groups WHERE board_id=$1
             UNION ALL SELECT 'column',id::text,jsonb_build_object('Name',title,'Kind',kind,'State',state,'Position',position,'Width',width)::text FROM board_columns WHERE board_id=$1
             UNION ALL SELECT 'label',l.column_id::text||':'||l.key,jsonb_build_object('Name',l.label,'Color',l.color,'Position',l.position,'State',l.state)::text FROM status_labels l JOIN board_columns c ON c.id=l.column_id WHERE c.board_id=$1",
            &[&board],
        )? {
            let values: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(row.get(2)).map_err(|_| OrganizationError::HistoryUnavailable)?;
            let fields = values
                .into_iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(key, value)| {
                    (
                        key,
                        value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string()),
                    )
                })
                .collect();
            rows.insert((row.get(0), row.get(1)), fields);
        }
        Ok(Self { board, rows })
    }

    /// Compare the snapshot with the current structure and record each change.
    pub fn record(
        mut self,
        tx: &mut Transaction<'_>,
        actor: Uuid,
    ) -> Result<(), OrganizationError> {
        let final_rows = Self::capture(tx, self.board)?.rows;
        let mut add = |name: &str,
                       description: String,
                       field: &str,
                       before: &str,
                       after: &str|
         -> Result<(), OrganizationError> {
            tx.execute(
                "INSERT INTO board_structure_activity(board_id,actor_id,actor_name,target_name,description,field,before_value,after_value)
                 SELECT $1,id,username,$3,$4,$5,left($6,1000),left($7,1000) FROM accounts WHERE id=$2",
                &[&self.board, &actor, &name, &description, &field, &before, &after],
            )?;
            Ok(())
        };
        for (key, fields) in final_rows {
            let name = fields.get("Name").map_or("", String::as_str);
            let Some(old) = self.rows.remove(&key) else {
                add(name, format!("Created {}", key.0), "", "", "")?;
                continue;
            };
            for (field, after) in &fields {
                let before = old.get(field).map_or("", String::as_str);
                if before != after {
                    add(name, format!("Changed {field}"), field, before, after)?;
                }
            }
        }
        for ((kind, _), fields) in self.rows {
            add(
                fields.get("Name").map_or("", String::as_str),
                format!("Removed {kind}"),
                "",
                "",
                "",
            )?;
        }
        Ok(())
    }
}
