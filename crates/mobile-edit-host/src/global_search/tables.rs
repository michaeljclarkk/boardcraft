use super::{query, unavailable};
use boardcraft_board::BoardId;
use boardcraft_mobile_edit_client::*;
use postgres::Transaction;
use uuid::Uuid;

/// Fill the nested GraphQL fields in the same authorized snapshot as the page.
pub(super) fn enrich_columns(
    tx: &mut Transaction<'_>,
    account: Uuid,
    table: &mut serde_json::Value,
) -> Result<(), u16> {
    use serde_json::{Value, json};
    let board: Uuid = serde_json::from_value(table["board_id"].clone()).map_err(|_| 503u16)?;
    for row in tx.query("SELECT id,revision,position,active FROM board_groups WHERE board_id=$1 AND NOT deleted",&[&board]).map_err(unavailable)? {
        let id:&str=row.get(0);
        if let Some(g)=table["groups"].as_array_mut().and_then(|groups|groups.iter_mut().find(|g|g["id"]==id)){
            g["revision"]=json!(row.get::<_,i64>(1));
            g["position"]=json!(row.get::<_,i64>(2));
            g["active"]=json!(row.get::<_,bool>(3));
        }
    }
    let people = table["people"].as_array_mut().ok_or(503u16)?;
    if !people.is_empty() {
        let ids: Vec<_> = people
            .iter()
            .filter_map(|p| p["id"].as_str().map(str::to_owned))
            .collect();
        for row in tx
            .query(
                &format!(
                    "{} SELECT id::text,role FROM visible_people WHERE id::text=ANY($2)",
                    query::visibility()
                ),
                &[&account, &ids],
            )
            .map_err(unavailable)?
        {
            let id: &str = row.get(0);
            if let Some(p) = people.iter_mut().find(|p| p["id"] == id) {
                let role: &str = row.get(1);
                p["role"] = json!(role);
                p["can_assign"] = json!(role != "viewer");
            }
        }
    }
    let mut labels = std::collections::HashMap::<String, Vec<Value>>::new();
    for row in tx.query("SELECT l.column_id::text,l.key,l.label,l.color,l.position::int,l.is_done FROM status_labels l
        JOIN board_columns c ON c.id=l.column_id WHERE c.board_id=$1 AND c.state=0 ORDER BY l.position,l.key",&[&board]).map_err(unavailable)?{
        labels.entry(row.get(0)).or_default().push(json!({"id":row.get::<_,String>(1),"name":row.get::<_,String>(2),"color":row.get::<_,String>(3),"position":row.get::<_,i32>(4),"is_done":row.get::<_,bool>(5),"archived":false}));
    }
    for c in table["columns"].as_array_mut().ok_or(503u16)? {
        c["board_id"] = json!(board);
        c["name"] = c["title"].clone();
        c["is_system"] = json!(c["legacy_field"].as_str().is_some());
        c["formula_expression"] = c["formula"]["expression"].clone();
        c["formula_item_scope"] = c["formula"]["scope"].clone();
        c["mirror_settings"] = c["mirror"].clone();
        c["connected_board_ids"] = json!(
            c["connected_boards"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|b| &b["id"])
                .collect::<Vec<_>>()
        );
        c["allow_multiple_connections"] = json!(
            c["connection_config"]["allow_multiple"]
                .as_bool()
                .unwrap_or(false)
        );
        if let Some(values) = labels.remove(c["id"].as_str().unwrap_or_default()) {
            if values.iter().any(|v| v["id"] == "empty") {
                c["default_label_id"] = json!("empty")
            }
            c["labels"] = Value::Array(values);
        }
        if let Some(options) = c.get_mut("labels").and_then(Value::as_array_mut) {
            for option in options {
                option["state"] = json!(if option["archived"] == true {
                    "archived"
                } else {
                    "active"
                });
            }
        }
        if let Some(weights) = c
            .get_mut("progress_tracking")
            .and_then(|p| p.get_mut("sources"))
            .and_then(Value::as_array_mut)
        {
            for w in weights {
                w["percent"] = json!(w["basis_points"].as_f64().unwrap_or_default() / 100.0)
            }
        }
    }
    Ok(())
}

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
                "SELECT g.id,g.name,g.colour,i.id,i.title,i.revision,i.parent_item_id,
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
                parent_item_id: row.get(6),
                update_count: u32::try_from(row.get::<_, i32>(7)).unwrap_or(0),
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

/// Read the remaining WorkItem fields in the same authorized search snapshot.
/// Only ids already selected by the search may join to audit or update rows.
pub(crate) fn enrich_items(
    tx: &mut Transaction<'_>,
    table: &mut serde_json::Value,
) -> Result<(), u16> {
    let board: Uuid = serde_json::from_value(table["board_id"].clone()).map_err(|_| 503u16)?;
    let items = table["items"].as_array_mut().ok_or(503u16)?;
    let ids = items
        .iter()
        .map(|item| serde_json::from_value::<Uuid>(item["id"].clone()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| 503u16)?;
    if ids.is_empty() {
        return Ok(());
    }
    let rows = tx.query(
        r#"WITH ranks AS (
            SELECT i.id,
               row_number() OVER (PARTITION BY i.group_id,i.parent_item_id ORDER BY i.position,i.created_at,i.id)::int AS gn,
               count(*) OVER (PARTITION BY i.group_id,i.parent_item_id)::int AS gs,
               row_number() OVER (PARTITION BY i.parent_item_id ORDER BY g.position,g.id,i.position,i.created_at,i.id)::int AS bn,
               count(*) OVER (PARTITION BY i.parent_item_id)::int AS bs
            FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
            WHERE i.board_id=$1 AND i.state=0 AND g.active AND NOT g.deleted
              AND (i.parent_item_id IS NULL OR EXISTS (SELECT FROM board_items p WHERE p.board_id=$1 AND p.id=i.parent_item_id AND p.state=0))
        )
        SELECT i.id,i.source_id,i.state::int,i.created_by::text,
               to_char(i.created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
               coalesce(a.actor_id,i.created_by)::text,
               to_char(coalesce(a.occurred_at,i.created_at) AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
               (SELECT count(*)::int FROM board_items child WHERE child.board_id=i.board_id AND child.parent_item_id=i.id AND child.state=0),
               r.gn,r.gs,r.bn,r.bs
        FROM board_items i LEFT JOIN ranks r ON r.id=i.id
        LEFT JOIN LATERAL (SELECT actor_id,occurred_at FROM item_activity a WHERE a.board_id=i.board_id
            AND a.item_id=i.id AND a.occurred_at>=i.created_at ORDER BY occurred_at DESC,id DESC LIMIT 1) a ON true
        WHERE i.board_id=$1 AND i.id=ANY($2) ORDER BY array_position($2,i.id)"#,
        &[&board,&ids],
    ).map_err(unavailable)?;
    if rows.len() != items.len() {
        return Err(503);
    }
    let mut tasks = std::collections::HashMap::<Uuid, (usize, usize)>::new();
    for row in tx
        .query(
            "SELECT p.item_id,p.rendered_html FROM item_updates p WHERE p.board_id=$1 AND p.item_id=ANY($2)
             AND NOT p.deleted AND (p.rendered_html LIKE '%taskItem%' OR p.rendered_html LIKE '%checklist_task%')
             AND (p.parent_id IS NULL OR EXISTS (
                 SELECT FROM item_updates root WHERE root.board_id=p.board_id AND root.item_id=p.item_id
                 AND root.id=p.parent_id AND root.parent_id IS NULL AND NOT root.deleted))",
            &[&board, &ids],
        )
        .map_err(unavailable)?
    {
        let entry = tasks.entry(row.get(0)).or_default();
        let html: &str = row.get(1);
        // The conversation renderer canonicalizes tags and attributes. Count
        // checked flags only on the task's own li, never on its descendants.
        for attributes in html.split("<li ").skip(1).filter_map(|s| s.split_once('>').map(|(attrs,_)|attrs)) {
            let classes = attributes.split_once("class=\"").and_then(|(_,s)|s.split_once('"')).map_or("",|(class,_)|class);
            if attributes.contains(r#"data-type="taskItem""#) || classes.split_whitespace().any(|c|c=="checklist_task") {
                entry.0+=1;
                entry.1+=usize::from(attributes.contains(r#"data-checked="true""#) || classes.split_whitespace().any(|c|c=="is_checked"));
            }
        }
    }
    for (item, row) in items.iter_mut().zip(rows) {
        let id: Uuid = row.get(0);
        let (total, completed) = tasks.get(&id).copied().unwrap_or_default();
        item["source_id"] = row.get::<_, Option<String>>(1).into();
        item["state"] = row.get::<_, i32>(2).into();
        item["creation_actor"] = row.get::<_, Option<String>>(3).unwrap_or_default().into();
        item["created_at"] = row.get::<_, Option<String>>(4).into();
        item["last_actor"] = row.get::<_, Option<String>>(5).unwrap_or_default().into();
        item["last_at"] = row.get::<_, Option<String>>(6).into();
        item["subitem_count"] = row.get::<_, i32>(7).into();
        item["checklist_total"] = total.into();
        item["checklist_completed"] = completed.into();
        if let Some(group_number) = row.get::<_, Option<i32>>(8) {
            item["auto_number"] = serde_json::json!({"id":id,"group_number":group_number,"group_size":row.get::<_,i32>(9),
                "board_number":row.get::<_,i32>(10),"board_size":row.get::<_,i32>(11)});
        }
    }
    Ok(())
}
