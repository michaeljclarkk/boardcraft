use super::{query, unavailable};
use boardcraft_board::BoardId;
use boardcraft_mobile_edit_client::*;
use postgres::Transaction;
use uuid::Uuid;

pub(super) fn read(
    tx: &mut Transaction<'_>,
    account: Uuid,
    results: &[GlobalSearchResult],
) -> Result<Vec<SearchBoardTable>, u16> {
    let mut by_board = Vec::<(Uuid, String, Vec<Uuid>)>::new();
    for result in results
        .iter()
        .filter(|result| result.kind == SearchResultKind::Item)
    {
        let (Some(board), Some(item)) = (result.board_id, result.item_id) else {
            continue;
        };
        if let Some((_, _, items)) = by_board.iter_mut().find(|(id, ..)| *id == board) {
            items.push(item);
        } else {
            by_board.push((
                board,
                result.board_name.clone().unwrap_or_default(),
                vec![item],
            ));
        }
    }
    if by_board.is_empty() {
        return Ok(Vec::new());
    }
    let mut tables = Vec::new();
    for (id, board_name, item_ids) in by_board {
        let board = BoardId::new(id).ok_or(503u16)?;
        let projected = crate::column_cells::read_search_table(tx, board, account, &item_ids)
            .map_err(|error| error.wire().0)?;
        let rows = tx
            .query(
                "SELECT g.id,g.name,g.colour,i.id,i.title,i.revision,
                        coalesce((SELECT count(*)::int FROM item_updates u WHERE u.board_id=i.board_id AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted),0)
                 FROM board_groups g
             JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id)
             WHERE g.board_id=$1 AND i.id=ANY($2)
             ORDER BY g.position,g.id,i.position,i.id",
                &[&id, &item_ids],
            )
            .map_err(unavailable)?;
        let mut items = Vec::with_capacity(rows.len());
        let mut groups = Vec::<SearchBoardGroup>::new();
        for row in rows {
            let group_id: &str = row.get(0);
            if groups.last().is_none_or(|group| group.id != group_id) {
                groups.push(SearchBoardGroup {
                    id: group_id.into(),
                    name: row.get(1),
                    color: row.get(2),
                });
            }
            items.push(SavedItem {
                group_id: Some(group_id.into()),
                id: row.get(3),
                title: row.get(4),
                revision: row.get(5),
                parent_item_id: None,
                update_count: u32::try_from(row.get::<_, i32>(6)).unwrap_or(0),
            });
        }
        let mut labels = Vec::new();
        for column in projected
            .columns
            .iter()
            .filter(|column| column.kind == ColumnKind::Status)
        {
            let choices = boardcraft_board::columns::read_status_labels(tx, board, column.id)
                .map_err(crate::columns::status)?
                .into_iter()
                .map(|choice| StatusChoice {
                    key: choice.key,
                    label: choice.label,
                    color: choice.color,
                    state: 0,
                })
                .collect();
            labels.push(SearchStatusLabels {
                column_id: column.id,
                choices,
            });
        }
        let person_ids: Vec<String> = projected
            .cells
            .iter()
            .flat_map(|cell| match &cell.value {
                CellValue::People(Some(value)) => value.people(),
                _ => &[],
            })
            .cloned()
            .collect();
        let people = if person_ids.is_empty() {
            Vec::new()
        } else {
            tx.query(&format!("{} SELECT id::text,name FROM visible_people WHERE id::text=ANY($2) ORDER BY name,id", query::visibility()),
                &[&account,&person_ids],
            ).map_err(unavailable)?.into_iter().map(|row| SearchPersonChoice { id: row.get(0), name: row.get(1) }).collect()
        };
        tables.push(SearchBoardTable {
            board_id: id,
            board_name,
            groups,
            columns: projected.columns,
            items,
            cells: projected.cells,
            people,
            labels,
        });
    }
    Ok(tables)
}
