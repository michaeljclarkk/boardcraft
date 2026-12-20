use super::{BoardId, Lifecycle, MAIN_TABLE_GROUP_LIMIT, ReorderError, reorder::lock_board};
use postgres::Transaction;

pub struct ArchivedGroup {
    pub id: String,
    pub name: String,
    pub position: i64,
    pub revision: i64,
    pub deleted: bool,
}

pub struct GroupPage {
    pub revision: i64,
    pub groups: Vec<ArchivedGroup>,
    pub next_offset: Option<i64>,
}

#[derive(Clone, Copy)]
enum GroupFilter {
    Archived,
    Deleted,
    AnyInactive,
}

impl GroupFilter {
    fn as_str(self) -> &'static str {
        match self {
            Self::Archived => "archived",
            Self::Deleted => "deleted",
            Self::AnyInactive => "any",
        }
    }
}

/// Pin the board revision through the accompanying root inventory read. A
/// continuation from before a lifecycle change must restart at the first page.
pub fn archived_groups(
    tx: &mut Transaction<'_>,
    board: BoardId,
    cursor: Option<(i64, i64)>,
) -> Result<GroupPage, ReorderError> {
    read_groups(tx, board, cursor, GroupFilter::Archived)
}

/// Deleted groups stay in the trash inventory until they are restored.
pub fn deleted_groups(
    tx: &mut Transaction<'_>,
    board: BoardId,
    cursor: Option<(i64, i64)>,
) -> Result<GroupPage, ReorderError> {
    read_groups(tx, board, cursor, GroupFilter::Deleted)
}

pub fn recovery_groups(
    tx: &mut Transaction<'_>,
    board: BoardId,
    cursor: Option<(i64, i64)>,
) -> Result<GroupPage, ReorderError> {
    read_groups(tx, board, cursor, GroupFilter::AnyInactive)
}

fn read_groups(
    tx: &mut Transaction<'_>,
    board: BoardId,
    cursor: Option<(i64, i64)>,
    filter: GroupFilter,
) -> Result<GroupPage, ReorderError> {
    let revision: i64 = tx
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR SHARE",
            &[&board.as_uuid()],
        )?
        .ok_or(ReorderError::Missing)?
        .get(0);
    let offset = match cursor {
        Some((v, _)) if v != revision => return Err(ReorderError::Conflict),
        Some((_, n)) if n < 0 => return Err(ReorderError::Invalid),
        Some((_, n)) => n,
        None => 0,
    };
    let rows = tx.query(
        "SELECT id,name,position,revision,deleted FROM board_groups
         WHERE board_id=$1 AND NOT active AND CASE $3
             WHEN 'archived' THEN NOT deleted
             WHEN 'deleted' THEN deleted
             ELSE true END
         ORDER BY position,id LIMIT 101 OFFSET $2",
        &[&board.as_uuid(), &offset, &filter.as_str()],
    )?;
    Ok(GroupPage {
        revision,
        next_offset: (rows.len() > 100).then(|| offset + 100),
        groups: rows
            .into_iter()
            .take(100)
            .map(|r| ArchivedGroup {
                id: r.get(0),
                name: r.get(1),
                position: r.get(2),
                revision: r.get(3),
                deleted: r.get(4),
            })
            .collect(),
    })
}

/// Both Undo and durable Restore use this board-baselined operation. Children
/// retain their own states; visibility follows the existing group predicate.
pub fn transition_group(
    tx: &mut Transaction<'_>,
    board: BoardId,
    group: &str,
    action: Lifecycle,
    baseline: i64,
) -> Result<(), ReorderError> {
    if !matches!(action, Lifecycle::Archive | Lifecycle::Restore) {
        return Err(ReorderError::Invalid);
    }
    if lock_board(tx, board)? != baseline {
        return Err(ReorderError::Conflict);
    }
    let row = tx
        .query_opt(
            "SELECT active,deleted FROM board_groups WHERE board_id=$1 AND id=$2 FOR UPDATE",
            &[&board.as_uuid(), &group],
        )?
        .ok_or(ReorderError::Missing)?;
    let active = matches!(action, Lifecycle::Restore);
    if row.get::<_, bool>(0) == active || (!active && row.get::<_, bool>(1)) {
        return Err(ReorderError::Invalid);
    }
    tx.execute(
        "UPDATE board_groups SET active=$3,deleted=false,revision=revision+1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &group, &active],
    )?;
    if active {
        check_active_group_limit(tx, board)?;
    } else {
        disable_group_rules(tx, board, group)?;
    }
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(())
}

/// Delete one group without removing its retained items. The optional
/// destination keeps the same rows but moves them before the group is hidden.
/// This is a separate durable state from Archive and restores through the same
/// group Restore command.
pub fn delete_group(
    tx: &mut Transaction<'_>,
    board: BoardId,
    group: &str,
    baseline: i64,
    move_items_to: Option<&str>,
) -> Result<(), ReorderError> {
    if lock_board(tx, board)? != baseline {
        return Err(ReorderError::Conflict);
    }
    let row = tx
        .query_opt(
            "SELECT active,deleted FROM board_groups WHERE board_id=$1 AND id=$2 FOR UPDATE",
            &[&board.as_uuid(), &group],
        )?
        .ok_or(ReorderError::Missing)?;
    if !row.get::<_, bool>(0) || row.get::<_, bool>(1) {
        return Err(ReorderError::Invalid);
    }
    if let Some(destination) = move_items_to {
        if destination == group
            || tx
                .query_opt(
                    "SELECT id FROM board_groups
                     WHERE board_id=$1 AND id=$2 AND active AND NOT deleted FOR SHARE",
                    &[&board.as_uuid(), &destination],
                )?
                .is_none()
        {
            return Err(ReorderError::Invalid);
        }
        tx.execute(
            "UPDATE board_items
             SET group_id=$3,revision=revision+1,group_revision=revision+1
             WHERE board_id=$1 AND group_id=$2",
            &[&board.as_uuid(), &group, &destination],
        )?;
    }
    disable_group_rules(tx, board, group)?;
    tx.execute(
        "UPDATE board_groups SET active=false,deleted=true,revision=revision+1
         WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &group],
    )?;
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(())
}

pub(super) fn check_active_group_limit(
    tx: &mut Transaction<'_>,
    board: BoardId,
) -> Result<(), ReorderError> {
    let overflow = tx.query_opt(
        "SELECT 1 FROM board_groups WHERE board_id=$1 AND active OFFSET $2 LIMIT 1",
        &[&board.as_uuid(), &MAIN_TABLE_GROUP_LIMIT],
    )?;
    if overflow.is_some() {
        return Err(ReorderError::TooLarge);
    }
    Ok(())
}

fn disable_group_rules(
    tx: &mut Transaction<'_>,
    board: BoardId,
    group: &str,
) -> Result<(), ReorderError> {
    crate::automation::disable_dependencies(
        tx,
        board,
        group,
        "Group removed or archived; restore it and review this automation before enabling.",
    )
    .map_err(|e| match e {
        crate::automation::StoreError::Database(e) => ReorderError::Database(e),
        _ => ReorderError::Invalid,
    })
}
