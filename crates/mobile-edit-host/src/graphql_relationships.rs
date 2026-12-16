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
            vec!["Some captured connections need an exact imported source-board/item mapping. Unresolved IDs remain available; no linked board was fetched.".into()]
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

pub(super) fn read_set(
    context: &GraphqlContext,
    id: Uuid,
) -> FieldResult<item_import::MondayImportSetRecord> {
    context.import_owner()?;
    let mut db = context.db.lock().map_err(|_| internal())?;
    item_import::selection(&mut db, context.account.id, id).map_err(|s| status_error(s.into()))
}
pub(super) enum Action {
    Pause,
    Resume,
    Retry,
}
pub(super) fn change_set(
    context: &GraphqlContext,
    id: Uuid,
    action: Action,
) -> FieldResult<item_import::MondayImportSetRecord> {
    context.import_owner()?;
    {
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db.transaction().map_err(|_| internal())?;
        context.check_import_owner(&mut tx)?;
        let rows=tx.query("SELECT id,state,owner_id FROM board_item_imports WHERE monday_import_set_id=$1 ORDER BY id FOR UPDATE",&[&id]).map_err(|_|internal())?;
        if !rows.iter().any(|r| r.get::<_, Uuid>(0) == id)
            || rows
                .iter()
                .any(|r| r.get::<_, Uuid>(2) != context.account.id)
        {
            return Err(status_error(404u16.into()));
        }
        if matches!(action, Action::Retry) {
            if rows.iter().any(|r| r.get::<_, i16>(1) != 5) {
                return Err(bad_input());
            }
            tx.execute("UPDATE board_item_imports SET monday_import_set_error=NULL,monday_import_set_resolved=false WHERE id=$1",&[&id]).map_err(|_|internal())?;
            crate::job_workers::queue_set_resolution(&mut tx, id).map_err(|_| internal())?;
        } else {
            for r in rows {
                let key: Uuid = r.get(0);
                match (&action, r.get::<_, i16>(1)) {
                    (Action::Pause, 8 | 9) => {
                        store::monday::request_pause(&mut tx, context.account.id, key)
                            .map_err(item_import::import_error)
                            .map_err(status_error)?;
                    }
                    (Action::Resume, 10 | 11) => {
                        let m = store::monday::resume_capture(&mut tx, context.account.id, key)
                            .map_err(item_import::import_error)
                            .map_err(status_error)?;
                        crate::job_workers::queue_capture(&mut tx, m.id, m.revision)
                            .map_err(|_| internal())?;
                    }
                    _ => {}
                }
            }
        }
        tx.commit().map_err(|_| internal())?;
    }
    read_set(context, id)
}
pub(super) fn start_set(
    context: &GraphqlContext,
    id: Uuid,
    board_url: String,
    workspace_id: Uuid,
    board_name: String,
    ids: Vec<String>,
) -> FieldResult<item_import::MondayImportSetRecord> {
    context.import_owner()?;
    let (root, url) =
        crate::monday_capture::parse_board_url(&board_url).map_err(|_| bad_input())?;
    let name = board_name.trim();
    if id.is_nil()
        || name.is_empty()
        || name.chars().count() > 160
        || ids.len() > 25
        || ids.contains(&root)
        || ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len()
    {
        return Err(bad_input());
    }
    let prior = {
        let mut db = context.db.lock().map_err(|_| internal())?;
        store::monday::set_members(&mut *db, id)
            .map_err(item_import::import_error)
            .map_err(status_error)?
    };
    let mut related = Vec::new();
    if !prior.is_empty() {
        if prior.iter().any(|r| r.owner_id != context.account.id) {
            return Err(status_error(404u16.into()));
        }
        for key in ids {
            let m = prior
                .iter()
                .find(|r| r.source_board_id == key)
                .ok_or_else(bad_input)?;
            related.push((key, m.source_board_url.clone(), m.board_name.clone()))
        }
    } else if !ids.is_empty() {
        let preview = crate::monday_capture::discover(&url)
            .map_err(|m| FieldError::new(m, graphql_value!({"http":422})))?;
        for key in ids {
            let m = preview
                .related_boards
                .iter()
                .find(|r| r.source_board_id == key && r.available)
                .ok_or_else(bad_input)?;
            related.push((key, m.board_url.clone(), m.name.chars().take(160).collect()))
        }
    }
    {
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db.transaction().map_err(|_| internal())?;
        context.check_import_owner(&mut tx)?;
        if tx
            .query_opt(
                "SELECT FROM workspaces WHERE active AND id=$1 FOR SHARE",
                &[&workspace_id],
            )
            .map_err(|_| internal())?
            .is_none()
        {
            return Err(bad_input());
        }
        let members = store::monday::begin_set(
            &mut tx,
            context.account.id,
            id,
            Some(workspace_id),
            &url,
            &root,
            name,
            &related,
        )
        .map_err(item_import::import_error)
        .map_err(status_error)?;
        for m in members.iter().filter(|m| m.state == 8) {
            crate::job_workers::queue_capture(&mut tx, m.id, m.revision).map_err(|_| internal())?
        }
        crate::job_workers::queue_set_resolution(&mut tx, id).map_err(|_| internal())?;
        tx.commit().map_err(|_| internal())?;
    }
    read_set(context, id)
}
