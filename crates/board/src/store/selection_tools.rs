use super::{BoardId, ReorderError, reorder::lock_board};
use postgres::Transaction;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const LIMIT: usize = 10_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnMapping {
    pub source_column_id: Uuid,
    pub target_column_id: Option<Uuid>,
}

#[derive(Serialize)]
pub enum SelectionTool<'a> {
    Duplicate,
    ConvertToItem(&'a str),
    ConvertToSubitem(Uuid),
    Transfer {
        board: Uuid,
        group: &'a str,
        mappings: &'a [ColumnMapping],
    },
}

pub struct SelectionChange<'a> {
    pub operation: Uuid,
    pub board_revision: i64,
    pub items: &'a [(Uuid, i64)],
    pub tool: SelectionTool<'a>,
}

pub struct SelectionReceipt<'a> {
    pub operation: Uuid,
    pub actor: Uuid,
    pub board: BoardId,
    pub board_revision: i64,
    pub selected_ids: &'a [Uuid],
    pub selected_revisions: &'a [i64],
    pub selection_payload: &'a str,
    pub affected_ids: &'a [Uuid],
}

#[derive(Debug)]
pub enum SelectionToolError {
    Order(ReorderError),
    Rejected(&'static str),
}

impl From<ReorderError> for SelectionToolError {
    fn from(error: ReorderError) -> Self {
        Self::Order(error)
    }
}

impl From<postgres::Error> for SelectionToolError {
    fn from(error: postgres::Error) -> Self {
        Self::Order(error.into())
    }
}

type Result<T> = std::result::Result<T, SelectionToolError>;

/// Record one selection operation receipt without changing the result of a replay.
pub fn record_selection_receipt(
    tx: &mut Transaction<'_>,
    receipt: &SelectionReceipt<'_>,
) -> std::result::Result<bool, postgres::Error> {
    Ok(tx.execute(
        "INSERT INTO group_reorder_receipts
         (operation_id,actor_id,board_id,board_revision,selected_ids,selected_revisions,
          selection_payload,affected_ids,group_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'selection') ON CONFLICT DO NOTHING",
        &[
            &receipt.operation,
            &receipt.actor,
            &receipt.board.as_uuid(),
            &receipt.board_revision,
            &receipt.selected_ids,
            &receipt.selected_revisions,
            &receipt.selection_payload,
            &receipt.affected_ids,
        ],
    )? == 1)
}

/// Move the update records of items whose board ownership just transferred.
pub fn rehome_transferred_items(
    tx: &mut Transaction<'_>,
    source: BoardId,
    destination: BoardId,
    items: &[Uuid],
) -> std::result::Result<(u64, u64), postgres::Error> {
    let updates = tx.execute(
        "UPDATE item_updates SET board_id=$1 WHERE board_id=$2 AND item_id=ANY($3)",
        &[&destination.as_uuid(), &source.as_uuid(), &items],
    )?;
    let scheduled = tx.execute(
        "UPDATE scheduled_updates SET board_id=$1 WHERE board_id=$2 AND item_id=ANY($3)",
        &[&destination.as_uuid(), &source.as_uuid(), &items],
    )?;
    Ok((updates, scheduled))
}

/// Returns the selected IDs for the receipt and all rows newly transferred.
pub fn change_selection(
    tx: &mut Transaction<'_>,
    actor: Uuid,
    source: BoardId,
    command: &SelectionChange<'_>,
) -> Result<(Vec<Uuid>, Vec<Uuid>)> {
    let (ids, revisions): (Vec<_>, Vec<_>) = command.items.iter().copied().unzip();
    let selected: HashSet<_> = ids.iter().copied().collect();
    if command.operation.is_nil()
        || !(1..=LIMIT).contains(&ids.len())
        || selected.len() != ids.len()
        || selected.contains(&Uuid::nil())
    {
        return Err(ReorderError::Invalid.into());
    }
    let destination = match command.tool {
        SelectionTool::Transfer { board, .. } => {
            BoardId::new(board).ok_or(ReorderError::Invalid)?
        }
        _ => source,
    };
    let mut boards = [source, destination];
    boards.sort_by_key(|board| board.as_uuid());
    let mut revision = 0;
    for (index, board) in boards.into_iter().enumerate() {
        if index == 1 && source.as_uuid() == destination.as_uuid() {
            break;
        }
        let current = lock_board(tx, board)?;
        if board.as_uuid() == source.as_uuid() {
            revision = current;
        }
    }
    let payload = serde_json::to_string(&command.tool).expect("serializable selection command");
    let args: &[&(dyn postgres::types::ToSql + Sync)] = &[
        &command.operation,
        &actor,
        &source.as_uuid(),
        &command.board_revision,
        &ids,
        &revisions,
        &payload,
    ];
    if let Some(receipt) = tx.query_opt(
        "SELECT (actor_id,board_id,board_revision,selected_ids,selected_revisions,selection_payload)
                IS NOT DISTINCT FROM ($2,$3,$4,$5,$6,$7), affected_ids
         FROM group_reorder_receipts WHERE operation_id=$1",
        args,
    )? {
        return if receipt.get(0) {
            Ok((receipt.get(1), Vec::new()))
        } else {
            Err(ReorderError::Conflict.into())
        };
    }
    if revision != command.board_revision {
        return Err(ReorderError::Conflict.into());
    }
    let rows = tx.query(
        "SELECT i.id,i.revision,i.parent_item_id
         FROM unnest($2::uuid[]) WITH ORDINALITY AS requested(id,n)
         JOIN board_items i ON i.id=requested.id AND i.board_id=$1 AND i.state=0
         JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active
         WHERE i.parent_item_id IS NULL OR EXISTS (
             SELECT 1 FROM board_items p WHERE p.id=i.parent_item_id AND p.state=0)
         ORDER BY requested.n FOR UPDATE OF i",
        &[&source.as_uuid(), &ids],
    )?;
    if rows.len() != ids.len() {
        return Err(ReorderError::Missing.into());
    }
    if rows
        .iter()
        .zip(&revisions)
        .any(|(row, rev)| row.get::<_, i64>(1) != *rev)
    {
        return Err(ReorderError::Conflict.into());
    }
    let roots: Vec<Uuid> = rows
        .iter()
        .filter(|row| {
            !row.get::<_, Option<Uuid>>(2)
                .is_some_and(|id| selected.contains(&id))
        })
        .map(|row| row.get(0))
        .collect();
    let children: Vec<Uuid> = tx
        .query(
            "SELECT id FROM board_items WHERE board_id=$1 AND parent_item_id=ANY($2)
         ORDER BY position,created_at,id LIMIT 10001 FOR UPDATE",
            &[&source.as_uuid(), &roots],
        )?
        .iter()
        .map(|row| row.get(0))
        .collect();
    if children.len() > LIMIT {
        return Err(ReorderError::TooLarge.into());
    }
    let all_rows: Vec<Uuid> = roots.iter().chain(&children).copied().collect();
    let mut transferred = Vec::new();
    let affected = match command.tool {
        SelectionTool::Duplicate => duplicate(tx, source, actor, &ids, &all_rows)?,
        SelectionTool::ConvertToItem(group) => {
            require_group(tx, source, group)?;
            // Boardcraft keeps the group's current position when promoting a subitem.
            tx.execute(
                "UPDATE board_items SET parent_item_id=NULL,revision=revision+1
                 WHERE id=ANY($1)",
                &[&roots],
            )?;
            ids.clone()
        }
        SelectionTool::ConvertToSubitem(parent) => {
            if selected.contains(&parent) {
                return Err(SelectionToolError::Rejected("selection_parent"));
            }
            if !children.is_empty() {
                return Err(SelectionToolError::Rejected("selection_nested"));
            }
            let parent_id = parent;
            let parent = tx
                .query_opt(
                    "SELECT i.group_id FROM board_items i JOIN board_groups g
                 ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active
                 WHERE i.board_id=$1 AND i.id=$2 AND i.parent_item_id IS NULL AND i.state=0
                 FOR UPDATE OF i",
                    &[&source.as_uuid(), &parent],
                )?
                .ok_or(SelectionToolError::Rejected("selection_parent"))?;
            let group: String = parent.get(0);
            tx.execute(
                "UPDATE board_items SET parent_item_id=$2,group_id=$3,
                 group_revision=revision+1,revision=revision+1 WHERE id=ANY($1)",
                &[&roots, &parent_id, &group],
            )?;
            ids.clone()
        }
        SelectionTool::Transfer {
            group, mappings, ..
        } => {
            require_group(tx, destination, group)?;
            transfer(tx, source, destination, group, &roots, &all_rows, mappings)?;
            transferred = all_rows;
            ids.clone()
        }
    };
    if !record_selection_receipt(
        tx,
        &SelectionReceipt {
            operation: command.operation,
            actor,
            board: source,
            board_revision: command.board_revision,
            selected_ids: &ids,
            selected_revisions: &revisions,
            selection_payload: &payload,
            affected_ids: &affected,
        },
    )? {
        return Err(ReorderError::Conflict.into());
    }
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=ANY($1)",
        &[&[source.as_uuid(), destination.as_uuid()].as_slice()],
    )?;
    Ok((affected, transferred))
}

fn require_group(tx: &mut Transaction<'_>, board: BoardId, group: &str) -> Result<()> {
    tx.query_opt(
        "SELECT id FROM board_groups WHERE board_id=$1 AND id=$2 AND active FOR SHARE",
        &[&board.as_uuid(), &group],
    )?
    .ok_or(SelectionToolError::Rejected("selection_group"))?;
    Ok(())
}

fn duplicate(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    selected: &[Uuid],
    ids: &[Uuid],
) -> Result<Vec<Uuid>> {
    let copies: Vec<_> = ids.iter().map(|_| Uuid::new_v4()).collect();
    tx.execute(
        "WITH copies AS (SELECT * FROM unnest($2::uuid[],$3::uuid[]) WITH ORDINALITY AS m(id,copy,n)),
         ordered AS (
             SELECT i.*,m.copy,coalesce(p.copy,i.parent_item_id) AS copy_parent,
                    row_number() OVER (PARTITION BY i.group_id ORDER BY m.n) AS next
             FROM copies m JOIN board_items i ON i.id=m.id
             LEFT JOIN copies p ON p.id=i.parent_item_id
         )
         INSERT INTO board_items(id,board_id,group_id,title,position,parent_item_id,state,
                                 created_by,creation_title,creation_group_id)
         SELECT i.copy,$1,i.group_id,i.title,
                coalesce((SELECT max(s.position) FROM board_items s
                          WHERE s.board_id=$1 AND s.group_id=i.group_id),-1)+i.next,
                i.copy_parent,i.state,$4,i.title,i.group_id
         FROM ordered i",
        &[&board.as_uuid(), &ids, &copies, &actor],
    )?;
    tx.execute(
        "INSERT INTO item_cells
         SELECT (jsonb_populate_record(NULL::item_cells,
             to_jsonb(cell)||jsonb_build_object('item_id',m.copy,'revision',1))).*
         FROM item_cells cell
         JOIN unnest($1::uuid[],$2::uuid[]) AS m(id,copy) ON m.id=cell.item_id",
        &[&ids, &copies],
    )?;
    tx.execute(
        "INSERT INTO item_connections(board_id,column_id,item_id,target_item_id)
         SELECT c.board_id,c.column_id,m.copy,c.target_item_id FROM item_connections c
         JOIN unnest($1::uuid[],$2::uuid[]) AS m(id,copy) ON m.id=c.item_id",
        &[&ids, &copies],
    )?;
    tx.execute(
        "INSERT INTO item_connection_overrides(board_id,column_id,item_id)
         SELECT c.board_id,c.column_id,m.copy FROM item_connection_overrides c
         JOIN unnest($1::uuid[],$2::uuid[]) AS m(id,copy) ON m.id=c.item_id",
        &[&ids, &copies],
    )?;
    // A Files cell owns its attachments. Each duplicated item gets independent
    // file identities; the same board columns remain the cell membership.
    tx.execute(
        "INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,
             owner_id,name,size,content_type,content,created_at,deleted,post_id,
             content_purged_at)
         SELECT gen_random_uuid(),f.board_id,m.copy,f.column_id,f.original_column_id,
             f.owner_id,f.name,f.size,f.content_type,f.content,f.created_at,f.deleted,
             f.post_id,f.content_purged_at
         FROM column_files f
         JOIN unnest($1::uuid[],$2::uuid[]) AS m(id,copy) ON m.id=f.item_id
         WHERE f.column_id IS NOT NULL",
        &[&ids, &copies],
    )?;
    let copies: HashMap<_, _> = ids.iter().copied().zip(copies).collect();
    Ok(selected.iter().map(|id| copies[id]).collect())
}

struct TransferColumns {
    source_ids: Vec<Uuid>,
    target_ids: Vec<Uuid>,
}

fn transfer(
    tx: &mut Transaction<'_>,
    source: BoardId,
    destination: BoardId,
    group: &str,
    roots: &[Uuid],
    items: &[Uuid],
    mappings: &[ColumnMapping],
) -> Result<()> {
    if source.as_uuid() == destination.as_uuid() {
        return Err(ReorderError::Invalid.into());
    }
    if tx.query_one(
        "SELECT EXISTS (SELECT 1 FROM board_columns WHERE board_id=$1 AND kind='formula' AND state=0)",
        &[&source.as_uuid()],
    )?.get::<_, bool>(0) {
        return Err(SelectionToolError::Rejected("selection_map_formula"));
    }
    if tx.query_one(
        "SELECT EXISTS (SELECT 1 FROM item_connections e JOIN board_columns c ON c.id=e.column_id
         WHERE e.item_id=ANY($1) OR (c.kind='dependency' AND e.target_item_id=ANY($1)))",
        &[&items],
    )?.get::<_, bool>(0) {
        return Err(SelectionToolError::Rejected("selection_map_connections"));
    }
    let columns = map_columns(tx, source, destination, mappings)?;
    let source_ids = &columns.source_ids;
    let target_ids = &columns.target_ids;
    tx.batch_execute(
        "SET CONSTRAINTS board_items_parent,status_cells_board_id_item_id_fkey,
         item_field_revisions_board_id_item_id_fkey,column_files_board_id_item_id_fkey,
         item_connection_overrides_board_id_item_id_fkey,time_tracking_sessions_board_id_item_id_fkey DEFERRED",
    )?;
    tx.execute(
        "WITH move_rows AS (
             SELECT id,n FROM unnest($4::uuid[]) WITH ORDINALITY AS r(id,n)
         ), tail AS (
             SELECT coalesce(max(position),-1) AS position FROM board_items WHERE board_id=$1 AND group_id=$2
         )
         UPDATE board_items i SET board_id=$1,group_id=$2,position=tail.position+r.n,
         parent_item_id=CASE WHEN i.id=ANY($3) THEN NULL ELSE i.parent_item_id END,
         revision=i.revision+1,group_revision=i.revision+1,position_revision=i.revision+1
         FROM move_rows r,tail WHERE i.id=r.id",
        &[&destination.as_uuid(), &group, &roots, &items],
    )?;
    tx.execute(
        "UPDATE item_field_revisions f SET board_id=$1,revision=i.revision
         FROM board_items i WHERE i.id=f.item_id AND i.id=ANY($2)",
        &[&destination.as_uuid(), &items],
    )?;
    tx.execute(
        "UPDATE item_field_revisions f SET field='cell:'||m.destination::text
         FROM unnest($1::uuid[],$2::uuid[]) m(source,destination)
         WHERE f.field='cell:'||m.source::text AND f.item_id=ANY($3)",
        &[&source_ids, &target_ids, &items],
    )?;
    for table in ["item_connection_overrides", "time_tracking_sessions"] {
        tx.execute(
            &format!(
                "UPDATE {table} t SET board_id=$1,column_id=m.destination
                 FROM unnest($2::uuid[],$3::uuid[]) m(source,destination)
                 WHERE t.column_id=m.source AND t.item_id=ANY($4)"
            ),
            &[&destination.as_uuid(), &source_ids, &target_ids, &items],
        )?;
    }
    tx.execute(
        "WITH mappings AS (SELECT * FROM unnest($2::uuid[],$3::uuid[]) m(source,destination))
         UPDATE column_files f SET board_id=$1,original_column_id=m.destination,
         column_id=(SELECT destination FROM mappings WHERE source=f.column_id)
         FROM mappings m WHERE f.original_column_id=m.source AND f.item_id=ANY($4)",
        &[&destination.as_uuid(), &source_ids, &target_ids, &items],
    )?;
    for (&before, &after) in source_ids.iter().zip(target_ids) {
        let labels = mapped_labels(tx, before, after)?;
        let labels = serde_json::to_string(&labels).expect("serializable labels");
        if tx
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM item_cells WHERE column_id=$1 AND item_id=ANY($2)
             AND ((value IS NOT NULL AND NOT ($3::text::jsonb ? value))
               OR (kind='dropdown' AND EXISTS (
                 SELECT 1 FROM unnest(label_ids) opt WHERE NOT ($3::text::jsonb ? opt)))))",
                &[&before, &items, &labels],
            )?
            .get::<_, bool>(0)
        {
            return Err(SelectionToolError::Rejected("selection_map_labels"));
        }
        tx.execute(
            "UPDATE item_cells SET board_id=$1,column_id=$2,
             value=CASE WHEN value IS NULL THEN NULL ELSE ($5::text::jsonb)->>value END,
             label_ids=CASE WHEN kind='dropdown' AND label_ids IS NOT NULL THEN
                ARRAY(SELECT ($5::text::jsonb)->>opt FROM unnest(label_ids) WITH ORDINALITY x(opt,n) ORDER BY n)
                ELSE label_ids END
             WHERE column_id=$3 AND item_id=ANY($4)",
            &[&destination.as_uuid(), &after, &before, &items, &labels],
        )?;
    }
    Ok(())
}

fn map_columns(
    tx: &mut Transaction<'_>,
    source: BoardId,
    destination: BoardId,
    mappings: &[ColumnMapping],
) -> Result<TransferColumns> {
    use SelectionToolError::Rejected;
    let definitions = tx.query(
        "SELECT id,kind,state FROM board_columns WHERE board_id=$1 ORDER BY position,id",
        &[&source.as_uuid()],
    )?;
    let by_source: HashMap<_, _> = mappings
        .iter()
        .map(|mapping| (mapping.source_column_id, mapping.target_column_id))
        .collect();
    if definitions.len() != by_source.len() || by_source.len() != mappings.len() {
        return Err(Rejected("selection_map_all"));
    }
    let mut destination_columns: HashMap<Uuid, (String, i16)> = tx
        .query(
            "SELECT id,kind,state FROM board_columns WHERE board_id=$1",
            &[&destination.as_uuid()],
        )?
        .iter()
        .map(|row| (row.get(0), (row.get(1), row.get(2))))
        .collect();
    let mut used = HashSet::new();
    let mut created = Vec::new();
    let mut all = TransferColumns {
        source_ids: Vec::new(),
        target_ids: Vec::new(),
    };
    for column in definitions {
        let id = column.get(0);
        let kind: String = column.get(1);
        let state: i16 = column.get(2);
        let target = match by_source.get(&id).ok_or(Rejected("selection_map_all"))? {
            Some(target) => {
                if !destination_columns
                    .get(target)
                    .is_some_and(|(other, target_state)| *target_state == 0 && *other == kind)
                {
                    return Err(Rejected("selection_map_type"));
                }
                *target
            }
            None => {
                if kind == "dependency"
                    && state < 2
                    && destination_columns
                        .values()
                        .any(|(other, state)| other == "dependency" && *state < 2)
                {
                    return Err(Rejected("selection_map_dependency"));
                }
                let target = Uuid::new_v4();
                created.push((id, target));
                destination_columns.insert(target, (kind, state));
                target
            }
        };
        if !used.insert(target) {
            return Err(Rejected("selection_map_repeat"));
        }
        all.source_ids.push(id);
        all.target_ids.push(target);
    }
    if destination_columns
        .values()
        .filter(|(_, state)| *state == 0)
        .count()
        > 200
    {
        return Err(Rejected("selection_map_column_limit"));
    }
    for (before, after) in created {
        tx.execute(
            "WITH mappings AS (SELECT * FROM unnest($4::uuid[],$5::uuid[]) m(source,destination))
             INSERT INTO board_columns SELECT (jsonb_populate_record(NULL::board_columns,
                 to_jsonb(c)||jsonb_build_object(
                     'id',$2::uuid,'board_id',$3::uuid,'revision',1,
                     'position',coalesce((SELECT max(position) FROM board_columns WHERE board_id=$3),-1)+1,
                     'connected_board_ids',CASE WHEN c.kind='dependency' THEN ARRAY[$3::uuid] ELSE c.connected_board_ids END,
                     'progress_sources',ARRAY(
                         SELECT m.destination FROM unnest(c.progress_sources) WITH ORDINALITY s(id,n)
                         JOIN mappings m ON m.source=s.id ORDER BY s.n),
                     'mirror_connection_column_id',(SELECT destination FROM mappings WHERE source=c.mirror_connection_column_id),
                     'extraction_source_column_id',(SELECT destination FROM mappings WHERE source=c.extraction_source_column_id)
                 ))).*
             FROM board_columns c WHERE c.id=$1",
            &[&before, &after, &destination.as_uuid(), &all.source_ids, &all.target_ids],
        )?;
        tx.execute("DELETE FROM status_labels WHERE column_id=$1", &[&after])?;
        tx.execute(
            "INSERT INTO status_labels (column_id,key,label,color,position,is_done,state)
             SELECT $2,key,label,color,position,is_done,state FROM status_labels WHERE column_id=$1",
            &[&before, &after],
        )?;
        tx.execute(
            "INSERT INTO dropdown_options (column_id,id,name,color,position,archived)
             SELECT $2,id,name,color,position,archived FROM dropdown_options WHERE column_id=$1",
            &[&before, &after],
        )?;
    }
    Ok(all)
}

fn mapped_labels(
    tx: &mut Transaction<'_>,
    source: Uuid,
    target: Uuid,
) -> Result<HashMap<String, String>> {
    let kind: String = tx
        .query_one("SELECT kind FROM board_columns WHERE id=$1", &[&source])?
        .get(0);
    let (read, insert) = match kind.as_str() {
        "status" => (
            "SELECT key,label,color,position,state,is_done FROM status_labels WHERE column_id=$1 ORDER BY position,key",
            "INSERT INTO status_labels(column_id,key,label,color,position,state,is_done) VALUES($1,$2,$3,$4,$5,$6,$7)",
        ),
        "dropdown" => (
            "SELECT id,name,color,position,archived::int::smallint,false FROM dropdown_options WHERE column_id=$1 ORDER BY position,id",
            "INSERT INTO dropdown_options(column_id,id,name,color,position,archived) VALUES($1,$2,$3,$4,$5,$6::smallint<>0)",
        ),
        _ => return Ok(HashMap::new()),
    };
    struct Label {
        key: String,
        name: String,
        color: String,
        position: i16,
        state: i16,
        done: bool,
    }
    let rows = |rows: Vec<postgres::Row>| {
        rows.into_iter()
            .map(|r| Label {
                key: r.get(0),
                name: r.get(1),
                color: r.get(2),
                position: r.get(3),
                state: r.get(4),
                done: r.get(5),
            })
            .collect::<Vec<_>>()
    };
    let input = rows(tx.query(read, &[&source])?);
    let mut output = rows(tx.query(read, &[&target])?);
    let current_label_count = output.len();
    let mut position = output
        .iter()
        .map(|label| label.position)
        .max()
        .unwrap_or(-1);
    let mut mappings = HashMap::new();
    for label in input {
        let existing = output
            .iter()
            .find(|other| other.key == label.key && other.name == label.name)
            .or_else(|| {
                output
                    .iter()
                    .find(|other| other.name == label.name && other.state == label.state)
            });
        if let Some(existing) = existing {
            mappings.insert(label.key, existing.key.clone());
            continue;
        }
        if output.len() >= 250 {
            return Err(SelectionToolError::Rejected("selection_map_label_limit"));
        }
        position = position
            .checked_add(1)
            .ok_or(SelectionToolError::Rejected("selection_map_label_limit"))?;
        let key = Uuid::new_v4().simple().to_string();
        let mut params: Vec<&(dyn postgres::types::ToSql + Sync)> = vec![
            &target,
            &key,
            &label.name,
            &label.color,
            &position,
            &label.state,
        ];
        if kind == "status" {
            params.push(&label.done);
        }
        tx.execute(insert, &params)?;
        mappings.insert(label.key, key.clone());
        output.push(Label {
            key,
            position,
            ..label
        });
    }
    if output.len() != current_label_count {
        tx.execute(
            "UPDATE board_columns SET revision=revision+1 WHERE id=$1",
            &[&target],
        )?;
    }
    Ok(mappings)
}

pub fn export_selection(
    tx: &mut Transaction<'_>,
    board: BoardId,
    selected: &[Uuid],
    person_names: &HashMap<String, String>,
) -> Result<Vec<u8>> {
    export_rows(tx, board, selected, person_names, None)
}

pub fn export_board_file(
    tx: &mut Transaction<'_>,
    board: BoardId,
    person_names: &HashMap<String, String>,
    excel: bool,
) -> Result<Vec<u8>> {
    export_rows(tx, board, &[], person_names, Some(excel))
}

fn export_rows(
    tx: &mut Transaction<'_>,
    board: BoardId,
    selected: &[Uuid],
    person_names: &HashMap<String, String>,
    whole_board: Option<bool>,
) -> Result<Vec<u8>> {
    if (whole_board.is_none() && !(1..=LIMIT).contains(&selected.len()))
        || selected.iter().collect::<HashSet<_>>().len() != selected.len()
    {
        return Err(SelectionToolError::Rejected(
            "Select 1–10,000 distinct items to export.",
        ));
    }
    let rows = tx.query(
        "SELECT i.id,i.parent_item_id,i.title,g.name,i.state
         FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
         WHERE i.board_id=$1 AND (($3 AND i.state=0 AND g.active AND NOT g.deleted)
             OR i.id=ANY($2) OR i.parent_item_id=ANY($2))
         ORDER BY CASE WHEN $3 THEN g.position END, CASE WHEN $3 THEN i.position END,
             i.created_at NULLS FIRST,i.id",
        &[&board.as_uuid(), &selected, &whole_board.is_some()],
    )?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.get(0)).collect();
    let found: HashSet<_> = ids.iter().copied().collect();
    if !selected.iter().all(|id| found.contains(id))
        || (whole_board.is_none() && rows.len() > selected.len() + LIMIT)
    {
        return Err(SelectionToolError::Rejected(
            "Every selected item must belong to this board, with at most 10,000 contained subitems.",
        ));
    }
    let columns: Vec<(Uuid, String)> = tx
        .query(
            "SELECT id,title FROM board_columns WHERE board_id=$1 AND (NOT $2 OR state=0) ORDER BY position,id",
            &[&board.as_uuid(), &whole_board.is_some()],
        )?
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let mut values: HashMap<(Uuid, Uuid), String> = tx.query(
        "SELECT v.item_id,v.column_id,
             CASE WHEN v.value IS NOT NULL THEN coalesce(s.label,v.value)
                  WHEN v.kind='dropdown' THEN (
                     SELECT string_agg(coalesce(o.name,x.key),'; ' ORDER BY x.n)
                     FROM unnest(v.label_ids) WITH ORDINALITY x(key,n)
                     LEFT JOIN dropdown_options o ON o.column_id=v.column_id AND o.id=x.key)
                  WHEN v.kind='tags' THEN (SELECT string_agg(tag,'; ' ORDER BY tag COLLATE \"C\") FROM unnest(v.label_ids) tag)
                  WHEN v.kind='doc' THEN concat_ws('; ',coalesce(v.link_text,''),coalesce(v.text_value,''))
                  WHEN v.link_url IS NOT NULL THEN concat_ws('; ',v.link_url,coalesce(v.link_text,''))
                  WHEN v.location_address IS NOT NULL THEN concat_ws('; ',v.location_address,v.location_latitude,v.location_longitude)
                  WHEN v.text_value IS NOT NULL THEN concat_ws('; ',v.text_value,v.link_text)
                  WHEN v.date_value IS NOT NULL THEN concat_ws('; ',v.date_value,to_char(v.time_value,'HH24:MI:SS'))
                  WHEN v.timeline_start IS NOT NULL THEN concat_ws('; ',v.timeline_start,v.timeline_end)
                  ELSE coalesce(v.checked_value::text,v.number_value::text)
             END, v.people
         FROM item_cells v LEFT JOIN status_labels s ON (s.column_id,s.key)=(v.column_id,v.value)
         WHERE v.board_id=$1 AND v.item_id=ANY($2)",
        &[&board.as_uuid(), &ids],
    )?.into_iter().map(|row| {
        let people: Option<Vec<String>> = row.get(3);
        let value = match people.filter(|people| !people.is_empty()) {
            Some(people) => people.iter()
                .map(|id| person_names.get(id).unwrap_or(id).as_str())
                .collect::<Vec<_>>().join("; "),
            None => row.get::<_, Option<String>>(2).unwrap_or_default(),
        };
        ((row.get(0), row.get(1)), value)
    }).collect();
    let files = tx.query(
        "SELECT item_id,column_id,id,name FROM column_files
         WHERE board_id=$1 AND item_id=ANY($2) AND column_id IS NOT NULL AND NOT deleted
         ORDER BY created_at,id LIMIT 20001",
        &[&board.as_uuid(), &ids],
    )?;
    if files.len() > 20_000 {
        return Err(SelectionToolError::Rejected(
            "Export a smaller selection with at most 20,000 column files so every file reference is preserved.",
        ));
    }
    for file in files {
        let value = values.entry((file.get(0), file.get(1))).or_default();
        if !value.is_empty() {
            value.push_str("; ");
        }
        let name: String = file.get(3);
        let id: Uuid = file.get(2);
        value.push_str(&format!("{name} (/api/files/{id})"));
    }
    for links in tx.query(
        "SELECT e.item_id,e.column_id,count(*),string_agg(i.title,'; ' ORDER BY i.title,i.id)
         FROM item_connections e JOIN board_items i ON i.id=e.target_item_id
         WHERE e.board_id=$1 AND e.item_id=ANY($2) GROUP BY e.item_id,e.column_id",
        &[&board.as_uuid(), &ids],
    )? {
        if links.get::<_, i64>(2) > 100 {
            return Err(SelectionToolError::Rejected(
                "This selection has an imported connection cell with more than 100 links. Export its retained source inventory separately so links are not truncated.",
            ));
        }
        values.insert((links.get(0), links.get(1)), links.get(3));
    }
    super::columns::append_export_calculations(tx, board, &ids, &mut values)?;
    let mut csv = String::from("\u{feff}");
    let mut sheet = Vec::new();
    let mut write_row = |fields: Vec<&str>| {
        if whole_board == Some(true) {
            sheet.push(fields.into_iter().map(str::to_owned).collect::<Vec<_>>());
        } else {
            csv_row(&mut csv, fields);
        }
    };
    write_row(
        ["Item ID", "Parent item ID", "Name", "Group", "State"]
            .into_iter()
            .chain(columns.iter().map(|(_, name)| name.as_str()))
            .collect(),
    );
    for row in rows {
        let id: Uuid = row.get(0);
        let parent: Option<Uuid> = row.get(1);
        let state = match row.get::<_, i32>(4) {
            0 => "Active",
            1 => "Archived",
            _ => "Deleted",
        };
        let fixed = [
            id.to_string(),
            parent.map(|id| id.to_string()).unwrap_or_default(),
            row.get(2),
            row.get(3),
            state.to_owned(),
        ];
        write_row(
            fixed
                .iter()
                .map(String::as_str)
                .chain(
                    columns
                        .iter()
                        .map(|(column, _)| values.get(&(id, *column)).map_or("", String::as_str)),
                )
                .collect(),
        );
    }
    if whole_board == Some(true) {
        return crate::history::search_workbook(&[("Board".to_owned(), sheet)])
            .map_err(|_| SelectionToolError::Rejected("Could not create the Excel workbook."));
    }
    Ok(csv.into_bytes())
}

fn csv_row<'a>(csv: &mut String, fields: impl IntoIterator<Item = &'a str>) {
    for (index, value) in fields.into_iter().enumerate() {
        if index != 0 {
            csv.push(',');
        }
        csv.push('"');
        if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            csv.push('\'');
        }
        for ch in value.chars() {
            if ch == '"' {
                csv.push('"');
            }
            csv.push(ch);
        }
        csv.push('"');
    }
    csv.push_str("\r\n");
}
