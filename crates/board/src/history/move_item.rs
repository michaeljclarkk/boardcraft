use crate::{BoardId, ItemId, automation, history, store};
use postgres::Transaction;
use uuid::Uuid;

/// A group move after its history and automatic effects have settled.
pub struct MoveOutcome {
    pub item: store::GroupItem,
    /// The group the item left when it actually changed.
    pub previous_group: String,
    pub moved_children: Vec<store::MovedChild>,
    pub changed: bool,
}

#[derive(Debug)]
pub enum MoveError {
    Store(store::MoveError),
    Item(store::SaveError),
    AutomationRejected(String),
    Database(postgres::Error),
}

impl From<store::MoveError> for MoveError {
    fn from(error: store::MoveError) -> Self {
        match error {
            store::MoveError::Database(error) => Self::Database(error),
            error => Self::Store(error),
        }
    }
}

impl From<automation::EngineError> for MoveError {
    fn from(error: automation::EngineError) -> Self {
        match error {
            automation::EngineError::Rejected(message) => Self::AutomationRejected(message),
            automation::EngineError::Database(error) => Self::Database(error),
        }
    }
}

impl From<postgres::Error> for MoveError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

/// Move one active item to another group in the caller's transaction.
///
/// The caller owns access checks, protocol translation, the outer transaction
/// and post-commit publication. A real group change records the moved subtree
/// once, applies the shared Group field event, and returns the settled row.
pub fn move_item(
    tx: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    destination: &str,
    expected_revision: i64,
    actor: Uuid,
    actor_name: &str,
) -> Result<MoveOutcome, MoveError> {
    let (mut saved, previous, moved_children) =
        store::move_group_item_with_previous(tx, board, item, destination, expected_revision)?;
    let changed = previous != destination;
    if changed {
        let mut moved_ids = vec![item.as_uuid()];
        let mut moved_previous = vec![previous.clone()];
        for child in &moved_children {
            moved_ids.push(child.id);
            moved_previous.push(child.previous_group.clone());
        }
        history::record_group_moves(
            tx,
            board,
            actor,
            actor_name,
            destination,
            &moved_ids,
            &moved_previous,
        )?;
        automation::apply(
            tx,
            board,
            item,
            automation::Event::column_changed(
                actor,
                "Group",
                Some(previous.clone()),
                Some(destination.to_owned()),
                None,
            ),
        )?;
        saved.item = store::current_item(tx, board, item).map_err(MoveError::Item)?;
        saved.group_id = tx
            .query_one(
                "SELECT group_id FROM board_items WHERE board_id=$1 AND id=$2",
                &[&board.as_uuid(), &item.as_uuid()],
            )?
            .get(0);
    }
    Ok(MoveOutcome {
        item: saved,
        previous_group: previous,
        moved_children,
        changed,
    })
}
