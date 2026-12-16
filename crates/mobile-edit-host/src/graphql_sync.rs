use super::*;
use juniper::GraphQLObject;
use serde::{Deserialize, Serialize};
#[derive(GraphQLObject)]
pub(super) struct AccountBoardSyncSource {
    board_id: Uuid,
    workspace_id: Uuid,
    board_name: String,
    source_url: String,
    description: Option<String>,
}

pub(super) fn source(
    context: &GraphqlContext,
    id: Uuid,
) -> FieldResult<Option<AccountBoardSyncSource>> {
    context.import_owner()?;
    context.read_items(id,|tx|{
let row=tx.query_opt("SELECT p.workspace_id,p.name,i.source_board_url FROM board_policies p JOIN board_item_imports i ON i.board_id=p.board_id WHERE p.board_id=$1 AND p.active AND i.state=5 AND i.format=1 AND i.sync_board_id IS NULL AND i.source_board_url IS NOT NULL AND i.owner_id=$2 ORDER BY i.created_at LIMIT 1",&[&id,&context.account.id]).map_err(|_|internal())?;
Ok(row.map(|r|AccountBoardSyncSource{board_id:id,workspace_id:r.get(0),board_name:r.get(1),source_url:r.get(2),description:None}))
})
}

pub(super) fn begin(
    context: &GraphqlContext,
    id: Uuid,
    board: Uuid,
    delta: bool,
) -> FieldResult<GqlItemImportRecord> {
    let s = source(context, board)?.ok_or_else(bad_input)?;
    let (source_id, url) =
        crate::monday_capture::parse_board_url(&s.source_url).map_err(|_| bad_input())?;
    context.change_import(id,|tx|{
tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1,0))",&[&id.to_string()]).map_err(|_|503u16)?;
if let Some(r)=tx.query_opt("SELECT owner_id=$2 AND sync_board_id IS NOT DISTINCT FROM $3 AND (delta_since IS NOT NULL)=$4 FROM board_item_imports WHERE id=$1",&[&id,&context.account.id,&board,&delta]).map_err(|_|503u16)?{
return if r.get::<_,bool>(0){Ok(())}else{Err(409u16.into())}
}
let m=store::monday::start_capture(tx,id,context.account.id,Some(s.workspace_id),&url,&source_id,&s.board_name).map_err(item_import::import_error)?;
tx.execute("UPDATE board_item_imports SET sync_board_id=$2,delta_since=CASE WHEN $3 THEN
coalesce((SELECT max(created_at)-interval '15 minutes' FROM board_item_imports WHERE sync_board_id=$2 AND state=5),
(SELECT min(created_at)-interval '7 days' FROM board_item_imports WHERE board_id=$2 AND state=5)) END WHERE id=$1",&[&id,&board,&delta]).map_err(|_|503u16)?;
crate::job_workers::queue_capture(tx,id,m.revision).map_err(|_|503u16)?;
Ok(())
})
}
pub(super) fn recover(
    context: &GraphqlContext,
    id: Uuid,
    source_id: Uuid,
    revision: i32,
) -> FieldResult<GqlItemImportRecord> {
    if id == source_id || id.is_nil() {
        return Err(bad_input());
    }
    context.change_import(id,|tx|{
tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1,0))",&[&id.to_string()]).map_err(|_|503u16)?;
if let Some(r)=tx.query_opt("SELECT owner_id=$2 AND recovery_source_id IS NOT DISTINCT FROM $3 FROM board_item_imports WHERE id=$1",&[&id,&context.account.id,&source_id]).map_err(|_|503u16)?{
return if r.get::<_,bool>(0){Ok(())}else{Err(409u16.into())}
}
let r=tx.query_opt("SELECT revision,state FROM board_item_imports WHERE id=$1 AND owner_id=$2 AND format=1 AND recovery_source_id IS NULL AND source_archive_path IS NULL AND source_board_url IS NOT NULL FOR UPDATE",&[&source_id,&context.account.id]).map_err(|_|503u16)?.ok_or(404u16)?;
if r.get::<_,i64>(0)!=i64::from(revision){return Err(409u16.into())}
if !matches!(r.get::<_,i16>(1),6|7){return Err(422u16.into())}
let m=tx.query_one("INSERT INTO board_item_imports(id,owner_id,file_name,content,state,format,board_name,workspace_id,source_board_url,source_board_id,recovery_source_id,monday_import_set_id,sync_board_id,delta_since,progress_stage)
 SELECT $1,owner_id,file_name,''::bytea,8,1,board_name,workspace_id,source_board_url,source_board_id,id,monday_import_set_id,sync_board_id,delta_since,'Recovering source capture' FROM board_item_imports WHERE id=$2 RETURNING revision",&[&id,&source_id]).map_err(|_|503u16)?;
crate::job_workers::queue_capture(tx,id,m.get(0)).map_err(|_|503u16)?;
Ok(())
})
}

#[derive(Serialize, Deserialize, GraphQLObject)]
pub(super) struct AccountBoardConfigurationResult {
    id: Uuid,
    checked_at: String,
    added_views: i32,
    retained_views: i32,
    unavailable_views: i32,
    added_automations: i32,
    retained_automations: i32,
    unavailable_automations: i32,
    warnings: Vec<String>,
}
pub(super) fn configuration(
    context: &GraphqlContext,
    board_id: Uuid,
    request: Option<Uuid>,
) -> FieldResult<Option<AccountBoardConfigurationResult>> {
    let s = source(context, board_id)?;
    if s.is_none() {
        return Ok(None);
    }
    if request.is_some_and(|id| id.is_nil()) {
        return Err(bad_input());
    }
    let mut db = context.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    context.check_import_owner(&mut tx)?;
    if request.is_some()
        && !tx
            .query_one(
                "SELECT pg_try_advisory_xact_lock(hashtextextended($1,0))",
                &[&board_id.to_string()],
            )
            .map_err(|_| internal())?
            .get::<_, bool>(0)
    {
        return Err(status_error(409u16.into()));
    }
    if let Some(row)=tx.query_opt("SELECT result::text FROM monday_configuration_receipts WHERE board_id=$1 AND ($2::uuid IS NULL OR request_id=$2) ORDER BY checked_at DESC LIMIT 1",&[&board_id,&request]).map_err(|_|internal())?{
return Ok(Some(serde_json::from_str(row.get(0)).map_err(|_|internal())?))
}
    let Some(id) = request else { return Ok(None) };
    let board = BoardId::new(board_id).ok_or_else(bad_input)?;
    access::authorize(
        &mut tx,
        &context.account,
        board,
        access::Operation::SelectedOwner,
    )
    .map_err(|s| status_error(s.into()))?;
    let counts = |tx: &mut Transaction<'_>| -> FieldResult<i32> {
        Ok(tx.query_one("SELECT count(*)::int FROM saved_views WHERE board_id=$1 AND NOT deleted AND NOT is_preset",&[&board_id]).map_err(|_|internal())?.get(0))
    };
    let before = counts(&mut tx)?;
    let (total, imported) =
        item_import::reconstruct(&mut tx, context.account.id, board, None).map_err(status_error)?;
    let added_views = counts(&mut tx)? - before;
    let result = AccountBoardConfigurationResult {
        id,
        checked_at: tx
            .query_one(
                "SELECT to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')",
                &[],
            )
            .map_err(|_| internal())?
            .get(0),
        added_views,
        retained_views: imported - added_views,
        unavailable_views: total - imported,
        added_automations: 0,
        retained_automations: 0,
        unavailable_automations: 0,
        warnings: vec![
            "No automation definitions were supplied in the Monday board metadata.".into(),
        ],
    };
    tx.execute("INSERT INTO monday_configuration_receipts(request_id,board_id,result) VALUES($1,$2,$3::text::jsonb)",&[&id,&board_id,&serde_json::to_string(&result).map_err(|_|internal())?]).map_err(|_|status_error(409u16.into()))?;
    tx.commit().map_err(|_| internal())?;
    Ok(Some(result))
}
