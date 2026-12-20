//! Persistent workspace organization metadata and membership in the caller's
//! transaction.
//!
//! Access policy, role checks and guest eligibility stay with the server. The
//! operations here own only the stored rows: the optimistic access revision,
//! lifecycle flags, membership and the creator's retry row.

use postgres::GenericClient;
use uuid::Uuid;

/// The accepted workspace metadata read after a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceRecord {
    pub id: Uuid,
    pub name: String,
    pub position: i32,
    /// Optimistic guard over visibility-affecting workspace metadata.
    pub revision: i32,
    pub active: bool,
    pub archived: bool,
    pub open: bool,
}

/// The lifecycle selected for a workspace's stored flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceState {
    Active,
    Archived,
    Deleted,
}

const RECORD_COLUMNS: &str = "id,name,position,access_revision,active,is_open,archived";

fn record(row: postgres::Row) -> WorkspaceRecord {
    WorkspaceRecord {
        id: row.get("id"),
        name: row.get("name"),
        position: row.get("position"),
        revision: row.get("access_revision"),
        active: row.get("active"),
        archived: row.get("archived"),
        open: row.get("is_open"),
    }
}

/// Create a workspace for its creator, or recover the creator's row when the
/// same identity was already stored.
///
/// Repeating the request never overwrites a later edit or restore: the insert
/// is a no-op for an existing identity and the accepted row is read back only
/// when the creator still owns it.
pub fn create_workspace(
    db: &mut impl GenericClient,
    id: Uuid,
    creator: Uuid,
    name: &str,
    position: Option<i32>,
) -> Result<Option<WorkspaceRecord>, postgres::Error> {
    let position = position.unwrap_or(0);
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open,access_revision)
         VALUES($1,$2,$3,$4,true,true,1) ON CONFLICT(id) DO NOTHING",
        &[&id, &creator, &name, &position],
    )?;
    let sql = format!("SELECT {RECORD_COLUMNS} FROM workspaces WHERE id=$1 AND creator_id=$2");
    Ok(db.query_opt(&sql, &[&id, &creator])?.map(record))
}

/// Rename a workspace and optionally move it in the organization order.
///
/// An archived or deleted workspace can only be saved when the request also
/// supplies a position. A stale expected revision returns None without a
/// change.
pub fn rename_workspace(
    db: &mut impl GenericClient,
    id: Uuid,
    expected_revision: i32,
    name: &str,
    position: Option<i32>,
) -> Result<Option<WorkspaceRecord>, postgres::Error> {
    let sql = format!(
        "UPDATE workspaces SET name=$3,position=COALESCE($4,position),access_revision=access_revision+1
         WHERE id=$1 AND access_revision=$2 AND (active OR $4::integer IS NOT NULL)
         RETURNING {RECORD_COLUMNS}"
    );
    Ok(db
        .query_opt(&sql, &[&id, &expected_revision, &name, &position])?
        .map(record))
}

/// Apply a lifecycle transition guarded by the expected access revision.
pub fn set_workspace_state(
    db: &mut impl GenericClient,
    id: Uuid,
    expected_revision: i32,
    state: WorkspaceState,
) -> Result<Option<WorkspaceRecord>, postgres::Error> {
    let (active, archived) = match state {
        WorkspaceState::Active => (true, false),
        WorkspaceState::Archived => (false, true),
        WorkspaceState::Deleted => (false, false),
    };
    let sql = format!(
        "UPDATE workspaces SET active=$3,archived=$4,access_revision=access_revision+1
         WHERE id=$1 AND access_revision=$2
         RETURNING {RECORD_COLUMNS}"
    );
    Ok(db
        .query_opt(&sql, &[&id, &expected_revision, &active, &archived])?
        .map(record))
}

/// Add or remove one workspace member, reporting whether the membership
/// changed. An already-present or already-absent member is a no-op.
pub fn set_workspace_member(
    db: &mut impl GenericClient,
    workspace: Uuid,
    account: Uuid,
    joined: bool,
) -> Result<bool, postgres::Error> {
    let changed = if joined {
        db.execute(
            "INSERT INTO workspace_members(workspace_id,account_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
            &[&workspace, &account],
        )?
    } else {
        db.execute(
            "DELETE FROM workspace_members WHERE workspace_id=$1 AND account_id=$2",
            &[&workspace, &account],
        )?
    };
    Ok(changed != 0)
}

/// Set whether the workspace is open to all members and advance its access
/// revision, returning the accepted revision.
///
/// The caller commits membership changes through the same operation so the
/// access revision advances with them.
pub fn set_workspace_open(
    db: &mut impl GenericClient,
    workspace: Uuid,
    open: bool,
) -> Result<i32, postgres::Error> {
    Ok(db
        .query_one(
            "UPDATE workspaces SET is_open=$2,access_revision=access_revision+1 WHERE id=$1 RETURNING access_revision",
            &[&workspace, &open],
        )?
        .get(0))
}

/// Remove every workspace membership held by an account being deleted.
pub fn delete_account_memberships(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<u64, postgres::Error> {
    db.execute(
        "DELETE FROM workspace_members WHERE account_id=$1",
        &[&account],
    )
}
