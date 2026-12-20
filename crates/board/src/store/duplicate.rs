use super::{BoardId, ReorderError, reorder::lock_board};
use postgres::Transaction;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use uuid::Uuid;

/// Copy the board-owned structure into a new board identity. The caller has
/// already authorized the source and owns the `board_policies` metadata row.
/// Files-cell attachments are copied; item updates remain outside this copy.
pub fn duplicate_board_structure(
    tx: &mut Transaction<'_>,
    source: BoardId,
    copy: BoardId,
    include_items: bool,
    created_by: Uuid,
) -> Result<(), ReorderError> {
    if source == copy || created_by.is_nil() {
        return Err(ReorderError::Invalid);
    }
    lock_board(tx, source)?;
    if tx.execute(
        "INSERT INTO boards(id) VALUES($1) ON CONFLICT DO NOTHING",
        &[&copy.as_uuid()],
    )? != 1
    {
        return Err(ReorderError::Conflict);
    }

    tx.batch_execute("DROP TABLE IF EXISTS duplicate_groups, duplicate_columns, duplicate_items")?;
    tx.execute(
        "CREATE TEMP TABLE duplicate_groups ON COMMIT DROP AS
         SELECT id AS old_id, 'g-'||replace(gen_random_uuid()::text,'-','') AS new_id
         FROM board_groups WHERE board_id=$1",
        &[&source.as_uuid()],
    )?;
    tx.execute(
        "CREATE TEMP TABLE duplicate_columns ON COMMIT DROP AS
         SELECT id AS old_id, gen_random_uuid() AS new_id
         FROM board_columns WHERE board_id=$1",
        &[&source.as_uuid()],
    )?;

    tx.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active,deleted,revision,colour)
         SELECT $2::uuid,m.new_id,g.name,g.position,g.active,g.deleted,1,g.colour
         FROM board_groups g JOIN duplicate_groups m ON m.old_id=g.id
         WHERE g.board_id=$1",
        &[&source.as_uuid(), &copy.as_uuid()],
    )?;
    tx.execute(
        "INSERT INTO board_columns
         SELECT (jsonb_populate_record(NULL::board_columns,
             to_jsonb(c) || jsonb_build_object('board_id',$2::uuid,'id',m.new_id))).*
         FROM board_columns c JOIN duplicate_columns m ON m.old_id=c.id
         WHERE c.board_id=$1",
        &[&source.as_uuid(), &copy.as_uuid()],
    )?;
    // The status-label insert trigger seeds default labels on the copied
    // columns. Replace them with the source spelling, colour, position,
    // done flag and archived state before any copied cells reference them.
    tx.execute(
        "DELETE FROM status_labels
         WHERE column_id IN (SELECT new_id FROM duplicate_columns)",
        &[],
    )?;
    tx.execute(
        "INSERT INTO status_labels(column_id,key,label,color,position,is_done,state)
         SELECT m.new_id,l.key,l.label,l.color,l.position,l.is_done,l.state
         FROM status_labels l JOIN duplicate_columns m ON m.old_id=l.column_id",
        &[],
    )?;
    tx.execute(
        "INSERT INTO dropdown_options(column_id,id,name,color,position,archived)
         SELECT m.new_id,o.id,o.name,o.color,o.position,o.archived
         FROM dropdown_options o JOIN duplicate_columns m ON m.old_id=o.column_id",
        &[],
    )?;

    remap_column_settings(tx, source, copy)?;

    tx.execute(
        "INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,created_at,
             status_values,include_empty_status,group_ids,kind,location_column_id,revision,configuration_note,position,is_main)
         SELECT gen_random_uuid(),$2::uuid,v.name,v.filter,$3::uuid,v.shared,v.created_at,
             v.status_values,v.include_empty_status,
             array(SELECT coalesce(m.new_id,g.id)
                   FROM unnest(v.group_ids) AS g(id)
                   LEFT JOIN duplicate_groups m ON m.old_id=g.id),v.kind,
             (SELECT m.new_id FROM duplicate_columns m WHERE m.old_id=v.location_column_id),1,v.configuration_note,v.position,v.is_main
         FROM saved_views v WHERE v.board_id=$1 AND v.settings IS NULL AND NOT v.deleted AND(v.shared OR v.created_by=$3)",
        &[&source.as_uuid(), &copy.as_uuid(), &created_by],
    )?;
    duplicate_view_settings(tx, source, copy, created_by)?;
    tx.execute(
        "INSERT INTO main_tables(board_id,revision)
         SELECT $2::uuid,1 FROM main_tables WHERE board_id=$1
         ON CONFLICT DO NOTHING",
        &[&source.as_uuid(), &copy.as_uuid()],
    )?;
    tx.execute(
        "INSERT INTO main_table_folds(board_id,group_id)
         SELECT $2::uuid,m.new_id FROM main_table_folds f
         JOIN duplicate_groups m ON m.old_id=f.group_id
         WHERE f.board_id=$1
         ON CONFLICT DO NOTHING",
        &[&source.as_uuid(), &copy.as_uuid()],
    )?;

    if include_items {
        tx.execute(
            "CREATE TEMP TABLE duplicate_items ON COMMIT DROP AS
             SELECT id AS old_id, gen_random_uuid() AS new_id
             FROM board_items WHERE board_id=$1",
            &[&source.as_uuid()],
        )?;
        tx.batch_execute("CREATE UNIQUE INDEX duplicate_items_old ON duplicate_items(old_id)")?;
        tx.execute(
            "INSERT INTO board_items
             SELECT (jsonb_populate_record(NULL::board_items,
                 to_jsonb(i) || jsonb_build_object(
                     'id',m.new_id,
                     'board_id',$2::uuid,
                     'group_id',g.new_id,
                     'creation_group_id',cg.new_id,
                     'parent_item_id',pm.new_id,
                     'revision',1,
                     'group_revision',1,
                     'position_revision',1))).*
             FROM board_items i
             JOIN duplicate_items m ON m.old_id=i.id
             JOIN duplicate_groups g ON g.old_id=i.group_id
             LEFT JOIN duplicate_groups cg ON cg.old_id=i.creation_group_id
             LEFT JOIN duplicate_items pm ON pm.old_id=i.parent_item_id
             WHERE i.board_id=$1",
            &[&source.as_uuid(), &copy.as_uuid()],
        )?;
        tx.execute(
            "INSERT INTO item_cells
             SELECT (jsonb_populate_record(NULL::item_cells,
                 to_jsonb(c) || jsonb_build_object(
                     'board_id',$2::uuid,
                     'column_id',cm.new_id,
                     'item_id',im.new_id,
                     'revision',1))).*
             FROM item_cells c
             JOIN duplicate_columns cm ON cm.old_id=c.column_id
             JOIN duplicate_items im ON im.old_id=c.item_id
             WHERE c.board_id=$1",
            &[&source.as_uuid(), &copy.as_uuid()],
        )?;
        // Files cells belong to the copied item and the remapped column. The
        // bytes are copied so later uploads/removals on either board are
        // independent; deleted and purged metadata is preserved as-is.
        tx.execute(
            "INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,
                 owner_id,name,size,content_type,content,created_at,deleted,post_id,
                 content_purged_at)
             SELECT gen_random_uuid(),$2::uuid,im.new_id,cm.new_id,com.new_id,
                 f.owner_id,f.name,f.size,f.content_type,f.content,f.created_at,
                 f.deleted,f.post_id,f.content_purged_at
             FROM column_files f
             JOIN duplicate_items im ON im.old_id=f.item_id
             JOIN duplicate_columns cm ON cm.old_id=f.column_id
             JOIN duplicate_columns com ON com.old_id=f.original_column_id
             WHERE f.board_id=$1 AND f.column_id IS NOT NULL",
            &[&source.as_uuid(), &copy.as_uuid()],
        )?;
        tx.execute(
            "INSERT INTO item_field_revisions(board_id,item_id,field,revision)
             SELECT $2::uuid,im.new_id,'groupId',1 FROM duplicate_items im
             UNION ALL
             SELECT $2::uuid,im.new_id,'name',1 FROM duplicate_items im
             UNION ALL
             SELECT $2::uuid,im.new_id,'cell:'||cm.new_id,1
             FROM item_cells c
             JOIN duplicate_items im ON im.old_id=c.item_id
             JOIN duplicate_columns cm ON cm.old_id=c.column_id
             WHERE c.board_id=$1",
            &[&source.as_uuid(), &copy.as_uuid()],
        )?;
        tx.execute(
            "INSERT INTO item_connections(board_id,column_id,item_id,target_item_id)
             SELECT $2::uuid,cm.new_id,im.new_id,coalesce(tm.new_id,e.target_item_id)
             FROM item_connections e
             JOIN duplicate_columns cm ON cm.old_id=e.column_id
             JOIN duplicate_items im ON im.old_id=e.item_id
             LEFT JOIN duplicate_items tm ON tm.old_id=e.target_item_id
             WHERE e.board_id=$1",
            &[&source.as_uuid(), &copy.as_uuid()],
        )?;
        tx.execute(
            "INSERT INTO item_connection_overrides(board_id,column_id,item_id)
             SELECT $2::uuid,cm.new_id,im.new_id
             FROM item_connection_overrides o
             JOIN duplicate_columns cm ON cm.old_id=o.column_id
             JOIN duplicate_items im ON im.old_id=o.item_id
             WHERE o.board_id=$1",
            &[&source.as_uuid(), &copy.as_uuid()],
        )?;
        tx.execute(
            "INSERT INTO time_tracking_sessions(id,board_id,item_id,column_id,
                 actor_id,started_at,ended_at,revision,edited)
             SELECT gen_random_uuid(),$2::uuid,im.new_id,cm.new_id,
                 s.actor_id,s.started_at,s.ended_at,1,s.edited
             FROM time_tracking_sessions s
             JOIN duplicate_items im ON im.old_id=s.item_id
             JOIN duplicate_columns cm ON cm.old_id=s.column_id
             WHERE s.board_id=$1 AND s.ended_at IS NOT NULL",
            &[&source.as_uuid(), &copy.as_uuid()],
        )?;
    }

    tx.batch_execute("DROP TABLE IF EXISTS duplicate_groups, duplicate_columns, duplicate_items")?;
    Ok(())
}

fn duplicate_view_settings(
    tx: &mut Transaction<'_>,
    source: BoardId,
    copy: BoardId,
    created_by: Uuid,
) -> Result<(), ReorderError> {
    use crate::views::{ViewFilter, ViewFilterGroup, ViewSettings};
    let columns: HashMap<String, String> = tx
        .query(
            "SELECT old_id::text,new_id::text FROM duplicate_columns",
            &[],
        )?
        .into_iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let groups: HashMap<String, String> = tx
        .query("SELECT old_id,new_id FROM duplicate_groups", &[])?
        .into_iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    fn remap(value: &mut String, mapping: &HashMap<String, String>) {
        if let Some(mapped) = mapping.get(value) {
            *value = mapped.clone();
        }
    }
    fn filter(
        filter: &mut ViewFilter,
        columns: &HashMap<String, String>,
        groups: &HashMap<String, String>,
    ) {
        if filter.column_id == "$group" {
            for value in &mut filter.values {
                remap(value, groups);
            }
        }
        remap(&mut filter.column_id, columns);
    }
    fn tree(
        group: &mut ViewFilterGroup,
        columns: &HashMap<String, String>,
        groups: &HashMap<String, String>,
    ) {
        for value in &mut group.filters {
            filter(value, columns, groups);
        }
        for child in &mut group.groups {
            tree(child, columns, groups);
        }
    }
    for row in tx.query(
        "SELECT name,shared,created_at,settings::text,kind,position,is_main,filter,status_values,include_empty_status,group_ids FROM saved_views WHERE board_id=$1 AND settings IS NOT NULL AND NOT deleted AND(shared OR created_by=$2)",
        &[&source.as_uuid(),&created_by],
    )? {
        let mut settings: ViewSettings = serde_json::from_str(&row.get::<_,String>(3)).map_err(|_| ReorderError::Invalid)?;
        // Derived Status group identities include their column identity. Preserve
        // collapsed buckets by hashing the copied column and the same label key.
        if let Some(old) = settings.group_by_column_id
            && let Some(new) = columns.get(&old.to_string()) {
                let mut keys: Vec<String> = tx.query("SELECT key FROM status_labels WHERE column_id=$1", &[&old])?.into_iter().map(|r| r.get(0)).collect();
                keys.push(String::new());
                for key in keys {
                    let before = format!("$status:{:x}",Sha256::digest(format!("{old}\n{key}")));
                    let after = format!("$status:{:x}",Sha256::digest(format!("{new}\n{key}")));
                    for collapsed in &mut settings.collapsed_group_ids { if *collapsed==before { *collapsed=after.clone(); } }
                }
            }
        for value in &mut settings.filters { filter(value, &columns, &groups); }
        if let Some(group) = &mut settings.filter_group { tree(group, &columns, &groups); }
        for sort in &mut settings.sorts { remap(&mut sort.column_id, &columns); }
        for values in [&mut settings.hidden_column_ids, &mut settings.column_order] {
            for value in values { remap(value, &columns); }
        }
        for width in &mut settings.column_widths { remap(&mut width.column_id, &columns); }
        for values in [&mut settings.group_ids, &mut settings.collapsed_group_ids] {
            for value in values { remap(value, &groups); }
        }
        for id in [&mut settings.location_column_id, &mut settings.group_by_column_id,&mut settings.status_column_id,&mut settings.date_column_id,&mut settings.end_date_column_id] {
            if let Some(old) = id && let Some(new)=columns.get(&old.to_string()) { *old=Uuid::parse_str(new).map_err(|_|ReorderError::Invalid)?; }
        }
        for widget in &mut settings.chart_widgets {
            for group in &mut widget.group_ids {remap(group,&groups);}
            for leaf in &mut widget.filters {filter(leaf,&columns,&groups);}
            if let Some(group)=&mut widget.filter_group {tree(group,&columns,&groups);}
            for column in [&mut widget.breakdown_column_id,&mut widget.date_column_id,&mut widget.stack_column_id,&mut widget.value_column_id].into_iter().flatten() {remap(column,&columns);}
        }
        if let Some(form)=&mut settings.form {
            remap(&mut form.destination_group_id,&groups);
            for question in &mut form.questions {
                remap(&mut question.column_id,&columns);
                if let Some(condition)=&mut question.show_when {remap(&mut condition.column_id,&columns);}
            }
        }
        let mut legacy_groups:Vec<String>=row.get(10);
        for value in &mut legacy_groups {remap(value,&groups);}
        let json = serde_json::to_string(&settings).map_err(|_| ReorderError::Invalid)?;
        tx.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,created_at,kind,revision,settings,position,is_main,status_values,include_empty_status,group_ids) VALUES(gen_random_uuid(),$1,$2,$10,$3,$4,$5,$7,1,$6::text::jsonb,$8,$9,$11,$12,$13)",
            &[&copy.as_uuid(),&row.get::<_,String>(0),&created_by,&row.get::<_,bool>(1),&row.get::<_,std::time::SystemTime>(2),&json,&row.get::<_,String>(4),&row.get::<_,i64>(5),&row.get::<_,bool>(6),&row.get::<_,String>(7),&row.get::<_,Vec<String>>(8),&row.get::<_,bool>(9),&legacy_groups])?;
    }
    Ok(())
}

fn remap_column_settings(
    tx: &mut Transaction<'_>,
    source: BoardId,
    copy: BoardId,
) -> Result<(), ReorderError> {
    let mapping: HashMap<Uuid, Uuid> = tx
        .query("SELECT old_id,new_id FROM duplicate_columns", &[])?
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let rows = tx.query(
        "SELECT id,formula_expression,progress_sources,mirror_connection_column_id,
                mirror_board_ids,mirror_column_ids,extraction_source_column_id,
                connected_board_ids
         FROM board_columns WHERE board_id=$1",
        &[&copy.as_uuid()],
    )?;
    for row in rows {
        let id: Uuid = row.get(0);
        let formula: Option<String> = map_formula(row.get(1), &mapping);
        let progress: Vec<Uuid> = map_array(row.get(2), &mapping);
        let mirror_connection: Option<Uuid> = row
            .get::<_, Option<Uuid>>(3)
            .and_then(|column| mapping.get(&column).copied());
        let mirror_boards: Vec<Uuid> = row
            .get::<_, Vec<Uuid>>(4)
            .into_iter()
            .map(|board| {
                if board == source.as_uuid() {
                    copy.as_uuid()
                } else {
                    board
                }
            })
            .collect();
        let source_columns: Vec<Uuid> = row.get(5);
        let mirror_columns: Vec<Uuid> = source_columns
            .into_iter()
            .zip(mirror_boards.iter().copied())
            .map(|(column, board)| {
                if board == copy.as_uuid() {
                    mapping.get(&column).copied().unwrap_or(column)
                } else {
                    column
                }
            })
            .collect();
        let extraction: Option<Uuid> = row
            .get::<_, Option<Uuid>>(6)
            .and_then(|column| mapping.get(&column).copied());
        let connected: Vec<Uuid> = row
            .get::<_, Vec<Uuid>>(7)
            .into_iter()
            .map(|board| {
                if board == source.as_uuid() {
                    copy.as_uuid()
                } else {
                    board
                }
            })
            .collect();
        tx.execute(
            "UPDATE board_columns SET formula_expression=$2,progress_sources=$3,
                 mirror_connection_column_id=$4,mirror_board_ids=$5,mirror_column_ids=$6,
                 extraction_source_column_id=$7,connected_board_ids=$8
             WHERE board_id=$1 AND id=$9",
            &[
                &copy.as_uuid(),
                &formula,
                &progress,
                &mirror_connection,
                &mirror_boards,
                &mirror_columns,
                &extraction,
                &connected,
                &id,
            ],
        )?;
    }
    Ok(())
}

fn map_formula(formula: Option<String>, mapping: &HashMap<Uuid, Uuid>) -> Option<String> {
    formula.map(|mut expression| {
        for (old, new) in mapping {
            let token = format!("{{{old}}}");
            if expression.contains(&token) {
                expression = expression.replace(&token, &format!("{{{new}}}"));
            }
        }
        expression
    })
}

fn map_array(values: Vec<Uuid>, mapping: &HashMap<Uuid, Uuid>) -> Vec<Uuid> {
    values
        .into_iter()
        .map(|value| mapping.get(&value).copied().unwrap_or(value))
        .collect()
}
