use super::*;
use boardcraft_board::store::conversations as posts;
use boardcraft_mobile_edit_client::ChangeKind;

pub(super) struct Mutation;
#[derive(GraphQLObject)]
#[graphql(rename_all = "none")]
struct ApiAsset {
    id: ID,
    name: String,
    url: String,
    public_url: Option<String>,
}

fn refresh(c: &Context, kind: ChangeKind, b: Uuid, i: Uuid) {
    if let Ok(mut db) = c.db.lock() {
        c.hub.publish_board(&mut db, kind, b, i)
    }
}
pub(super) fn load(tx: &mut Transaction<'_>, native: Uuid) -> FieldResult<ApiItem> {
    let r = tx.query_opt(&format!("{ITEM} WHERE i.id=$1 AND i.state=0 AND (i.parent_item_id IS NULL OR EXISTS(SELECT 1 FROM board_items parent WHERE parent.id=i.parent_item_id AND parent.state=0))"), &[&native]).map_err(db_error)?.ok_or_else(missing)?;
    item(tx, r)
}
fn write_item(
    tx: &mut Transaction<'_>,
    a: &Account,
    native: Uuid,
) -> FieldResult<(ApiItem, BoardId, ItemId)> {
    let i = load(tx, native)?;
    let b = authorize(tx, a, i.board, access::Operation::SelectedWrite)?;
    Ok((i, b, ItemId::new(native).ok_or_else(missing)?))
}
fn change(
    c: &Context,
    board_id: ID,
    item_id: ID,
    values: Vec<(String, Value)>,
) -> FieldResult<ApiItem> {
    let i = c.transaction(|tx, a| {
        let native = local(tx, "item", &item_id)?;
        let (i, b, id) = write_item(tx, a, native)?;
        if i.board != local(tx, "board", &board_id)? {
            return Err(invalid("The item does not belong to the supplied board."));
        }
        columns::write(tx, a, b, id, values, false)?;
        load(tx, native)
    })?;
    refresh(c, ChangeKind::CellChanged, i.board, i.native);
    Ok(i)
}
fn post_error(e: posts::ConversationError) -> FieldError {
    use posts::ConversationError::*;
    match e {
        Forbidden => denied(),
        Missing => missing(),
        Conflict => failed(409),
        Database(e) => db_error(e),
        _ => invalid("Invalid update or attachment."),
    }
}
#[graphql_object(context=Context,rename_all="none")]
impl Mutation {
    fn create_item(
        context: &Context,
        board_id: ID,
        item_name: String,
        group_id: Option<String>,
        column_values: Option<Json>,
    ) -> FieldResult<ApiItem> {
        let values = column_values
            .map(|s| columns::parse(&s.0, true))
            .transpose()?
            .unwrap_or_default();
        let i = context.transaction(|tx, a| {
            let native = local(tx, "board", &board_id)?;
            let b = authorize(tx, a, native, access::Operation::SelectedWrite)?;
            let group = match group_id {
                Some(g) => tx.query_opt("SELECT id FROM board_groups WHERE board_id=$1 AND active AND (monday_source_key=$2 OR id=$2) ORDER BY (monday_source_key=$2) DESC NULLS LAST LIMIT 1", &[&native, &g]).map_err(db_error)?.ok_or_else(missing)?.get::<_, String>(0),
                None => tx.query_opt("SELECT id FROM board_groups WHERE board_id=$1 AND active ORDER BY position,id LIMIT 1", &[&native]).map_err(db_error)?.ok_or_else(|| invalid("Create an active group before adding an item."))?.get(0),
            };
            let id = ItemId::new(Uuid::new_v4()).ok_or_else(missing)?;
            store::create_group_item(tx, b, &group, id, a.id, &item_name).map_err(|e| match e {
                store::CreateError::Database(e) => db_error(e),
                store::CreateError::Collision => failed(409),
                _ => invalid("Choose a valid item name and group."),
            })?;
            columns::write(tx, a, b, id, values, true)?;
            automation::apply(tx, b, id, automation::Event::item_created(a.id)).map_err(|e| failed(crate::engine_error(e)))?;
            load(tx, id.as_uuid())
        })?;
        refresh(context, ChangeKind::ItemCreated, i.board, i.native);
        Ok(i)
    }
    fn change_simple_column_value(
        context: &Context,
        board_id: ID,
        item_id: ID,
        column_id: String,
        value: String,
    ) -> FieldResult<ApiItem> {
        change(
            context,
            board_id,
            item_id,
            vec![(column_id, Value::String(value))],
        )
    }
    fn change_multiple_column_values(
        context: &Context,
        board_id: ID,
        item_id: ID,
        column_values: Json,
    ) -> FieldResult<ApiItem> {
        change(
            context,
            board_id,
            item_id,
            columns::parse(&column_values.0, false)?,
        )
    }
    fn delete_item(context: &Context, item_id: ID) -> FieldResult<ApiItem> {
        let i = context.transaction(|tx, a| {
            if a.role != Role::Owner {
                return Err(denied());
            }
            let native = local(tx, "item", &item_id)?;
            let (mut i, b, _) = write_item(tx, a, native)?;
            let revision: i64 = tx
                .query_one("SELECT revision FROM boards WHERE id=$1", &[&i.board])
                .map_err(db_error)?
                .get(0);
            let actor = crate::history_actor_name(tx, a.id).map_err(failed)?;
            store::delete_selected_roots(
                tx,
                a.id,
                &actor,
                b,
                Uuid::new_v4(),
                revision,
                &[(native, i.revision)],
            )
            .map_err(|e| failed(crate::order_error(e, i.board, "delete_selection")))?;
            i.deleted = true;
            Ok(i)
        })?;
        refresh(context, ChangeKind::BoardChanged, i.board, i.native);
        Ok(i)
    }
    fn create_update(context: &Context, item_id: ID, body: String) -> FieldResult<ApiUpdate> {
        let (i, post) = context.transaction(|tx, a| {
            let native = local(tx, "item", &item_id)?;
            let (i, b, id) = write_item(tx, a, native)?;
            let post = Uuid::new_v4();
            posts::save(
                tx,
                b,
                id,
                a.id,
                a.role == Role::Owner,
                &posts::SavePost {
                    id: post,
                    parent_id: None,
                    item_revision: i.revision,
                    body,
                    body_format: "html".into(),
                    attachments: vec![],
                },
            )
            .map_err(post_error)?;
            let post = updates(tx, a, &i, Some(post), 1, 0)?
                .pop()
                .ok_or_else(missing)?;
            Ok((i, post))
        })?;
        refresh(context, ChangeKind::CellChanged, i.board, i.native);
        Ok(post)
    }
    fn add_file_to_update(context: &Context, update_id: ID, file: File) -> FieldResult<ApiAsset> {
        let file = context
            .file
            .as_ref()
            .filter(|f| f.tag == file.0)
            .ok_or_else(|| invalid("Supply an uploaded file."))?;
        let (i, asset) = context.transaction(|tx, a| {
            let post = local(tx, "update", &update_id)?;
            let row = tx.query_opt("SELECT item_id,parent_id,body,body_format FROM item_updates WHERE id=$1 AND NOT deleted FOR UPDATE", &[&post]).map_err(db_error)?.ok_or_else(missing)?;
            let (i, b, id) = write_item(tx, a, row.get(0))?;
            let asset = Uuid::new_v4();
            posts::save(
                tx,
                b,
                id,
                a.id,
                a.role == Role::Owner,
                &posts::SavePost {
                    id: post,
                    parent_id: row.get(1),
                    item_revision: i.revision,
                    body: row.get(2),
                    body_format: row.get(3),
                    attachments: vec![posts::PostAttachment { id: asset, name: file.name.clone(), content: file.content.clone() }],
                },
            )
            .map_err(post_error)?;
            let name = tx.query_one("SELECT name FROM column_files WHERE id=$1 AND post_id=$2", &[&asset, &post]).map_err(db_error)?.get(0);
            let url = format!("{}/web/api/navigation/item-files/{}/{}/{}", context.origin, i.board, i.native, asset);
            Ok((i, ApiAsset { id: external(tx, "asset", asset)?, name, url, public_url: None }))
        })?;
        refresh(context, ChangeKind::CellChanged, i.board, i.native);
        Ok(asset)
    }
}
