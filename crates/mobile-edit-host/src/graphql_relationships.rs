use super::*;
use juniper::GraphQLObject;
#[derive(GraphQLObject)]
pub(super) struct ImportedRelationshipSummary {
    board_id: Uuid,
    outgoing: i32,
    incoming: i32,
    linked: i32,
    unresolved: i32,
    columns: Vec<ImportedRelationshipColumnSummary>,
    warnings: Vec<String>,
}
#[derive(GraphQLObject)]
struct ImportedRelationshipColumnSummary {
    source_column_id: String,
    column_name: String,
    target_source_board_ids: Vec<String>,
}
#[derive(GraphQLObject)]
pub(super) struct ImportedColumnResolution {
    column_id: String,
    linked: i32,
    unresolved: i32,
    restored_selections: i32,
    preserved_selections: i32,
}
#[derive(GraphQLObject)]
pub(super) struct ImportedRelationshipPage {
    items: Vec<ImportedRelationshipLink>,
    total: i32,
    offset: i32,
    has_more: bool,
}
#[derive(GraphQLObject)]
struct ImportedRelationshipLink {
    id: Uuid,
    direction: String,
    column_name: String,
    source_column_id: String,
    related_board_id: Option<Uuid>,
    related_board_name: Option<String>,
    related_item_id: Option<Uuid>,
    related_item_name: Option<String>,
    url: Option<String>,
    target_source_board_ids: Vec<String>,
    target_source_item_id: String,
    resolution: String,
}

pub(super) fn summary(
    tx: &mut Transaction<'_>,
    board_id: Uuid,
) -> FieldResult<ImportedRelationshipSummary> {
    let row=tx.query_one("SELECT count(*) FILTER(WHERE source_board_id=$1)::int,count(*) FILTER(WHERE target_board_id=$1)::int,count(*) FILTER(WHERE source_board_id=$1 AND resolution='Resolved')::int FROM imported_relationship_edges WHERE source_board_id=$1 OR target_board_id=$1",&[&board_id]).map_err(|_|internal())?;
    let outgoing: i32 = row.get(0);
    let linked: i32 = row.get(2);
    let unresolved = outgoing - linked;
    let columns=tx.query("SELECT c.monday_source_key,c.title,r.target_source_board_ids FROM imported_relationship_columns r JOIN board_columns c ON c.id=r.column_id WHERE r.board_id=$1 AND c.state=0 ORDER BY c.position",&[&board_id]).map_err(|_|internal())?.iter().map(|r|ImportedRelationshipColumnSummary{source_column_id:r.get(0),column_name:r.get(1),target_source_board_ids:r.get(2)}).collect();
    Ok(ImportedRelationshipSummary {
        board_id,
        outgoing,
        incoming: row.get(1),
        linked,
        unresolved,
        columns,
        warnings: if unresolved > 0 {
            vec!["Some connections need an exact source board and item match. Unresolved IDs remain available.".into()]
        } else {
            vec![]
        },
    })
}

pub(super) fn page(
    context: &GraphqlContext,
    item: Uuid,
    offset: i32,
    limit: i32,
) -> FieldResult<ImportedRelationshipPage> {
    if offset < 0 || !(1..=100).contains(&limit) {
        return Err(bad_input());
    }
    let board: Uuid = context
        .db
        .lock()
        .map_err(|_| internal())?
        .query_opt(
            "SELECT board_id FROM board_items WHERE id=$1 AND state=0",
            &[&item],
        )
        .map_err(|_| internal())?
        .ok_or_else(|| status_error(404u16.into()))?
        .get(0);
    context.read_items(board,|tx|{
if tx.query_opt("SELECT FROM board_items i JOIN board_groups g ON g.id=i.group_id AND g.board_id=i.board_id WHERE i.id=$1 AND i.board_id=$2 AND i.state=0 AND g.active AND NOT g.deleted AND (i.parent_item_id IS NULL OR EXISTS(SELECT FROM board_items p WHERE p.id=i.parent_item_id AND p.state=0))",&[&item,&board]).map_err(|_|internal())?.is_none(){return Err(status_error(404u16.into()))}
let total:i32=tx.query_one("SELECT count(*)::int FROM imported_relationship_edges WHERE source_item_id=$1 OR target_item_id=$1",&[&item]).map_err(|_|internal())?.get(0);
let mut items=vec![];
for r in tx.query("SELECT e.id,e.source_item_id=$1,c.title,c.monday_source_key,r.target_source_board_ids,e.target_source_item_id,e.resolution,
 CASE WHEN e.source_item_id=$1 THEN e.target_board_id ELSE e.source_board_id END,
 CASE WHEN e.source_item_id=$1 THEN e.target_item_id ELSE e.source_item_id END
 FROM imported_relationship_edges e JOIN imported_relationship_columns r ON r.column_id=e.column_id JOIN board_columns c ON c.id=e.column_id
 WHERE e.source_item_id=$1 OR e.target_item_id=$1 ORDER BY e.id OFFSET $2 LIMIT $3",&[&item,&i64::from(offset),&i64::from(limit)]).map_err(|_|internal())?{
let out:bool=r.get(1);
let b:Option<Uuid>=r.get(7);let i:Option<Uuid>=r.get(8);
let related=if let Some(id)=b.and_then(BoardId::new) && access::authorize(tx,&context.account,id,access::Operation::SelectedRead).is_ok(){
tx.query_opt("SELECT p.name,i.title FROM board_items i JOIN board_policies p ON p.board_id=i.board_id JOIN board_groups g ON g.id=i.group_id AND g.board_id=i.board_id WHERE i.id=$1 AND i.board_id=$2 AND i.state=0 AND g.active AND NOT g.deleted AND (i.parent_item_id IS NULL OR EXISTS(SELECT FROM board_items parent WHERE parent.id=i.parent_item_id AND parent.state=0))",&[&i,&b]).map_err(|_|internal())?
}else{None};
let hidden=related.is_none() && b.is_some();
let show_column=out||!hidden;
items.push(ImportedRelationshipLink{id:r.get(0),direction:if out{"Outgoing"}else{"Incoming"}.into(),
column_name:if show_column{r.get(2)}else{String::new()},source_column_id:if show_column{r.get(3)}else{String::new()},
related_board_id:b.filter(|_|!hidden),related_board_name:related.as_ref().map(|row|row.get(0)),related_item_id:i.filter(|_|!hidden),related_item_name:related.as_ref().map(|row|row.get(1)),url:if let (Some(b),Some(i),false)=(b,i,hidden){Some(format!("/boards/{b}/pulses/{i}"))}else{None},
target_source_board_ids:if show_column{r.get(4)}else{vec![]},target_source_item_id:if hidden{String::new()}else{r.get(5)},resolution:if hidden{"Unavailable".into()}else{r.get(6)}});
}
Ok(ImportedRelationshipPage{has_more:total-offset>items.len() as i32,items,total,offset})
})
}

pub(super) fn resolve(
    context: &GraphqlContext,
    source: Uuid,
    target: Uuid,
    selected: Option<(String, i32, bool)>,
) -> FieldResult<ImportedColumnResolution> {
    context.import_owner()?;
    let mut db = context.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    context.check_import_owner(&mut tx)?;
    for board in [source, target] {
        access::authorize(
            &mut tx,
            &context.account,
            BoardId::new(board).ok_or_else(bad_input)?,
            access::Operation::SelectedRead,
        )
        .map_err(|s| status_error(s.into()))?;
    }
    let mut column_id = String::new();
    let chosen = if let Some((key, rev, restore)) = selected {
        let id:Uuid=tx.query_opt("SELECT id FROM board_columns WHERE board_id=$1 AND (id::text=$2 OR monday_source_key=$2) AND state=0",&[&source,&key]).map_err(|_|internal())?.ok_or_else(bad_input)?.get(0);
        column_id = key;
        Some((id, i64::from(rev), restore))
    } else {
        None
    };
    let (linked, unresolved, restored_selections, preserved_selections) =
        store::monday::resolve_connections(&mut tx, source, target, chosen)
            .map_err(item_import::import_error)
            .map_err(status_error)?;
    tx.commit().map_err(|_| internal())?;
    Ok(ImportedColumnResolution {
        column_id,
        linked,
        unresolved,
        restored_selections,
        preserved_selections,
    })
}
