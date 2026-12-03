use crate::{ApiResult, access, realtime};
use boardcraft_board::{BoardId, ItemId, history};
use boardcraft_mobile_edit_client::ActivityEntry;
use postgres::Client;
use std::collections::HashSet;
use tiny_http::Method;
use uuid::Uuid;

pub(super) fn read_as(
    db: &mut Client,
    req: &dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    let (board, item) = path
        .strip_prefix("/navigation/activity/")
        .and_then(|s| s.split_once('/'))
        .ok_or(404u16)?;
    if req.method() != &Method::Get {
        return Err(404);
    }
    let board = board.parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let item = item.parse().ok().and_then(ItemId::new).ok_or(404u16)?;
    let actor = actor?;
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(&mut tx, &account, board, access::Operation::SelectedRead)?;
    realtime::current_row(&mut tx, board, item)
        .map_err(|_| 503u16)?
        .ok_or(404u16)?;
    let entries = history::entries(&mut tx, board, item).map_err(|_| 503u16)?;
    let columns: Vec<_> = entries
        .iter()
        .filter_map(|entry| entry.column_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let timers: HashSet<Uuid> = if columns.is_empty() {
        HashSet::new()
    } else {
        tx.query("SELECT id FROM board_columns WHERE board_id=$1 AND id=ANY($2) AND kind='time_tracking'", &[&board.as_uuid(), &columns])
            .map_err(|_| 503u16)?
            .into_iter()
            .map(|row| row.get(0))
            .collect()
    };
    let entries = entries
        .into_iter()
        .filter(|entry| match entry.column_id {
            Some(column) => !timers.contains(&column),
            None => !matches!(entry.field.as_str(), "GroupId" | "State"),
        })
        .map(|e| ActivityEntry {
            id: e.id,
            board_id: board.as_uuid(),
            item_id: item.as_uuid(),
            actor_id: e.actor_id,
            actor_name: e.actor_name,
            occurred_at: e.occurred_at,
            field: e.field,
            before: e.before,
            after: e.after,
            revision: e.revision,
        })
        .collect::<Vec<_>>();
    tx.commit().map_err(|_| 503u16)?;
    Ok((serde_json::to_vec(&entries).map_err(|_| 500u16)?, None))
}
