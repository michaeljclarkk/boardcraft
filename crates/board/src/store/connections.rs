//! Native Connect boards operations. The caller owns authorization and the transaction.
use super::columns::{ColumnError, ColumnKind, CreateColumn};
use crate::{BoardId, ItemId};
use postgres::{GenericClient, Transaction};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionConfig {
    pub board_ids: Vec<Uuid>,
    pub allow_multiple: bool,
}
impl ConnectionConfig {
    pub fn new(board_ids: Vec<Uuid>, allow_multiple: bool) -> Self {
        Self {
            board_ids,
            allow_multiple,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionLink {
    pub item_id: Uuid,
    pub board_id: Uuid,
    pub item_name: String,
    pub available: bool,
}
impl ConnectionLink {
    pub fn new(item_id: Uuid, board_id: Uuid, item_name: String, available: bool) -> Self {
        Self {
            item_id,
            board_id,
            item_name,
            available,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionCell {
    pub item_revision: i64,
    pub column_revision: i64,
    pub links: Vec<ConnectionLink>,
    pub total_count: u64,
    pub has_more: bool,
}
impl ConnectionCell {
    pub fn new(
        item_revision: i64,
        column_revision: i64,
        links: Vec<ConnectionLink>,
        total_count: u64,
        has_more: bool,
    ) -> Self {
        Self {
            item_revision,
            column_revision,
            links,
            total_count,
            has_more,
        }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SaveBoardConnections {
    pub item_revision: i64,
    pub column_revision: i64,
    pub target_item_ids: Vec<Uuid>,
}
impl SaveBoardConnections {
    pub fn new(item_revision: i64, column_revision: i64, target_item_ids: Vec<Uuid>) -> Self {
        Self {
            item_revision,
            column_revision,
            target_item_ids,
        }
    }
}

#[derive(Debug)]
pub enum ConnectionError {
    Missing,
    Invalid,
    Conflict,
    Database(postgres::Error),
}
impl From<postgres::Error> for ConnectionError {
    fn from(value: postgres::Error) -> Self {
        Self::Database(value)
    }
}

/// Settings share the ordinary owner column commit and its replay/revision contract.
pub fn configure_connections(
    db: &mut Transaction<'_>,
    board: BoardId,
    input: &CreateColumn,
    config: &ConnectionConfig,
) -> Result<(), ColumnError> {
    if input.kind != ColumnKind::ConnectBoards
        || config.board_ids.len() > 50
        || config.board_ids.iter().any(Uuid::is_nil)
        || config
            .board_ids
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .len()
            != config.board_ids.len()
    {
        return Err(ColumnError::Invalid);
    }
    // Structure writers lock the board before inspecting the column.
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR UPDATE",
        &[&board.as_uuid()],
    )?
    .ok_or(ColumnError::Missing)?;
    let replay = input.column_revision == 0
        && db
            .query_opt("SELECT id FROM board_columns WHERE id=$1", &[&input.id])?
            .is_some();
    super::columns::create_column(db, board, input)?;
    if replay {
        return Ok(());
    }
    let count: i64 = db
        .query_one(
            "SELECT count(*) FROM boards WHERE id=ANY($1)",
            &[&config.board_ids],
        )?
        .get(0);
    if count as usize != config.board_ids.len() {
        return Err(ColumnError::Invalid);
    }
    db.execute("UPDATE board_columns SET connected_board_ids=$3,allow_multiple_connections=$4 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &input.id, &config.board_ids, &config.allow_multiple])?;
    Ok(())
}

fn context(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
) -> Result<(i64, ConnectionConfig), ConnectionError> {
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR SHARE",
        &[&board.as_uuid()],
    )?
    .ok_or(ConnectionError::Missing)?;
    let row = db.query_opt("SELECT revision,connected_board_ids,allow_multiple_connections FROM board_columns WHERE board_id=$1 AND id=$2 AND kind='connect_boards' AND state=0 FOR SHARE",
        &[&board.as_uuid(), &column])?.ok_or(ConnectionError::Missing)?;
    Ok((row.get(0), ConnectionConfig::new(row.get(1), row.get(2))))
}

/// Full picker selection, bounded to 100 links. Truncation disables editing in the UI.
pub fn read_connection_cell(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
) -> Result<ConnectionCell, ConnectionError> {
    let (column_revision, _) = context(db, board, column)?;
    let revision = db.query_opt("SELECT i.revision FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active FOR SHARE OF i,g",
        &[&board.as_uuid(), &item.as_uuid()])?.ok_or(ConnectionError::Missing)?.get(0);
    let rows = db.query("SELECT t.id,t.board_id,t.title,(t.state=0 AND g.active),count(*) OVER() FROM item_connections e JOIN board_items t ON t.id=e.target_item_id JOIN board_groups g ON (g.board_id,g.id)=(t.board_id,t.group_id) WHERE e.board_id=$1 AND e.column_id=$2 AND e.item_id=$3 ORDER BY t.id LIMIT 100",
        &[&board.as_uuid(), &column, &item.as_uuid()])?;
    let total = rows.first().map_or(0, |row| row.get::<_, i64>(4) as u64);
    let links = rows
        .iter()
        .map(|row| {
            let available = row.get(3);
            ConnectionLink::new(
                row.get(0),
                row.get(1),
                if available {
                    row.get(2)
                } else {
                    "Unavailable item".into()
                },
                available,
            )
        })
        .collect();
    Ok(ConnectionCell::new(
        revision,
        column_revision,
        links,
        total,
        total > 100,
    ))
}

/// Save one complete selection. Only additions need to remain eligible; retained unavailable links may be removed.
pub fn save_board_connections(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    input: &SaveBoardConnections,
    allowed_boards: &[Uuid],
) -> Result<ConnectionCell, ConnectionError> {
    let selected: HashSet<_> = input.target_item_ids.iter().copied().collect();
    if selected.len() != input.target_item_ids.len()
        || selected.len() > 100
        || selected.iter().any(Uuid::is_nil)
    {
        return Err(ConnectionError::Invalid);
    }
    let (column_revision, config) = context(db, board, column)?;
    if column_revision != input.column_revision {
        return Err(ConnectionError::Conflict);
    }
    let revision: i64 = db.query_opt("SELECT i.revision FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active FOR UPDATE OF i FOR SHARE OF g",
        &[&board.as_uuid(), &item.as_uuid()])?.ok_or(ConnectionError::Missing)?.get(0);
    let stamp = db
        .query_opt(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field=$2",
            &[&item.as_uuid(), &format!("cell:{column}")],
        )?
        .map_or(1, |row| row.get::<_, i64>(0));
    if !(1..=revision).contains(&input.item_revision) || stamp > input.item_revision {
        return Err(ConnectionError::Conflict);
    }
    if (!config.allow_multiple && selected.len() > 1)
        || (config.board_ids.is_empty() && !selected.is_empty())
    {
        return Err(ConnectionError::Invalid);
    }
    let prior: HashSet<Uuid> = db
        .query(
            "SELECT target_item_id FROM item_connections WHERE column_id=$1 AND item_id=$2",
            &[&column, &item.as_uuid()],
        )?
        .iter()
        .map(|row| row.get(0))
        .collect();
    let additions: Vec<_> = selected.difference(&prior).copied().collect();
    // Target item/group locks keep validation true through commit without locking target boards out of order.
    let valid = db.query("SELECT t.id FROM board_items t JOIN board_groups g ON (g.board_id,g.id)=(t.board_id,t.group_id) WHERE t.id=ANY($1) AND t.board_id=ANY($2) AND t.board_id=ANY($3) AND t.state=0 AND g.active ORDER BY t.id FOR SHARE OF t,g",
        &[&additions,&config.board_ids,&allowed_boards])?;
    if valid.len() != additions.len() {
        return Err(ConnectionError::Invalid);
    }
    if selected != prior {
        db.execute("DELETE FROM item_connections WHERE column_id=$1 AND item_id=$2 AND NOT (target_item_id=ANY($3))", &[&column,&item.as_uuid(),&input.target_item_ids])?;
        for target in additions {
            db.execute("INSERT INTO item_connections(board_id,column_id,item_id,target_item_id) VALUES($1,$2,$3,$4)", &[&board.as_uuid(),&column,&item.as_uuid(),&target])?;
        }
        let next: i64 = db
            .query_one(
                "UPDATE board_items SET revision=revision+1 WHERE id=$1 RETURNING revision",
                &[&item.as_uuid()],
            )?
            .get(0);
        db.execute("INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4) ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision", &[&board.as_uuid(),&item.as_uuid(),&format!("cell:{column}"),&next])?;
    }
    read_connection_cell(db, board, column, item)
}

/// One bounded projection for the whole grid, including empty cells; no per-cell network or store reads.
pub(super) fn grid_connection_cells(
    db: &mut impl GenericClient,
    board: BoardId,
) -> Result<Vec<(Uuid, Uuid, ConnectionCell)>, postgres::Error> {
    let rows = db.query("SELECT c.id,i.id,i.revision,c.revision,t.id,t.board_id,t.title,(t.state=0 AND tg.active),e.total
        FROM board_columns c JOIN board_items i ON i.board_id=c.board_id
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        LEFT JOIN LATERAL (SELECT target_item_id,count(*) OVER() AS total FROM item_connections
            WHERE column_id=c.id AND item_id=i.id ORDER BY target_item_id LIMIT 5) e ON true
        LEFT JOIN board_items t ON t.id=e.target_item_id
        LEFT JOIN board_groups tg ON (tg.board_id,tg.id)=(t.board_id,t.group_id)
        WHERE c.board_id=$1 AND c.kind='connect_boards' AND c.state=0 AND i.state=0 AND g.active
        ORDER BY c.id,i.id,t.id", &[&board.as_uuid()])?;
    let mut cells: Vec<(Uuid, Uuid, ConnectionCell)> = Vec::new();
    for row in rows {
        let id = (row.get::<_, Uuid>(0), row.get::<_, Uuid>(1));
        if cells
            .last()
            .is_none_or(|(col, item, _)| (*col, *item) != id)
        {
            let total = row.get::<_, Option<i64>>(8).unwrap_or(0) as u64;
            cells.push((
                id.0,
                id.1,
                ConnectionCell::new(row.get(2), row.get(3), Vec::new(), total, total > 5),
            ));
        }
        if let Some(target) = row.get::<_, Option<Uuid>>(4) {
            let available = row.get::<_, Option<bool>>(7).unwrap_or(false);
            if let Some((_, _, cell)) = cells.last_mut() {
                cell.links.push(ConnectionLink::new(
                    target,
                    row.get(5),
                    if available {
                        row.get(6)
                    } else {
                        "Unavailable item".into()
                    },
                    available,
                ));
            }
        }
    }
    Ok(cells)
}
