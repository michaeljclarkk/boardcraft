use super::formula::decimal::Decimal;
use super::{BoardColumn, BoardId, CellValue, ColumnError, ColumnKind, TypedCell};
use postgres::{GenericClient, Row};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const VALIDATION: &str = "Choose a Connect boards column and one accessible Text, Number, Date or Status column of the same type on each selected board.";
const PRECISION: &str = "The combined value exceeds decimal precision.";
const LINK_LIMIT: &str = "This imported link set exceeds 100 items.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorTarget {
    pub board_id: Uuid,
    pub column_id: Uuid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MirrorNumbers {
    #[default]
    Sum,
    Average,
    Minimum,
    Maximum,
}

impl MirrorNumbers {
    fn read(key: i16) -> Self {
        match key {
            1 => Self::Average,
            2 => Self::Minimum,
            3 => Self::Maximum,
            _ => Self::Sum,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorSettings {
    pub connection_column_id: Uuid,
    pub targets: Vec<MirrorTarget>,
    pub numbers: MirrorNumbers,
    pub done_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorColumnChoice {
    pub id: Uuid,
    pub name: String,
    pub kind: ColumnKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirroredValue {
    pub item_id: Uuid,
    pub board_id: Uuid,
    pub item_name: String,
    pub column_id: Uuid,
    pub text: Option<String>,
    pub color: Option<String>,
    pub done: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MirrorValue {
    pub kind: Option<ColumnKind>,
    pub values: Vec<MirroredValue>,
    pub number_result: Option<String>,
    pub done_only: bool,
    pub issue: Option<String>,
}

pub(super) fn read_settings(row: &Row) -> Option<MirrorSettings> {
    row.get::<_, Option<Uuid>>(17)
        .map(|connection_column_id| MirrorSettings {
            connection_column_id,
            targets: row
                .get::<_, Vec<Uuid>>(18)
                .into_iter()
                .zip(row.get::<_, Vec<Uuid>>(19))
                .map(|(board_id, column_id)| MirrorTarget {
                    board_id,
                    column_id,
                })
                .collect(),
            numbers: MirrorNumbers::read(row.get(20)),
            done_only: row.get(21),
        })
}

pub fn read_mirror_connection_boards(
    db: &mut impl GenericClient,
    board: BoardId,
    connection: Uuid,
) -> Result<Vec<Uuid>, ColumnError> {
    Ok(db
        .query_opt(
            "SELECT connected_board_ids FROM board_columns
             WHERE board_id=$1 AND id=$2 AND kind='connect_boards' AND state<>2",
            &[&board.as_uuid(), &connection],
        )?
        .ok_or_else(|| ColumnError::Mirror(VALIDATION.into()))?
        .get(0))
}

pub fn read_mirror_column_choices(
    db: &mut impl GenericClient,
    visible_ids: &[Uuid],
) -> Result<Vec<(Uuid, MirrorColumnChoice)>, ColumnError> {
    if visible_ids.is_empty() {
        return Ok(Vec::new());
    }
    db.query(
        "SELECT board_id,id,title,kind FROM board_columns WHERE board_id=ANY($1)
         AND state<>2 AND kind IN ('text','number','date','status') ORDER BY board_id,position,id",
        &[&visible_ids],
    )?
    .into_iter()
    .map(|row| {
        Ok((
            row.get(0),
            MirrorColumnChoice {
                id: row.get(1),
                name: row.get(2),
                kind: ColumnKind::read(row.get(3))?,
            },
        ))
    })
    .collect()
}

/// The host authorizes each target board in the same transaction before saving.
pub(super) fn validate_settings(
    db: &mut impl GenericClient,
    board: BoardId,
    settings: &MirrorSettings,
) -> Result<(), ColumnError> {
    let invalid = || ColumnError::Mirror(VALIDATION.into());
    if settings.targets.is_empty() || settings.targets.len() > 50 {
        return Err(invalid());
    }
    let configured = read_mirror_connection_boards(db, board, settings.connection_column_id)?;
    let mut boards = HashSet::new();
    for target in &settings.targets {
        if !configured.contains(&target.board_id) || !boards.insert(target.board_id) {
            return Err(invalid());
        }
    }
    let columns: Vec<_> = settings
        .targets
        .iter()
        .map(|target| target.column_id)
        .collect();
    let boards: Vec<_> = settings
        .targets
        .iter()
        .map(|target| target.board_id)
        .collect();
    let row = db.query_one(
        "SELECT count(*),count(DISTINCT c.kind)
         FROM unnest($1::uuid[],$2::uuid[]) AS target(board_id,column_id)
         JOIN board_columns c ON (c.board_id,c.id)=(target.board_id,target.column_id)
         WHERE c.state<>2 AND c.kind IN ('text','number','date','status')",
        &[&boards, &columns],
    )?;
    if row.get::<_, i64>(0) as usize != settings.targets.len() || row.get::<_, i64>(1) != 1 {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn write_settings(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    settings: &MirrorSettings,
) -> Result<(), ColumnError> {
    let (boards, columns): (Vec<_>, Vec<_>) = settings
        .targets
        .iter()
        .map(|target| (target.board_id, target.column_id))
        .unzip();
    db.execute(
        "UPDATE board_columns SET mirror_connection_column_id=$3,mirror_board_ids=$4,
         mirror_column_ids=$5,mirror_numbers=$6,mirror_done_only=$7 WHERE board_id=$1 AND id=$2",
        &[
            &board.as_uuid(),
            &column,
            &settings.connection_column_id,
            &boards,
            &columns,
            &(settings.numbers as i16),
            &settings.done_only,
        ],
    )?;
    Ok(())
}

/// Hydrate only requested source rows and only targets on boards authorized by the caller.
pub fn hydrate_mirror_cells(
    db: &mut impl GenericClient,
    board: BoardId,
    visible_ids: &[Uuid],
    columns: &[BoardColumn],
    cells: &mut [TypedCell],
) -> Result<(), ColumnError> {
    let mirrors: HashMap<_, _> = columns
        .iter()
        .filter_map(|column| column.mirror.as_ref().map(|settings| (column.id, settings)))
        .collect();
    if mirrors.is_empty() || visible_ids.is_empty() {
        return Ok(());
    }
    let mut cells: HashMap<_, _> = cells
        .iter_mut()
        .filter_map(|cell| match &mut cell.value {
            CellValue::Mirror(value) if mirrors.contains_key(&cell.column_id) => {
                Some(((cell.column_id, cell.item_id), value))
            }
            _ => None,
        })
        .collect();
    if cells.is_empty() {
        return Ok(());
    }
    let mirrors_ids: Vec<_> = cells
        .keys()
        .map(|(column, _)| *column)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let item_ids: Vec<_> = cells
        .keys()
        .map(|(_, item)| *item)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let rows = db.query(
        "WITH linked AS (
          SELECT m.id AS mirror_id,i.id AS source_id,e.target_item_id,
                 m.mirror_board_ids,m.mirror_column_ids,c.connected_board_ids,
                 count(*) OVER(PARTITION BY m.id,i.id)>100 AS too_many
          FROM board_columns m
          JOIN board_columns c ON (c.board_id,c.id)=(m.board_id,m.mirror_connection_column_id)
          JOIN board_items i ON i.board_id=m.board_id AND i.id=ANY($3) AND i.state=0
          JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active
          CROSS JOIN LATERAL (
            SELECT edge.target_item_id FROM item_connections edge
            WHERE edge.board_id=m.board_id AND edge.column_id=c.id AND edge.item_id=i.id
            ORDER BY edge.target_item_id LIMIT 101
          ) e
          WHERE m.board_id=$1 AND m.id=ANY($2) AND m.kind='mirror' AND m.state=0
            AND c.kind='connect_boards' AND c.state<>2
        )
        SELECT link.mirror_id,link.source_id,link.too_many,c.kind,t.id,t.board_id,t.title,c.id,
               CASE c.kind WHEN 'text' THEN v.text_value WHEN 'number' THEN v.number_value::text
                   WHEN 'date' THEN to_char(v.date_value,'YYYY-MM-DD') WHEN 'status' THEN s.label END,
               s.color,COALESCE(s.is_done,false)
        FROM linked link
        LEFT JOIN board_items t ON t.id=link.target_item_id AND NOT link.too_many
          AND t.board_id=ANY($4) AND t.board_id=ANY(link.connected_board_ids) AND t.state=0
        LEFT JOIN board_groups g ON (g.board_id,g.id)=(t.board_id,t.group_id) AND g.active
        LEFT JOIN board_columns c ON g.id IS NOT NULL AND c.board_id=t.board_id
          AND c.id=link.mirror_column_ids[array_position(link.mirror_board_ids,t.board_id)]
          AND c.state<>2 AND c.kind IN ('text','number','date','status')
          AND (t.parent_item_id IS NULL OR EXISTS(SELECT 1 FROM board_items parent
               WHERE (parent.board_id,parent.id)=(t.board_id,t.parent_item_id) AND parent.state=0))
        LEFT JOIN item_cells v ON (v.board_id,v.column_id,v.item_id)=(t.board_id,c.id,t.id)
        LEFT JOIN status_labels s ON s.column_id=c.id AND s.key=COALESCE(v.value,'empty')
        WHERE c.id IS NOT NULL OR link.too_many
        ORDER BY link.mirror_id,link.source_id,link.target_item_id",
        &[&board.as_uuid(), &mirrors_ids, &item_ids, &visible_ids],
    )?;
    for row in rows {
        let Some(value) = cells.get_mut(&(row.get(0), row.get(1))) else {
            continue;
        };
        if row.get(2) {
            value.issue = Some(LINK_LIMIT.into());
            continue;
        }
        value.kind = Some(ColumnKind::read(row.get(3))?);
        value.values.push(MirroredValue {
            item_id: row.get(4),
            board_id: row.get(5),
            item_name: row.get(6),
            column_id: row.get(7),
            text: row.get(8),
            color: row.get(9),
            done: row.get(10),
        });
    }
    for ((column, _), value) in cells {
        let settings = mirrors[&column];
        value.done_only = settings.done_only;
        if value.kind == Some(ColumnKind::Number) {
            match combine_numbers(&value.values, settings.numbers) {
                Ok(result) => value.number_result = result,
                Err(issue) => value.issue = Some(issue.into()),
            }
        }
    }
    Ok(())
}

fn combine_numbers(
    values: &[MirroredValue],
    mode: MirrorNumbers,
) -> Result<Option<String>, &'static str> {
    let numbers: Vec<_> = values
        .iter()
        .filter_map(|value| value.text.as_deref())
        .map(|text| Decimal::parse(text).ok_or(PRECISION))
        .collect::<Result<_, _>>()?;
    if numbers.is_empty() {
        return Ok(None);
    }
    let result = match mode {
        MirrorNumbers::Minimum => numbers.into_iter().min_by(|a, b| a.cmp(*b)),
        MirrorNumbers::Maximum => numbers
            .into_iter()
            .reduce(|a, b| if a.cmp(b).is_lt() { b } else { a }),
        MirrorNumbers::Sum | MirrorNumbers::Average => {
            let count = numbers.len();
            let mut result = numbers
                .into_iter()
                .try_fold(Decimal::ZERO, Decimal::add)
                .map_err(|_| PRECISION)?;
            if mode == MirrorNumbers::Average {
                result = result
                    .divide(Decimal::integer(count as i128))
                    .map_err(|_| PRECISION)?;
            }
            Some(result)
        }
    };
    Ok(result.map(|number| number.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_aggregates_exact_linked_numbers_and_reports_overflow() {
        let linked = |text: Option<&str>| MirroredValue {
            item_id: Uuid::nil(),
            board_id: Uuid::nil(),
            item_name: String::new(),
            column_id: Uuid::nil(),
            text: text.map(str::to_owned),
            color: None,
            done: false,
        };
        let values = [linked(Some("0.20")), linked(None), linked(Some("-0.1"))];
        for (mode, expected) in [
            (MirrorNumbers::Sum, "0.10"),
            (MirrorNumbers::Average, "0.05"),
            (MirrorNumbers::Minimum, "-0.1"),
            (MirrorNumbers::Maximum, "0.20"),
        ] {
            assert_eq!(
                combine_numbers(&values, mode).unwrap().as_deref(),
                Some(expected)
            );
        }
        assert_eq!(
            combine_numbers(&[linked(None)], MirrorNumbers::Sum),
            Ok(None)
        );
        assert_eq!(
            combine_numbers(
                &[
                    linked(Some("79228162514264337593543950335")),
                    linked(Some("1"))
                ],
                MirrorNumbers::Sum,
            ),
            Err(PRECISION)
        );
    }
}
