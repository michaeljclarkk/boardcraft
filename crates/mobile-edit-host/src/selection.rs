use crate::{
    ApiError, ApiResult, access, history_actor_name, order_error, read_json_limit, realtime,
    wire::WireRequest,
};
use boardcraft_board::{BoardId, ItemId, automation, store};
use boardcraft_mobile_edit_client::{ChangeKind, EditError};
use postgres::Client;
use serde::Deserialize;
use tiny_http::Method;
use uuid::Uuid;

pub(super) fn action(method: &Method, path: &str) -> Option<(BoardId, &'static str)> {
    if *method != Method::Post {
        return None;
    }
    let mut parts = path.strip_prefix("/navigation/boards/")?.split('/');
    let board = BoardId::new(parts.next()?.parse().ok()?)?;
    let mut segment = parts.next()?;
    if segment == "main-table" {
        segment = parts.next()?;
    }
    if segment != "items" {
        return None;
    }
    let action = match parts.next()? {
        "duplicate-selection" => "duplicate",
        "convert-to-items" => "convert-to-items",
        "convert-to-subitems" => "convert-to-subitems",
        "move-selection" => "move",
        _ => return None,
    };
    parts.next().is_none().then_some((board, action))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedItem {
    id: Uuid,
    revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    operation_id: Uuid,
    board_revision: i64,
    items: Vec<SelectedItem>,
    group_id: Option<String>,
    parent_item_id: Option<Uuid>,
    destination_board_id: Option<Uuid>,
    column_mappings: Option<Vec<store::ColumnMapping>>,
}

pub(super) fn change(
    db: &mut Client,
    req: &mut dyn WireRequest,
    path: &str,
    actor: access::Actor,
    events: &realtime::Hub,
) -> ApiResult<ApiError> {
    let (source, action) = action(req.method(), path).ok_or(404u16)?;
    let source_id = source.as_uuid();
    let draft: Draft = read_json_limit(req, 1024 * 1024)?;
    let destination = draft.destination_board_id.filter(|id| *id != source_id);
    if action != "move" && (destination.is_some() || draft.column_mappings.is_some()) {
        return Err(422.into());
    }
    let mut tx = db.transaction().map_err(store_error)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(
        &mut tx,
        &account,
        source,
        if destination.is_some() {
            access::Operation::SelectedOwner
        } else {
            access::Operation::SelectedWrite
        },
    )?;
    if let Some(destination) = destination {
        access::authorize(
            &mut tx,
            &account,
            BoardId::new(destination).ok_or(422u16)?,
            access::Operation::SelectedWrite,
        )?;
        tx.batch_execute("SET CONSTRAINTS item_updates_board_id_item_id_fkey DEFERRED")
            .map_err(store_error)?;
    }
    let items: Vec<_> = draft
        .items
        .into_iter()
        .map(|row| (row.id, row.revision))
        .collect();
    let tool = match action {
        "duplicate" => Some(store::SelectionTool::Duplicate),
        "convert-to-items" => Some(store::SelectionTool::ConvertToItem(
            draft
                .group_id
                .as_deref()
                .ok_or(ApiError::SelectionRejected("selection_group"))?,
        )),
        "convert-to-subitems" => Some(store::SelectionTool::ConvertToSubitem(
            draft
                .parent_item_id
                .ok_or(ApiError::SelectionRejected("selection_parent"))?,
        )),
        _ => destination.map(|board| store::SelectionTool::Transfer {
            board,
            group: draft.group_id.as_deref().unwrap_or_default(),
            mappings: draft.column_mappings.as_deref().unwrap_or_default(),
        }),
    };
    let affected = if let Some(tool) = tool {
        let (affected, transferred) = store::change_selection(
            &mut tx,
            account.id,
            source,
            &store::SelectionChange {
                operation: draft.operation_id,
                board_revision: draft.board_revision,
                items: &items,
                tool,
            },
        )
        .map_err(|error| match error {
            store::SelectionToolError::Order(error) => {
                order_error(error, source_id, "change_selection").into()
            }
            store::SelectionToolError::Rejected(code) => ApiError::SelectionRejected(code),
        })?;
        if let Some(destination) = destination.filter(|_| !transferred.is_empty()) {
            tx.execute(
                "UPDATE item_updates SET board_id=$1 WHERE board_id=$2 AND item_id=ANY($3)",
                &[&destination, &source_id, &transferred],
            )
            .map_err(store_error)?;
            tx.execute(
                "UPDATE scheduled_updates SET board_id=$1 WHERE board_id=$2 AND item_id=ANY($3)",
                &[&destination, &source_id, &transferred],
            )
            .map_err(store_error)?;
        }
        affected
    } else {
        let group = draft.group_id.ok_or(422u16)?;
        let name = history_actor_name(&mut tx, account.id)?;
        let selected: Vec<Uuid> = items.iter().map(|(id, _)| *id).collect();
        let affected = store::move_selected_items(
            &mut tx,
            account.id,
            &name,
            source,
            &store::SelectionMove {
                operation: draft.operation_id,
                group: &group,
                board_revision: draft.board_revision,
                items: &items,
            },
        )
        .map_err(|error| order_error(error, source_id, "move_selected_items"))?;
        // Relocated descendants keep their content and lifecycle; only the
        // selected roots raise the reference's Group change event.
        for item in selected.iter().copied().filter_map(ItemId::new) {
            automation::apply(
                &mut tx,
                source,
                item,
                automation::Event::column_changed(
                    account.id,
                    "Group",
                    None,
                    Some(group.clone()),
                    Some(format!("selection:{}", draft.operation_id)),
                ),
            )
            .map_err(crate::engine_error)?;
        }
        affected
    };
    tx.commit().map_err(store_error)?;
    for board in [Some(source_id), destination].into_iter().flatten() {
        events.publish_board(db, ChangeKind::BoardChanged, board, Uuid::nil());
    }
    Ok((
        serde_json::to_vec(&serde_json::json!({
            "board_id": source_id, "operation_id": draft.operation_id,
            "affected_ids": affected, "destination_board_id": destination,
        }))
        .expect("serializable selection receipt"),
        None,
    ))
}

pub(super) fn export_board(method: &Method, path: &str) -> Option<BoardId> {
    if *method != Method::Post {
        return None;
    }
    let path = path
        .strip_prefix(crate::web_session::PREFIX)
        .unwrap_or(path);
    let rest = path.strip_prefix("/api/boards/")?;
    let id = rest.strip_suffix("/export").or_else(||rest.strip_suffix("/export.csv")).or_else(||rest.strip_suffix("/export.xlsx"))?;
    BoardId::new(id.parse().ok()?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExportDraft {
    item_ids: Vec<Uuid>,
}

pub(super) fn export(
    db: &mut Client,
    req: &mut dyn WireRequest,
    path: &str,
    actor: access::Actor,
) -> ApiResult<ApiError> {
    let board = export_board(req.method(), path).ok_or(404u16)?;
    let draft: ExportDraft = read_json_limit(req, 1024 * 1024)?;
    let mut tx = db.transaction().map_err(store_error)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(&mut tx, &account, board, access::Operation::SelectedRead)?;
    let whole = path.ends_with("/export.csv") || path.ends_with("/export.xlsx");
    if whole && !draft.item_ids.is_empty() {return Err(400u16.into())}
    let names = tx
        .query(
            "SELECT DISTINCT p.id::text,p.username FROM accounts p
         JOIN item_cells c ON p.id::text=ANY(c.people)
         JOIN board_items i ON i.id=c.item_id
         WHERE i.board_id=$1 AND ($3 OR i.id=ANY($2) OR i.parent_item_id=ANY($2))",
            &[&board.as_uuid(), &draft.item_ids, &whole],
        )
        .map_err(store_error)?
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let bytes = if whole {
        store::export_board_file(&mut tx, board, &names, path.ends_with(".xlsx"))
    } else {
        store::export_selection(&mut tx, board, &draft.item_ids, &names)
    }.map_err(|error| {
            match error {
                store::SelectionToolError::Rejected(message) => ApiError::ExportRejected(message),
                store::SelectionToolError::Order(error) => {
                    order_error(error, board.as_uuid(), "export_selection").into()
                }
            }
        })?;
    tx.commit().map_err(store_error)?;
    Ok((bytes, None))
}

pub(super) fn message(code: &str) -> &'static str {
    EditError::from_code(code)
        .selection_message()
        .unwrap_or("The draft was rejected.")
}

fn store_error(error: postgres::Error) -> ApiError {
    log::error!("selection transaction failed: {error}");
    ApiError::Status(503)
}
