use crate::ItemId;
use postgres::Transaction;

/// Mark the item just created by the My Work composer as an accepted creation.
///
/// The caller owns access checks, the item transaction and publication.
pub fn mark_my_work_created(tx: &mut Transaction<'_>, item: ItemId) -> Result<(), postgres::Error> {
    tx.execute(
        "UPDATE board_items SET my_work_create=true WHERE id=$1",
        &[&item.as_uuid()],
    )?;
    Ok(())
}
