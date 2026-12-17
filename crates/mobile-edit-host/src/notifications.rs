//! Recipient-scoped inbox routes. The recipient is always the resolved session;
//! a request cannot name another person's inbox or change its rows.
use crate::{ApiResult, access, read_json};
use boardcraft_board::notifications;
use postgres::Client;
use tiny_http::Method;
use uuid::Uuid;

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &crate::realtime::Hub,
) -> ApiResult {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let rest = path
        .strip_prefix("/navigation/notifications")
        .ok_or(404u16)?;
    let segments: Vec<&str> = rest
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let action = match (req.method(), segments.as_slice()) {
        (&Method::Get, []) => Action::List(list_query(query)?),
        (&Method::Post, ["read-batch"]) => Action::Batch(read_json(req)?),
        (&Method::Post, ["read-all"]) => {
            let _: serde_json::Value = read_json(req)?;
            Action::ReadAll
        }
        (&Method::Post, [id, "read"]) => Action::Read(uuid(id)?, read_json::<ReadDraft>(req)?.read),
        (&Method::Post, ["seen"]) => Action::Seen(read_json::<SeenDraft>(req)?.ids),
        (&Method::Delete, [id]) => Action::Delete(uuid(id)?),
        _ => return Err(404),
    };
    let actor = actor?;
    let mut tx = db.transaction().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?;
    let changed = !matches!(action, Action::List(_));
    let body = match action {
        Action::List((unread_only, before)) => {
            let inbox = notifications::list_page(&mut tx, account.id, unread_only, before)
                .map_err(status)?;
            let names = board_names(&mut tx, account.id, &inbox.rows)?;
            let rows: Vec<_> = inbox
                .rows
                .into_iter()
                .map(|row| {
                    let name = names.get(&row.board_id).map_or("", String::as_str);
                    let visible = names.contains_key(&row.board_id);
                    wire(row, name, visible)
                })
                .collect();
            serde_json::to_vec(&serde_json::json!({
                "unread": inbox.unread,
                "has_more": inbox.has_more,
                "notifications": rows,
            }))
            .expect("serializable inbox")
        }
        Action::Read(id, read) => {
            let row = notifications::set_read(&mut tx, account.id, id, read).map_err(status)?;
            let names = board_names(&mut tx, account.id, std::slice::from_ref(&row))?;
            let name = names.get(&row.board_id).map_or("", String::as_str);
            serde_json::to_vec(&wire(row.clone(), name, names.contains_key(&row.board_id)))
                .expect("serializable notification")
        }
        Action::Seen(ids) => {
            notifications::mark_seen(&mut tx, account.id, &ids).map_err(status)?;
            b"true".to_vec()
        }
        Action::Batch(draft) => {
            let receipt =
                notifications::read_batch(&mut tx, account.id, &draft.ids, draft.undo.as_deref())
                    .map_err(status)?;
            serde_json::to_vec(&receipt).expect("receipt")
        }
        Action::ReadAll => {
            notifications::mark_all_read(&mut tx, account.id).map_err(status)?;
            b"true".to_vec()
        }
        Action::Delete(id) => {
            notifications::delete(&mut tx, account.id, id).map_err(status)?;
            b"true".to_vec()
        }
    };
    tx.commit().map_err(unavailable)?;
    if changed {
        hub.notifications_changed(account.id, None);
    }
    Ok((body, None))
}

enum Action {
    List((bool, Option<Uuid>)),
    Read(Uuid, bool),
    Seen(Vec<Uuid>),
    Batch(BatchDraft),
    ReadAll,
    Delete(Uuid),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadDraft {
    read: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchDraft {
    ids: Vec<Uuid>,
    undo: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeenDraft {
    ids: Vec<Uuid>,
}

fn wire(row: notifications::Notification, board_name: &str, visible: bool) -> serde_json::Value {
    serde_json::json!({
        "id": row.id,
        "board_id": row.board_id,
        "item_id": row.item_id,
        "automation_id": row.automation_id,
        "kind": row.kind,
        "title": row.title,
        "message": row.message,
        "push_eligible": visible && row.push_eligible,
        "dont_miss_root": row.dont_miss_root.filter(|_| visible),
        "sender_name": if visible { row.sender_name } else { String::new() },
        "excerpt": if visible { row.excerpt } else { None },
        "board_name": board_name,
        "item_name": if visible { row.item_name } else { String::new() },
        "automation_name": if visible { row.automation_name } else { None },
        "created_at": row.created_at,
        "created_at_iso": row.created_at_iso,
        "read_at": row.read_at,
        "seen_at": row.seen_at,
    })
}

/// Board display names live in the host's access catalog, not the board layer.
fn board_names(
    tx: &mut postgres::Transaction<'_>,
    account_id: Uuid,
    rows: &[notifications::Notification],
) -> Result<std::collections::HashMap<Uuid, String>, u16> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.board_id).collect();
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let mut visible = std::collections::HashSet::new();
    for id in ids
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>()
    {
        if let Some(board) = crate::BoardId::new(id) {
            if access::can_read_board(tx, account_id, board).map_err(unavailable)? {
                visible.insert(id);
            }
        }
    }
    Ok(tx
        .query(
            "SELECT board_id, name FROM board_policies WHERE board_id = ANY($1)",
            &[&ids],
        )
        .map_err(unavailable)?
        .into_iter()
        .filter_map(|row| {
            let id: Uuid = row.get(0);
            visible.contains(&id).then(|| (id, row.get(1)))
        })
        .collect())
}

fn uuid(raw: &str) -> Result<Uuid, u16> {
    Uuid::parse_str(raw)
        .ok()
        .and_then(|id| (!id.is_nil()).then_some(id))
        .ok_or(400u16)
}

/// Accept exactly one optional `unread=1`; a stale caller cannot silently
/// filter a different field.
fn list_query(query: &str) -> Result<(bool, Option<Uuid>), u16> {
    let mut unread = false;
    let mut before = None;
    let mut seen_unread = false;
    for pair in query.split('&').filter(|s| !s.is_empty()) {
        if pair == "unread=1" && !seen_unread {
            unread = true;
            seen_unread = true;
        } else if let Some(value) = pair.strip_prefix("before=") {
            if before.is_some() {
                return Err(400);
            }
            before = Some(uuid(value)?);
        } else {
            return Err(400);
        }
    }
    Ok((unread, before))
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!("notification inbox unavailable sqlstate={:?}", error.code());
    503
}

fn status(error: notifications::NotificationError) -> u16 {
    match error {
        notifications::NotificationError::Invalid => 422,
        notifications::NotificationError::Missing => 404,
        notifications::NotificationError::Database(error) => {
            log::error!("notification inbox sqlstate={:?}", error.code());
            500
        }
    }
}
