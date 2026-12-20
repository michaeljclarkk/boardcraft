//! Per-account board preferences: favorites and the recent-visit list.
//!
//! The caller has already applied its access policy to the board. These
//! operations own only the account's durable preference state inside the
//! caller's transaction.

use postgres::GenericClient;
use uuid::Uuid;

/// Add or remove a board from an account's favorites.
///
/// Returns true when the preference changed and false when the requested
/// state was already stored, so a retried toggle is harmless.
pub fn set_board_favorite(
    db: &mut impl GenericClient,
    account: Uuid,
    board: Uuid,
    favorite: bool,
) -> Result<bool, postgres::Error> {
    let changed = if favorite {
        db.execute(
            "INSERT INTO board_favorites (account_id,board_id) VALUES ($1,$2)
             ON CONFLICT (account_id,board_id) DO NOTHING",
            &[&account, &board],
        )?
    } else {
        db.execute(
            "DELETE FROM board_favorites WHERE account_id=$1 AND board_id=$2",
            &[&account, &board],
        )?
    };
    Ok(changed != 0)
}

/// Record that an account visited a board now.
///
/// A repeat visit refreshes the board's place in the recent list instead of
/// creating a second row.
pub fn record_board_visit(
    db: &mut impl GenericClient,
    account: Uuid,
    board: Uuid,
) -> Result<(), postgres::Error> {
    db.execute(
        "INSERT INTO board_visits (account_id,board_id) VALUES ($1,$2)
         ON CONFLICT (account_id,board_id) DO UPDATE SET visited_at=now()",
        &[&account, &board],
    )?;
    Ok(())
}
