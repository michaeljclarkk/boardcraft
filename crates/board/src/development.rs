//! Persistence helpers for the server's development seed.
//!
//! The seed's product content — workspace and board names, group layout and
//! item titles — stays in the server. These operations own the durable rows the
//! seed reads and creates while it stays idempotent across restarts.

use postgres::GenericClient;
use uuid::Uuid;

/// Find the first active workspace with this exact name in organization order.
pub fn find_active_workspace_named(
    db: &mut impl GenericClient,
    name: &str,
) -> Result<Option<Uuid>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT id FROM workspaces WHERE name=$1 AND active ORDER BY position,id LIMIT 1",
            &[&name],
        )?
        .map(|row| row.get(0)))
}

/// Create an active workspace that is closed to non-members at the start of
/// the organization order.
pub fn create_closed_workspace(
    db: &mut impl GenericClient,
    id: Uuid,
    creator: Uuid,
    name: &str,
) -> Result<(), postgres::Error> {
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,$3,0,true,false)",
        &[&id, &creator, &name],
    )?;
    Ok(())
}

/// The policy row attached to a board identity, when one exists.
pub fn board_policy_for(
    db: &mut impl GenericClient,
    board: Uuid,
) -> Result<Option<Uuid>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT board_id FROM board_policies WHERE board_id=$1",
            &[&board],
        )?
        .map(|row| row.get(0)))
}

/// Find the first active board with an exact name in a workspace, in board
/// order.
pub fn active_board_named_in_workspace(
    db: &mut impl GenericClient,
    workspace: Uuid,
    name: &str,
) -> Result<Option<Uuid>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT board_id FROM board_policies
             WHERE workspace_id=$1 AND name=$2 AND active
             ORDER BY position,board_id LIMIT 1",
            &[&workspace, &name],
        )?
        .map(|row| row.get(0)))
}

/// Whether a board structure exists for this identity.
pub fn board_exists(db: &mut impl GenericClient, board: Uuid) -> Result<bool, postgres::Error> {
    Ok(db
        .query_opt("SELECT 1 FROM boards WHERE id=$1", &[&board])?
        .is_some())
}

/// Attach a private, active board policy to a workspace at the end of its
/// board order.
///
/// Repeating the attach keeps the existing policy unchanged and returns false.
pub fn attach_board_policy(
    db: &mut impl GenericClient,
    board: Uuid,
    workspace: Uuid,
    name: &str,
    creator: Uuid,
) -> Result<bool, postgres::Error> {
    Ok(db.execute(
        "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
         SELECT $1,$2,$3,COALESCE(MAX(position)+1,0),'private',$4,true FROM board_policies WHERE workspace_id=$2
         ON CONFLICT (board_id) DO NOTHING",
        &[&board, &workspace, &name, &creator],
    )? != 0)
}
