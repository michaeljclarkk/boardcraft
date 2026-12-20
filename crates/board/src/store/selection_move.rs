use super::{
    BoardId, ReorderError, cascade_children,
    reorder::{lock_board, lock_group_order, renumber},
};
use postgres::{Transaction, types::ToSql};
use std::collections::HashSet;
use uuid::Uuid;

const DESTINATION_ORDER_LIMIT: i64 = 100_000;

pub struct SelectionMove<'a> {
    pub operation: Uuid,
    pub group: &'a str,
    pub board_revision: i64,
    pub items: &'a [(Uuid, i64)],
}

/// Append the selected block in command order. The caller holds current write access.
pub fn move_selected_items(
    tx: &mut Transaction<'_>,
    actor: Uuid,
    actor_name: &str,
    board: BoardId,
    cmd: &SelectionMove<'_>,
) -> Result<Vec<Uuid>, ReorderError> {
    use ReorderError::*;
    if cmd.operation.is_nil() || !(1..=10_000).contains(&cmd.items.len()) {
        return Err(Invalid);
    }
    let (ids, revisions): (Vec<_>, Vec<_>) = cmd.items.iter().copied().unzip();
    let selected: HashSet<_> = ids.iter().copied().collect();
    if selected.len() != ids.len() || selected.contains(&Uuid::nil()) {
        return Err(Invalid);
    }
    let revision = lock_board(tx, board)?;
    let args: &[&(dyn ToSql + Sync)] = &[
        &cmd.operation,
        &actor,
        &board.as_uuid(),
        &cmd.group,
        &cmd.board_revision,
        &ids,
        &revisions,
    ];
    let receipt = tx.query_opt(
        "SELECT selection_payload IS NULL AND (actor_id,board_id,group_id,board_revision,selected_ids,selected_revisions)
                IS NOT DISTINCT FROM ($2,$3,$4,$5,$6,$7), affected_ids
         FROM group_reorder_receipts WHERE operation_id=$1",
        args,
    )?;
    if let Some(row) = receipt {
        return if row.get(0) {
            Ok(row.get(1))
        } else {
            Err(Conflict)
        };
    }
    if revision != cmd.board_revision {
        return Err(Conflict);
    }
    let siblings = lock_group_order(tx, board, cmd.group, DESTINATION_ORDER_LIMIT)?;
    let roots = tx.query(
        "SELECT i.id,i.revision,i.group_id,i.parent_item_id FROM unnest($2::uuid[]) WITH ORDINALITY AS r(id,n)
        JOIN board_items i ON i.board_id=$1 AND i.id=r.id AND i.state=0
        JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id AND g.active
        ORDER BY r.n FOR UPDATE OF i FOR SHARE OF g",
        &[&board.as_uuid(), &ids],
    )?;
    if roots.len() != ids.len() {
        return Err(Missing);
    }
    if roots
        .iter()
        .zip(&revisions)
        .any(|(r, rev)| r.get::<_, i64>(1) != *rev)
    {
        return Err(Conflict);
    }
    let previous_groups: Vec<String> = roots.iter().map(|row| row.get(2)).collect();
    // A selected child of a selected parent follows its ancestor's cascade; it
    // is not a second root. Rows already in the destination group are no-ops
    // and must not drag descendants behind them.
    let changed_roots: Vec<Uuid> = roots
        .iter()
        .filter_map(|row| {
            let parent: Option<Uuid> = row.get(3);
            (row.get::<_, String>(2) != cmd.group && !parent.is_some_and(|p| selected.contains(&p)))
                .then(|| row.get(0))
        })
        .collect();
    let retained: Vec<Uuid> = siblings
        .iter()
        .map(|r| r.get(0))
        .filter(|id| !selected.contains(id))
        .collect();
    if retained.len() + ids.len() > DESTINATION_ORDER_LIMIT as usize {
        return Err(TooLarge);
    }
    renumber(tx, &retained)?;
    let affected: Vec<Uuid> = tx
        .query(
            "UPDATE board_items i SET group_id=$2, position=$3+o.n-1,
             revision=revision+1,group_revision=revision+1,position_revision=revision+1
         FROM unnest($1::uuid[]) WITH ORDINALITY o(id,n) WHERE i.id=o.id RETURNING i.id",
            &[&ids, &cmd.group, &(retained.len() as i64)],
        )?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let moved_children = cascade_children(tx, board, &changed_roots, cmd.group)?;
    let mut receipt_args = args.to_vec();
    receipt_args.push(&affected);
    let inserted = tx.execute(
        "INSERT INTO group_reorder_receipts (operation_id,actor_id,board_id,group_id,board_revision,
         selected_ids,selected_revisions,affected_ids) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
         ON CONFLICT DO NOTHING", &receipt_args)?;
    if inserted != 1 {
        return Err(Conflict);
    }
    let moved_ids: Vec<Uuid> = ids
        .iter()
        .copied()
        .chain(moved_children.iter().map(|child| child.id))
        .collect();
    let moved_previous: Vec<String> = previous_groups
        .into_iter()
        .chain(
            moved_children
                .iter()
                .map(|child| child.previous_group.clone()),
        )
        .collect();
    crate::history::record_group_moves(
        tx,
        board,
        actor,
        actor_name,
        cmd.group,
        &moved_ids,
        &moved_previous,
    )?;
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(affected)
}
