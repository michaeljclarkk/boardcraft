use super::{Choice, Error};
use crate::BoardId;
use postgres::{GenericClient, Transaction};
use uuid::Uuid;

pub struct SavedStatusLabel {
    pub choice: Choice,
    pub previous_board_revision: i64,
    pub board_revision: i64,
    pub previous_column_revision: i64,
    pub column_revision: i64,
}

pub fn read_status_labels(
    tx: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
) -> Result<Vec<Choice>, Error> {
    tx.query_opt(
        "SELECT 1 FROM board_columns WHERE board_id=$1 AND id=$2 AND kind='status' AND state=0 FOR SHARE",
        &[&board.as_uuid(), &column],
    )?
    .ok_or(Error::Missing)?;
    choices(tx, column)
}

pub(super) fn choices(tx: &mut impl GenericClient, column: Uuid) -> Result<Vec<Choice>, Error> {
    Ok(tx
        .query(
            "SELECT key,label,color,state FROM status_labels WHERE column_id=$1 ORDER BY position",
            &[&column],
        )?
        .into_iter()
        .map(|r| Choice {
            key: r.get(0),
            label: r.get(1),
            color: r.get(2),
            state: r.get(3),
        })
        .collect())
}

/// The source patches fields independently and preserves label identities, cell
/// values, cell revisions and positions. Retrying the same patch is a no-op.
pub fn save_status_label(
    tx: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    key: &str,
    label: Option<&str>,
    color: Option<&str>,
) -> Result<SavedStatusLabel, Error> {
    if key.is_empty()
        || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || (label.is_none() && color.is_none())
        || label.is_some_and(|s| s.encode_utf16().count() > 160)
        || color.is_some_and(|s| {
            s.len() != 7 || !s.starts_with('#') || !s[1..].bytes().all(|b| b.is_ascii_hexdigit())
        })
    {
        return Err(Error::Invalid);
    }
    let previous_board_revision = tx
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR UPDATE",
            &[&board.as_uuid()],
        )?
        .ok_or(Error::Missing)?
        .get(0);
    let previous_column_revision = tx
        .query_opt(
            "SELECT revision FROM board_columns WHERE board_id=$1 AND id=$2 AND kind='status' AND state=0 FOR UPDATE",
            &[&board.as_uuid(), &column],
        )?
        .ok_or(Error::Missing)?
        .get(0);
    let existing = tx.query_opt(
        "SELECT label,color,state FROM status_labels WHERE column_id=$1 AND key=$2",
        &[&column, &key],
    )?;
    let (label, color, state, changed) = if let Some(row) = existing {
        if row.get::<_, i16>(2) != 0 {
            // The source refuses to edit an archived label. Restore it first.
            return Err(Error::Invalid);
        }
        let state = row.get::<_, i16>(2);
        let label = label.unwrap_or(row.get(0)).to_owned();
        let color = color.unwrap_or(row.get(1)).to_owned();
        let changed = tx.execute(
            "UPDATE status_labels SET label=$3,color=$4 WHERE column_id=$1 AND key=$2
             AND (label,color) IS DISTINCT FROM ($3,$4)",
            &[&column, &key, &label, &color],
        )? != 0;
        (label, color, state, changed)
    } else {
        // Imported keys can be updated in place. New choices still use the product's keys.
        let creatable_key = matches!(key, "working" | "done" | "stuck" | "empty")
            || key
                .strip_prefix("l-")
                .is_some_and(|id| Uuid::parse_str(id).is_ok());
        if !creatable_key {
            return Err(Error::Invalid);
        }
        let (Some(label), Some(color)) = (label, color) else {
            return Err(Error::Invalid);
        };
        // Imports can reserve the last smallint position for the default label.
        let order = tx.query_one(
            "SELECT count(*), COALESCE(max(position::integer)
                 FILTER (WHERE key<>'empty' OR position<>32767) + 1, 0),
                 COALESCE(bool_or(position=32767), false)
             FROM status_labels WHERE column_id=$1",
            &[&column],
        )?;
        let count: i64 = order.get(0);
        let position = i16::try_from(order.get::<_, i32>(1)).map_err(|_| Error::Invalid)?;
        if count >= 250 || (position == i16::MAX && order.get(2)) {
            return Err(Error::Invalid);
        }
        tx.execute(
            "INSERT INTO status_labels(column_id,key,label,color,position) VALUES ($1,$2,$3,$4,$5)",
            &[&column, &key, &label, &color, &position],
        )?;
        (label.to_owned(), color.to_owned(), 0, true)
    };
    let (board_revision, column_revision) = if changed {
        let column_revision = tx
            .query_one(
                "UPDATE board_columns SET revision=revision+1 WHERE id=$1 RETURNING revision",
                &[&column],
            )?
            .get(0);
        let board_revision = tx
            .query_one(
                "UPDATE boards SET revision=revision+1 WHERE id=$1 RETURNING revision",
                &[&board.as_uuid()],
            )?
            .get(0);
        (board_revision, column_revision)
    } else {
        (previous_board_revision, previous_column_revision)
    };
    Ok(SavedStatusLabel {
        choice: Choice {
            key: key.to_owned(),
            label,
            color,
            state,
        },
        previous_board_revision,
        board_revision,
        previous_column_revision,
        column_revision,
    })
}
