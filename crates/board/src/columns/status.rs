use crate::{BoardId, ItemId};
use postgres::GenericClient;
use uuid::Uuid;

pub struct Table {
    pub id: Uuid,
    pub title: String,
    pub choices: Vec<Choice>,
    pub cells: Vec<Cell>,
}

pub struct Choice {
    pub key: String,
    pub label: String,
    pub color: String,
    /// 0 active, 1 archived, 2 deleted. Archived labels stay readable in cells.
    pub state: i16,
}

pub struct Cell {
    pub item: Uuid,
    pub revision: i64,
    pub value: Option<String>,
}

#[derive(Debug)]
pub enum Error {
    Missing,
    Invalid,
    Conflict,
    Store(postgres::Error),
}
impl From<postgres::Error> for Error {
    fn from(e: postgres::Error) -> Self {
        Self::Store(e)
    }
}

pub fn read_status(tx: &mut impl GenericClient, board: BoardId) -> Result<Table, Error> {
    read_status_rows(tx, board, None)
}

pub fn read_status_window(
    tx: &mut impl GenericClient,
    board: BoardId,
    items: &[Uuid],
) -> Result<Table, Error> {
    read_status_rows(tx, board, Some(items))
}

/// Read the final accepted value of the requested cell after its automatic effects.
pub fn read_status_cell(
    tx: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
) -> Result<Cell, Error> {
    let row = tx
        .query_opt(
            "SELECT i.revision,c.value FROM board_items i
             JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
             JOIN board_columns s ON (s.board_id,s.id)=(i.board_id,$2)
             LEFT JOIN item_cells c ON (c.column_id,c.item_id)=(s.id,i.id)
             WHERE i.board_id=$1 AND i.id=$3 AND g.active AND i.state=0 AND s.kind='status' AND s.state=0",
            &[&board.as_uuid(), &column, &item.as_uuid()],
        )?
        .ok_or(Error::Missing)?;
    Ok(Cell {
        item: item.as_uuid(),
        revision: row.get(0),
        value: row.get(1),
    })
}

fn read_status_rows(
    tx: &mut impl GenericClient,
    board: BoardId,
    items: Option<&[Uuid]>,
) -> Result<Table, Error> {
    let board = board.as_uuid();
    let column = tx
        .query_opt(
            "SELECT id,title FROM board_columns WHERE board_id=$1 AND kind='status' AND state=0 ORDER BY position,id LIMIT 1",
            &[&board],
        )?
        .ok_or(Error::Missing)?;
    let id: Uuid = column.get(0);
    let choices = super::labels::choices(tx, id)?;
    let cells = tx
        .query(
            "SELECT i.id,i.revision,c.value FROM board_items i
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        LEFT JOIN item_cells c ON c.column_id=$2 AND c.item_id=i.id
        WHERE i.board_id=$1 AND g.active AND i.state=0 AND ($3::uuid[] IS NULL OR i.id=ANY($3))
        ORDER BY g.position,g.id,i.position,i.id",
            &[&board, &id, &items],
        )?
        .into_iter()
        .map(|r| Cell {
            item: r.get(0),
            revision: r.get(1),
            value: r.get(2),
        })
        .collect();
    Ok(Table {
        id,
        title: column.get(1),
        choices,
        cells,
    })
}

/// Lock the owning item even for a first edit (where no cell row yet exists).
/// A scalar edit uses the latest locked item and a known positive item baseline.
/// A stale baseline cannot manufacture a future revision or an absent item.
pub fn set_status(
    tx: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected: i64,
    value: Option<String>,
) -> Result<Cell, Error> {
    set_status_with_previous(tx, board, column, item, expected, value).map(|(cell, _)| cell)
}

/// The accepted revision and the value it replaced, for an observer that must
/// evaluate the same transition the caller committed.
pub fn set_status_with_previous(
    tx: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected: i64,
    value: Option<String>,
) -> Result<(Cell, Option<String>), Error> {
    save_status(tx, board, column, item, expected, value, true)
}

/// Keep the original automation identity even when the current label differs from its request.
#[allow(clippy::too_many_arguments)]
pub fn set_status_with_operation(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected: i64,
    value: Option<String>,
    actor: Uuid,
    operation_id: Uuid,
) -> Result<(Cell, Option<String>, String), Error> {
    if operation_id.is_nil() {
        return Err(Error::Invalid);
    }
    let revision = lock_status_item(tx, board.as_uuid(), column, item.as_uuid())?;
    if !(1..=revision).contains(&expected) {
        return Err(Error::Conflict);
    }
    let source = format!("status-edit:{actor}:{column}:{operation_id}");
    let prefix = format!("{}:{source}:", item.as_uuid().simple());
    let requested = serde_json::json!(value.as_slice()).to_string();
    let receipt: Option<bool> = tx
        .query_one(
            "SELECT bool_and(coalesce(r.trigger_snapshot::jsonb #> '{trigger,after}' = $5::text::jsonb, false))
             FROM automations a JOIN automation_runs r ON r.automation_id=a.id
               AND r.idempotency_key=$4 || 'custom-' || replace(a.id::text,'-','')
             WHERE a.board_id=$1 AND r.board_id=$1 AND r.item_id=$2 AND r.actor_id=$3",
            &[&board.as_uuid(), &item.as_uuid(), &actor, &prefix, &requested],
        )?
        .get(0);
    match receipt {
        Some(true) => {
            let cell = read_status_cell(tx, board, column, item)?;
            let previous = cell.value.clone();
            Ok((cell, previous, source))
        }
        Some(false) => Err(Error::Conflict),
        None => {
            let (cell, previous) = save_locked_status(
                tx,
                board.as_uuid(),
                column,
                item.as_uuid(),
                revision,
                expected,
                value,
                true,
            )?;
            Ok((cell, previous, source))
        }
    }
}

pub(crate) fn set_status_automatic(
    tx: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    revision: i64,
    value: Option<String>,
) -> Result<(Cell, Option<String>), Error> {
    save_status(tx, board, column, item, revision, value, false)
}

fn save_status(
    tx: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected: i64,
    value: Option<String>,
    advance: bool,
) -> Result<(Cell, Option<String>), Error> {
    let board = board.as_uuid();
    let item = item.as_uuid();
    let revision = lock_status_item(tx, board, column, item)?;
    save_locked_status(tx, board, column, item, revision, expected, value, advance)
}

fn lock_status_item(
    tx: &mut impl GenericClient,
    board: Uuid,
    column: Uuid,
    item: Uuid,
) -> Result<i64, Error> {
    tx.query_opt("SELECT id FROM boards WHERE id=$1 FOR SHARE", &[&board])?
        .ok_or(Error::Missing)?;
    Ok(tx.query_opt("SELECT i.revision FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        JOIN board_columns s ON s.board_id=i.board_id WHERE i.board_id=$1 AND s.id=$2 AND s.kind='status' AND s.state=0 AND i.id=$3 AND g.active AND i.state=0
        FOR UPDATE OF i FOR SHARE OF g,s", &[&board,&column,&item])?.ok_or(Error::Missing)?.get(0))
}

#[allow(clippy::too_many_arguments)]
fn save_locked_status(
    tx: &mut impl GenericClient,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    revision: i64,
    expected: i64,
    value: Option<String>,
    advance: bool,
) -> Result<(Cell, Option<String>), Error> {
    let previous = tx
        .query_opt(
            "SELECT value FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&column, &item],
        )?
        .and_then(|r| r.get::<_, Option<String>>(0));
    if let Some(key) = &value
        && (key == "empty"
            || previous != value
                && tx
                    .query_opt(
                        "SELECT 1 FROM status_labels WHERE column_id=$1 AND key=$2 AND state=0",
                        &[&column, key],
                    )?
                    .is_none())
    {
        return Err(Error::Invalid);
    }
    if !(1..=revision).contains(&expected) {
        return Err(Error::Conflict);
    }
    if previous == value {
        return Ok((
            Cell {
                item,
                revision,
                value,
            },
            previous,
        ));
    }
    let revision: i64 = if advance {
        tx.query_one(
        "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2 RETURNING revision",
        &[&board,&item],
    )?.get(0)
    } else {
        revision
    };
    tx.execute("INSERT INTO item_cells(board_id,column_id,item_id,value,revision) VALUES ($1,$2,$3,$4,$5)
        ON CONFLICT(column_id,item_id) DO UPDATE SET value=excluded.value,revision=excluded.revision", &[&board,&column,&item,&value,&revision])?;
    tx.execute(
        "INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES ($1,$2,$3,$4)
        ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision",
        &[&board, &item, &format!("cell:{column}"), &revision],
    )?;
    Ok((
        Cell {
            item,
            revision,
            value,
        },
        previous,
    ))
}
