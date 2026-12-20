use super::{BoardId, ItemId, ReorderError, reorder::lock_board};
use postgres::{Transaction, types::ToSql};
use std::collections::HashSet;
use uuid::Uuid;

pub struct ArchivedRoot {
    pub id: Uuid,
    pub title: String,
    pub group_id: String,
    pub group_name: String,
    pub revision: i64,
    pub state: i32,
    pub group_active: bool,
    pub parent_name: Option<String>,
    pub parent_active: bool,
    /// The imported source item id, when the item came from a capture.
    pub source_id: Option<String>,
}

pub struct ArchivePage {
    pub revision: i64,
    pub total: i64,
    pub items: Vec<ArchivedRoot>,
}

/// Keep the board revision even for an empty archive. Deleted (own or inherited)
/// takes precedence over Archived; Staging by itself is not a recovery state.
pub fn archive_page(tx: &mut Transaction<'_>, board: BoardId) -> Result<ArchivePage, ReorderError> {
    read_recovery_items(tx, board, false, 0, "", false)
}

/// Deleted on the root or its group takes precedence over Archive.
pub fn trash_page(tx: &mut Transaction<'_>, board: BoardId) -> Result<ArchivePage, ReorderError> {
    read_recovery_items(tx, board, true, 0, "", false)
}

pub fn search_recovery_items(
    tx: &mut Transaction<'_>,
    board: BoardId,
    trash: bool,
    offset: i32,
    search: &str,
) -> Result<ArchivePage, ReorderError> {
    read_recovery_items(tx, board, trash, offset, search, true)
}

/// The recovery inventory behind the archive/trash URL shares the recovery
/// dialog's offset, source-id search and row projection while retaining the
/// inherited-state predicate.
pub fn search_recovery_inventory(
    tx: &mut Transaction<'_>,
    board: BoardId,
    trash: bool,
    offset: i32,
    search: &str,
) -> Result<ArchivePage, ReorderError> {
    // Search links include inherited archived subitems, even when the child
    // itself is still active. Preserve the normal inventory for free text.
    read_recovery_items(
        tx,
        board,
        trash,
        offset,
        search,
        Uuid::parse_str(search).is_ok(),
    )
}

fn read_recovery_items(
    tx: &mut Transaction<'_>,
    board: BoardId,
    trash: bool,
    offset: i32,
    search: &str,
    include_parent: bool,
) -> Result<ArchivePage, ReorderError> {
    if !(0..=100_000).contains(&offset) || search.encode_utf16().count() > 240 {
        return Err(ReorderError::Invalid);
    }
    let search = search.trim();
    let rows = tx.query(
        "WITH matching AS (
            SELECT i.id,i.title,i.group_id,g.name AS group_name,i.revision,i.state,
                   g.active AS group_active,parent.title AS parent_name,
                   COALESCE(parent.state=0,true) AS parent_active,
                   i.source_id,i.position,i.created_at
            FROM board_items i
            JOIN board_groups g ON (i.board_id,i.group_id)=(g.board_id,g.id)
            LEFT JOIN board_items parent ON $5
                 AND (parent.board_id,parent.id)=(i.board_id,i.parent_item_id)
            WHERE i.board_id=$1 AND CASE
                WHEN $2 THEN g.deleted OR i.state=2 OR parent.state=2
                ELSE NOT g.deleted AND i.state<>2 AND parent.state IS DISTINCT FROM 2
                     AND (i.state=1 OR NOT g.active OR parent.state=1)
            END AND ($3='' OR i.id::text=$3 OR strpos(i.title,$3)>0
                     OR strpos(COALESCE(i.source_id,''),$3)>0)
        )
        SELECT b.revision,p.id,p.title,p.group_id,p.group_name,p.revision,p.state,
               p.group_active,p.parent_name,p.parent_active,p.source_id,
               (SELECT count(*) FROM matching)
        FROM boards b LEFT JOIN (
            SELECT * FROM matching ORDER BY position,created_at NULLS FIRST,id LIMIT 100 OFFSET $4::int4
        ) p ON true WHERE b.id=$1 ORDER BY p.position,p.created_at NULLS FIRST,p.id",
        &[&board.as_uuid(), &trash, &search, &offset, &include_parent],
    )?;
    let first = rows.first().ok_or(ReorderError::Missing)?;
    Ok(ArchivePage {
        revision: first.get(0),
        total: first.get(11),
        items: rows
            .into_iter()
            .filter_map(|r| {
                Some(ArchivedRoot {
                    id: r.get::<_, Option<Uuid>>(1)?,
                    title: r.get(2),
                    group_id: r.get(3),
                    group_name: r.get(4),
                    revision: r.get(5),
                    state: r.get(6),
                    group_active: r.get(7),
                    parent_name: r.get(8),
                    parent_active: r.get(9),
                    source_id: r.get(10),
                })
            })
            .collect(),
    })
}

pub struct RecoveryColumn {
    pub id: Uuid,
    pub title: String,
    pub kind: String,
    /// 1 = archived/hidden, 2 = deleted.
    pub state: i32,
}

pub fn recovery_columns(
    tx: &mut Transaction<'_>,
    board: BoardId,
) -> Result<Vec<RecoveryColumn>, ReorderError> {
    Ok(tx
        .query(
            "SELECT id,title,kind,state FROM board_columns
             WHERE board_id=$1 AND state IN (1,2) ORDER BY position,id",
            &[&board.as_uuid()],
        )?
        .into_iter()
        .map(|row| RecoveryColumn {
            id: row.get(0),
            title: row.get(1),
            kind: row.get(2),
            state: i32::from(row.get::<_, i16>(3)),
        })
        .collect())
}

#[derive(Clone, Copy)]
pub enum Lifecycle {
    Archive,
    Restore,
    Delete,
    RestoreDeleted,
}
pub struct RootCommand {
    pub action: Lifecycle,
    pub operation: Uuid,
    pub board_revision: i64,
    pub item_revision: i64,
}

/// The caller holds current Owner and selected-board grants through commit.
pub fn transition_root(
    tx: &mut Transaction<'_>,
    actor: Uuid,
    actor_name: &str,
    board: BoardId,
    item: ItemId,
    cmd: &RootCommand,
) -> Result<(), ReorderError> {
    use ReorderError::*;
    if cmd.operation.is_nil() {
        return Err(Invalid);
    }
    let version = lock_board(tx, board)?;
    let kind = match cmd.action {
        Lifecycle::Archive => "archive",
        Lifecycle::Restore => "restore",
        Lifecycle::Delete => "delete",
        Lifecycle::RestoreDeleted => "restore-deleted",
    };
    let args: &[&(dyn ToSql + Sync)] = &[
        &cmd.operation,
        &actor,
        &board.as_uuid(),
        &item.as_uuid(),
        &cmd.board_revision,
        &cmd.item_revision,
        &kind,
    ];
    let receipt = tx.query_opt(
        "SELECT (actor_id,board_id,item_id,board_revision,item_revision,lifecycle)
            IS NOT DISTINCT FROM ($2,$3,$4,$5,$6,$7)
         FROM group_reorder_receipts WHERE operation_id=$1",
        args,
    )?;
    if let Some(row) = receipt {
        return if row.get(0) { Ok(()) } else { Err(Conflict) };
    }
    if version != cmd.board_revision {
        return Err(Conflict);
    }
    validate_roots(
        tx,
        board,
        &[item.as_uuid()],
        &[cmd.item_revision],
        cmd.action,
    )?;
    apply_transition(tx, board, &[item.as_uuid()], cmd.action)?;
    let inserted = tx.execute(
        "INSERT INTO group_reorder_receipts(operation_id,actor_id,board_id,item_id,
                                            board_revision,item_revision,lifecycle)
         VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",
        args,
    )?;
    if inserted != 1 {
        return Err(Conflict);
    }
    record_archive_state(tx, board, actor, actor_name, &[item.as_uuid()], cmd.action)?;
    Ok(())
}

/// Archive a bounded ordered selection atomically. The caller must hold current
/// Owner access through commit, including when returning an existing receipt.
pub fn archive_selected_roots(
    tx: &mut Transaction<'_>,
    actor: Uuid,
    actor_name: &str,
    board: BoardId,
    operation: Uuid,
    board_revision: i64,
    items: &[(Uuid, i64)],
) -> Result<Vec<Uuid>, ReorderError> {
    transition_selected_roots(
        tx,
        (actor, Some(actor_name)),
        board,
        operation,
        board_revision,
        items,
        Lifecycle::Archive,
    )
}

/// Same atomic eligibility and revision owner as Archive; no physical deletion.
pub fn delete_selected_roots(
    tx: &mut Transaction<'_>,
    actor: Uuid,
    actor_name: &str,
    board: BoardId,
    operation: Uuid,
    board_revision: i64,
    items: &[(Uuid, i64)],
) -> Result<Vec<Uuid>, ReorderError> {
    transition_selected_roots(
        tx,
        (actor, Some(actor_name)),
        board,
        operation,
        board_revision,
        items,
        Lifecycle::Delete,
    )
}
fn transition_selected_roots(
    tx: &mut Transaction<'_>,
    (actor, actor_name): (Uuid, Option<&str>),
    board: BoardId,
    operation: Uuid,
    board_revision: i64,
    items: &[(Uuid, i64)],
    action: Lifecycle,
) -> Result<Vec<Uuid>, ReorderError> {
    use ReorderError::*;
    if operation.is_nil()
        || !(1..=10_000).contains(&items.len())
        || items.iter().any(|(id, rev)| id.is_nil() || *rev < 1)
    {
        return Err(Invalid);
    }
    let (ids, revisions): (Vec<_>, Vec<_>) = items.iter().copied().unzip();
    if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        return Err(Invalid);
    }
    let version = lock_board(tx, board)?;
    let kind = match action {
        Lifecycle::Archive => "archive-selection",
        Lifecycle::Delete => "delete-selection",
        _ => return Err(Invalid),
    };
    let args: &[&(dyn ToSql + Sync)] = &[
        &operation,
        &actor,
        &board.as_uuid(),
        &board_revision,
        &ids,
        &revisions,
        &kind,
    ];
    if let Some(row) = tx.query_opt(
        "SELECT lifecycle=$7 AND (actor_id,board_id,board_revision,selected_ids,selected_revisions)
        IS NOT DISTINCT FROM ($2,$3,$4,$5,$6), affected_ids
        FROM group_reorder_receipts WHERE operation_id=$1",
        args,
    )? {
        return if row.get::<_, Option<bool>>(0) == Some(true) {
            Ok(row.get(1))
        } else {
            Err(Conflict)
        };
    }
    if version != board_revision {
        return Err(Conflict);
    }
    validate_roots(tx, board, &ids, &revisions, action)?;
    apply_transition(tx, board, &ids, action)?;
    let inserted = tx.execute(
        "INSERT INTO group_reorder_receipts(operation_id,actor_id,board_id,board_revision,selected_ids,selected_revisions,affected_ids,lifecycle)
        VALUES($1,$2,$3,$4,$5,$6,$5,$7) ON CONFLICT DO NOTHING", args)?;
    if inserted != 1 {
        return Err(Conflict);
    }
    if let Some(actor_name) = actor_name {
        record_archive_state(tx, board, actor, actor_name, &ids, action)?;
    }
    Ok(ids)
}

fn record_archive_state(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    actor_name: &str,
    ids: &[Uuid],
    action: Lifecycle,
) -> Result<(), ReorderError> {
    let (before, after) = match action {
        Lifecycle::Archive => ("Active", "Archived"),
        Lifecycle::Restore => ("Archived", "Active"),
        Lifecycle::Delete => ("Active", "Deleted"),
        Lifecycle::RestoreDeleted => ("Deleted", "Active"),
    };
    tx.execute(
        "INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,occurred_at,field,before_value,after_value)
         SELECT board_id,id,revision,$3,$4,statement_timestamp(),'State',$5,$6
         FROM board_items WHERE board_id=$1 AND id=ANY($2)",
        &[&board.as_uuid(), &ids, &actor, &actor_name, &before, &after],
    )?;
    Ok(())
}

// Single and batch actions share eligibility, field ownership and revision rules.
// Validate every target under locks before making the first change.
fn validate_roots(
    tx: &mut Transaction<'_>,
    board: BoardId,
    ids: &[Uuid],
    revisions: &[i64],
    action: Lifecycle,
) -> Result<(), ReorderError> {
    let rows = tx.query(
        "SELECT i.revision,i.state FROM unnest($2::uuid[]) WITH ORDINALITY r(id,n)
        JOIN board_items i ON i.board_id=$1 AND i.id=r.id
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active AND NOT g.deleted
        WHERE NOT EXISTS (
            SELECT 1 FROM board_items parent
            WHERE (parent.board_id,parent.id)=(i.board_id,i.parent_item_id) AND parent.state<>0
        )
        ORDER BY r.n FOR UPDATE OF i FOR SHARE OF g",
        &[&board.as_uuid(), &ids],
    )?;
    if rows.len() != ids.len() {
        return Err(ReorderError::Missing);
    }
    if rows
        .iter()
        .zip(revisions)
        .any(|(r, rev)| r.get::<_, i64>(0) != *rev)
    {
        return Err(ReorderError::Conflict);
    }
    let from = match action {
        Lifecycle::Archive | Lifecycle::Delete => 0,
        Lifecycle::Restore => 1,
        Lifecycle::RestoreDeleted => 2,
    };
    if rows.iter().any(|r| r.get::<_, i32>(1) != from) {
        return Err(ReorderError::Invalid);
    }
    Ok(())
}
fn apply_transition(
    tx: &mut Transaction<'_>,
    board: BoardId,
    ids: &[Uuid],
    action: Lifecycle,
) -> Result<(), ReorderError> {
    let to = match action {
        Lifecycle::Archive => 1i32,
        Lifecycle::Delete => 2,
        Lifecycle::Restore | Lifecycle::RestoreDeleted => 0,
    };
    tx.execute(
        "UPDATE board_items SET state=$3,revision=revision+1 WHERE board_id=$1 AND id=ANY($2)",
        &[&board.as_uuid(), &ids, &to],
    )?;
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(())
}
