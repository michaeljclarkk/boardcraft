//! Personal update read receipts.
//!
//! The caller owns board access checks and the transaction. These operations
//! validate that the post is live on the board and persist or read
//! `item_update_seen` receipts.

use crate::BoardId;
use postgres::Transaction;
use uuid::Uuid;

#[derive(Debug)]
pub enum ReceiptError {
    Missing,
    Database(postgres::Error),
}

impl From<postgres::Error> for ReceiptError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reader {
    pub person_id: Uuid,
    pub display_name: String,
    pub seen_at: String,
}

#[derive(Debug)]
pub struct SeenPage {
    pub count: i32,
    pub readers: Vec<Reader>,
    pub has_more: bool,
}

/// Validate the live post, mark it seen for one person when requested, then
/// return the full count and one readers page ordered by seen time and person.
pub fn post_seen(
    tx: &mut Transaction<'_>,
    board: BoardId,
    item_id: Uuid,
    post_id: Uuid,
    person_id: Uuid,
    offset: i32,
    mark: bool,
) -> Result<SeenPage, ReceiptError> {
    tx.query_opt(
        "SELECT u.id FROM item_updates u
            JOIN board_items i ON (i.board_id,i.id)=(u.board_id,u.item_id)
            JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
            WHERE u.board_id=$1 AND u.item_id=$2 AND u.id=$3 AND NOT u.deleted AND i.state=0 AND g.active
            AND (i.parent_item_id IS NULL OR EXISTS(SELECT 1 FROM board_items p
            JOIN board_groups pg ON (pg.board_id,pg.id)=(p.board_id,p.group_id)
            WHERE p.board_id=i.board_id AND p.id=i.parent_item_id AND p.state=0 AND pg.active FOR SHARE))
            FOR SHARE OF u,i,g",
        &[&board.as_uuid(), &item_id, &post_id],
    )?
    .ok_or(ReceiptError::Missing)?;
    if mark {
        tx.execute(
            "INSERT INTO item_update_seen(post_id,person_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
            &[&post_id, &person_id],
        )?;
    }
    let count: i32 = tx
        .query_one(
            "SELECT count(*)::int FROM item_update_seen WHERE post_id=$1",
            &[&post_id],
        )?
        .get(0);
    let readers = tx
        .query(
            "SELECT person_id,a.username,to_char(seen_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
                FROM item_update_seen s JOIN accounts a ON a.id=s.person_id
                WHERE post_id=$1 ORDER BY seen_at,person_id LIMIT 50 OFFSET $2",
            &[&post_id, &i64::from(offset)],
        )?
        .into_iter()
        .map(|row| Reader {
            person_id: row.get(0),
            display_name: row.get(1),
            seen_at: row.get(2),
        })
        .collect();
    Ok(SeenPage {
        count,
        readers,
        has_more: offset + 50 < count,
    })
}
