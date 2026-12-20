mod item;
pub use item::{
    Entry, board_entries, entries, record_cell_change, record_group_moves, record_status_change,
    set_status,
};
mod cell;
pub use cell::{
    CellSaveError, CellSaveMode, CellSaveOutcome, ExtractionSaveError, StatusSaveError,
    StatusSaveOutcome, save_cell, save_extracted_cell, save_status_cell,
};
mod operations;
pub use operations::{RenameAutomation, RenameError, RenameOutcome, rename_item};
mod move_item;
pub use move_item::{MoveError, MoveOutcome, move_item};
mod workbook;
pub use workbook::{search_workbook, workbook};

pub(crate) fn record_item_event(
    db: &mut impl postgres::GenericClient,
    board: crate::BoardId,
    item: crate::ItemId,
    actor: uuid::Uuid,
    event: &str,
    post_id: Option<uuid::Uuid>,
) -> Result<(), postgres::Error> {
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value,post_id)
        SELECT i.board_id,i.id,i.revision,$3,coalesce(a.username,'Unknown user'),$4,'','',$5
        FROM board_items i LEFT JOIN accounts a ON a.id=$3 WHERE i.board_id=$1 AND i.id=$2",
        &[&board.as_uuid(),&item.as_uuid(),&actor,&event,&post_id])?;
    Ok(())
}

/// Link an accepted write in a running Pal turn to its immutable activity.
/// Call inside the write transaction. No client may nominate a past edit for undo.
pub fn record_pal_change(
    tx: &mut postgres::Transaction<'_>,
    tool_receipt: uuid::Uuid,
    actor: uuid::Uuid,
    board: crate::BoardId,
    item: crate::ItemId,
    revision: i64,
    field: &str,
) -> Result<bool, postgres::Error> {
    let n = tx.execute(
        "INSERT INTO pal_activity_receipts(activity_id,turn_id,owner_id,tool_receipt_id)
        SELECT a.id,t.id,t.owner_id,m.id FROM item_activity a JOIN pal_turns t ON t.owner_id=a.actor_id
        JOIN pal_chats c ON c.id=t.chat_id AND c.owner_id=t.owner_id
        JOIN pal_messages m ON m.turn_id=t.id AND m.chat_id=t.chat_id AND m.role='tool'
        WHERE m.id=$1 AND (t.execution_deadline IS NULL OR t.execution_deadline>now()) AND t.owner_id=$2 AND t.state='running' AND a.board_id=$3 AND a.item_id=$4
        AND a.revision=$5 AND a.field=$6 AND a.xmin=pg_current_xact_id()::xid
        ON CONFLICT(activity_id) DO NOTHING",
        &[
            &tool_receipt,
            &actor,
            &board.as_uuid(),
            &item.as_uuid(),
            &revision,
            &field,
        ],
    )?;
    Ok(n > 0)
}
