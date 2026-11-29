use crate::{BoardId, ItemId};
use postgres::GenericClient;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnKind {
    Text,
    Status,
}

impl ColumnKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Status => "status",
        }
    }

    fn read(value: &str) -> Result<Self, ColumnError> {
        match value {
            "text" => Ok(Self::Text),
            "status" => Ok(Self::Status),
            _ => Err(ColumnError::Invalid),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CellValue {
    Text(Option<String>),
    Status(Option<String>),
}

impl CellValue {
    pub fn kind(&self) -> ColumnKind {
        match self {
            Self::Text(_) => ColumnKind::Text,
            Self::Status(_) => ColumnKind::Status,
        }
    }

    pub fn content(&self) -> Option<&str> {
        match self {
            Self::Text(value) | Self::Status(value) => value.as_deref(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardColumn {
    pub id: Uuid,
    pub title: String,
    pub kind: ColumnKind,
    pub position: i64,
    pub width: i64,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedCell {
    pub column_id: Uuid,
    pub item_id: Uuid,
    pub revision: i64,
    pub value: CellValue,
}

pub struct ColumnTable {
    pub board_revision: i64,
    pub columns: Vec<BoardColumn>,
    pub cells: Vec<TypedCell>,
}

pub struct CreateColumn {
    pub id: Uuid,
    pub board_revision: i64,
    pub column_revision: i64,
    pub title: String,
    pub kind: ColumnKind,
    pub position: i64,
    pub width: i64,
}

#[derive(Debug)]
pub enum ColumnError {
    Missing,
    Invalid,
    Conflict,
    Database(postgres::Error),
}

impl From<postgres::Error> for ColumnError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

fn board_revision(db: &mut impl GenericClient, board: BoardId) -> Result<i64, ColumnError> {
    Ok(db
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR SHARE",
            &[&board.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?
        .get(0))
}

/// Definitions and cells use one schema. The read lock keeps schema writers out until commit.
pub fn read_columns(
    db: &mut impl GenericClient,
    board: BoardId,
) -> Result<ColumnTable, ColumnError> {
    let board_revision = board_revision(db, board)?;
    let columns = db
        .query(
            "SELECT id,title,kind,position,width,revision FROM board_columns
        WHERE board_id=$1 AND state=0 ORDER BY position,id",
            &[&board.as_uuid()],
        )?
        .into_iter()
        .map(|row| {
            Ok(BoardColumn {
                id: row.get(0),
                title: row.get(1),
                kind: ColumnKind::read(row.get(2))?,
                position: row.get(3),
                width: row.get(4),
                revision: row.get(5),
            })
        })
        .collect::<Result<_, ColumnError>>()?;
    let cells = db
        .query(
            "SELECT c.id,i.id,i.revision,c.kind,v.text_value,v.value
        FROM board_columns c JOIN board_items i ON i.board_id=c.board_id
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        LEFT JOIN item_cells v ON v.column_id=c.id AND v.item_id=i.id
        WHERE c.board_id=$1 AND c.state=0 AND i.state=0 AND g.active
        ORDER BY c.position,c.id,g.position,g.id,i.position,i.id",
            &[&board.as_uuid()],
        )?
        .into_iter()
        .map(typed_cell)
        .collect::<Result<_, _>>()?;
    Ok(ColumnTable {
        board_revision,
        columns,
        cells,
    })
}

/// Repeated client identity is a read of the original creation, never a second column.
pub fn create_column(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    input: &CreateColumn,
) -> Result<(), ColumnError> {
    let title = input.title.trim();
    if input.id.is_nil()
        || title.is_empty()
        || title.encode_utf16().count() > 160
        || !(48..=800).contains(&input.width)
        || i32::try_from(input.position).is_err()
        || input.kind != ColumnKind::Text
        || input.column_revision < 0
    {
        return Err(ColumnError::Invalid);
    }
    let revision: i64 = db
        .query_opt(
            "SELECT revision FROM boards WHERE id=$1 FOR UPDATE",
            &[&board.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?
        .get(0);
    if let Some(existing) = db.query_opt(
        "SELECT board_id,revision,kind,state FROM board_columns WHERE id=$1",
        &[&input.id],
    )? {
        if existing.get::<_, Uuid>(0) != board.as_uuid() {
            return Err(ColumnError::Invalid);
        }
        if input.column_revision == 0 {
            return Ok(());
        }
        if input.board_revision != revision || input.column_revision != existing.get::<_, i64>(1) {
            return Err(ColumnError::Conflict);
        }
        if existing.get::<_, &str>(2) != "text" || existing.get::<_, i16>(3) != 0 {
            return Err(ColumnError::Missing);
        }
        db.execute("UPDATE board_columns SET title=$3,position=$4,width=$5,revision=revision+1 WHERE board_id=$1 AND id=$2",
            &[&board.as_uuid(),&input.id,&title,&input.position,&input.width])?;
        db.execute(
            "UPDATE boards SET revision=revision+1 WHERE id=$1",
            &[&board.as_uuid()],
        )?;
        return Ok(());
    }
    if input.board_revision != revision || input.column_revision != 0 {
        return Err(ColumnError::Conflict);
    }
    // Name is already the fixed system column; include it in the reference's 200-column budget.
    let count: i64 = db
        .query_one(
            "SELECT count(*)+1 FROM board_columns WHERE board_id=$1 AND state=0",
            &[&board.as_uuid()],
        )?
        .get(0);
    if count >= 200 {
        return Err(ColumnError::Invalid);
    }
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position,width) VALUES($1,$2,$3,$4,$5,$6)",
        &[&board.as_uuid(),&input.id,&title,&input.kind.as_str(),&input.position,&input.width])?;
    db.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(())
}

fn typed_cell(row: postgres::Row) -> Result<TypedCell, ColumnError> {
    let value = match ColumnKind::read(row.get(3))? {
        ColumnKind::Text => CellValue::Text(row.get(4)),
        ColumnKind::Status => CellValue::Status(row.get(5)),
    };
    Ok(TypedCell {
        column_id: row.get(0),
        item_id: row.get(1),
        revision: row.get(2),
        value,
    })
}

pub fn current_cell(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
) -> Result<TypedCell, ColumnError> {
    let row = db
        .query_opt(
            "SELECT c.id,i.id,i.revision,c.kind,v.text_value,v.value
        FROM board_columns c JOIN board_items i ON i.board_id=c.board_id
        JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        LEFT JOIN item_cells v ON v.column_id=c.id AND v.item_id=i.id
        WHERE c.board_id=$1 AND c.id=$2 AND i.id=$3 AND c.state=0 AND i.state=0 AND g.active",
            &[&board.as_uuid(), &column, &item.as_uuid()],
        )?
        .ok_or(ColumnError::Missing)?;
    typed_cell(row)
}

/// Apply a typed scalar to the latest locked item; the caller owns effects and commit.
pub fn save_cell(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected: i64,
    value: CellValue,
) -> Result<(TypedCell, CellValue), ColumnError> {
    board_revision(db, board)?;
    let kind = db
        .query_opt(
            "SELECT kind FROM board_columns WHERE board_id=$1 AND id=$2 AND state=0 FOR SHARE",
            &[&board.as_uuid(), &column],
        )?
        .ok_or(ColumnError::Missing)?;
    if ColumnKind::read(kind.get(0))? != value.kind() {
        return Err(ColumnError::Invalid);
    }
    if let CellValue::Status(value) = value {
        let (saved, previous) =
            crate::columns::set_status_with_previous(db, board, column, item, expected, value)
                .map_err(|error| match error {
                    crate::columns::Error::Missing => ColumnError::Missing,
                    crate::columns::Error::Invalid => ColumnError::Invalid,
                    crate::columns::Error::Conflict => ColumnError::Conflict,
                    crate::columns::Error::Store(error) => ColumnError::Database(error),
                })?;
        return Ok((
            TypedCell {
                column_id: column,
                item_id: saved.item,
                revision: saved.revision,
                value: CellValue::Status(saved.value),
            },
            CellValue::Status(previous),
        ));
    }
    let CellValue::Text(value) = value else {
        unreachable!()
    };
    if value
        .as_ref()
        .is_some_and(|value| value.encode_utf16().count() > 100_000)
    {
        return Err(ColumnError::Invalid);
    }
    let value = value.filter(|value| !value.is_empty());
    let revision: i64 = db.query_opt("SELECT i.revision FROM board_items i JOIN board_groups g
        ON (g.board_id,g.id)=(i.board_id,i.group_id) WHERE i.board_id=$1 AND i.id=$2 AND g.active AND i.state=0
        FOR UPDATE OF i FOR SHARE OF g", &[&board.as_uuid(),&item.as_uuid()])?.ok_or(ColumnError::Missing)?.get(0);
    if !(1..=revision).contains(&expected) {
        return Err(ColumnError::Conflict);
    }
    let previous = db
        .query_opt(
            "SELECT text_value FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&column, &item.as_uuid()],
        )?
        .and_then(|row| row.get::<_, Option<String>>(0));
    let revision = if previous != value {
        let next: i64 = db.query_one("UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2 RETURNING revision",
            &[&board.as_uuid(),&item.as_uuid()])?.get(0);
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision) VALUES($1,$2,$3,'text',$4,$5)
            ON CONFLICT(column_id,item_id) DO UPDATE SET text_value=excluded.text_value,revision=excluded.revision",
            &[&board.as_uuid(),&column,&item.as_uuid(),&value,&next])?;
        db.execute(
            "INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4)
            ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision",
            &[
                &board.as_uuid(),
                &item.as_uuid(),
                &format!("cell:{column}"),
                &next,
            ],
        )?;
        next
    } else {
        revision
    };
    Ok((
        TypedCell {
            column_id: column,
            item_id: item.as_uuid(),
            revision,
            value: CellValue::Text(value),
        },
        CellValue::Text(previous),
    ))
}
