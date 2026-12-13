use crate::{ApiResult, access, realtime};
use boardcraft_board::{BoardId, ItemId, history};
use boardcraft_mobile_edit_client::ActivityEntry;
use postgres::Client;
use std::collections::{HashMap, HashSet};
use tiny_http::Method;
use uuid::Uuid;

pub(super) fn read_captured_as(
    db: &mut Client,
    req: &dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    if req.method() != &Method::Get {
        return Err(404);
    }
    let target = path
        .strip_prefix("/navigation/captured-activity/")
        .ok_or(404u16)?;
    let (target, query) = target.split_once('?').unwrap_or((target, ""));
    let (board, item) = target.split_once('/').ok_or(404u16)?;
    let board = board.parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let item = item.parse().ok().and_then(ItemId::new).ok_or(404u16)?;
    let offset = query_value(query, "offset")
        .unwrap_or("0")
        .parse::<u32>()
        .map_err(|_| 422u16)?;
    let search = percent_encoding::percent_decode_str(query_value(query, "search").unwrap_or(""))
        .decode_utf8()
        .map_err(|_| 422u16)?
        .into_owned();
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor?.resolve(&mut tx)?;
    access::authorize(&mut tx, &account, board, access::Operation::SelectedRead)?;
    let page = boardcraft_board::store::conversations::activity::read(
        &mut tx, board, item, offset, &search,
    )
    .map_err(|error| match error {
        boardcraft_board::store::conversations::ConversationError::Missing => 404u16,
        boardcraft_board::store::conversations::ConversationError::Invalid => 422,
        _ => 503,
    })?;
    let zone = crate::visual_context(&mut tx, account.id)
        .map_err(|_| 503u16)?
        .time_zone;
    let stamps: Vec<_> = page
        .entries
        .iter()
        .filter_map(|entry| entry.occurred_at.as_deref())
        .collect();
    let local: HashMap<String,(String,String)> = tx.query("SELECT stamp,to_char(stamp::timestamptz AT TIME ZONE $2,'YYYY-MM-DD'),to_char(stamp::timestamptz AT TIME ZONE $2,'HH24:MI') FROM unnest($1::text[]) stamp", &[&stamps,&zone]).map_err(|_|503u16)?.into_iter().map(|row| (row.get(0),(row.get(1),row.get(2)))).collect();
    let entries = page
        .entries
        .into_iter()
        .map(|entry| {
            let localized = entry
                .occurred_at
                .as_ref()
                .and_then(|stamp| local.get(stamp));
            boardcraft_mobile_edit_client::CapturedActivityEntry::new(
                entry.id,
                entry.actor_name,
                entry.occurred_at,
                entry.description,
                entry.column_name,
                entry.previous_value,
                entry.current_value,
            )
            .with_local_timestamp(
                localized.map(|value| value.0.clone()),
                localized.map(|value| value.1.clone()),
            )
        })
        .collect();
    let page = boardcraft_mobile_edit_client::CapturedActivityPage::new(
        board.as_uuid(),
        item.as_uuid(),
        offset,
        search.trim().into(),
        entries,
        page.total_count,
        page.has_more,
    )
    .with_capture(page.captured_at, page.notice);
    tx.commit().map_err(|_| 503u16)?;
    Ok((serde_json::to_vec(&page).map_err(|_| 500u16)?, None))
}

pub(super) fn read_as(
    db: &mut Client,
    req: &dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    if req.method() != &Method::Get {
        return Err(404);
    }
    let target = path.strip_prefix("/navigation/activity/").ok_or(404u16)?;
    let (target, query) = target.split_once('?').unwrap_or((target, ""));
    let (board, item) = match target.split_once('/') {
        Some((board, item)) => (board, Some(item)),
        None => (target, None),
    };
    let board = board.parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let item = item
        .map(|item| item.parse().ok().and_then(ItemId::new).ok_or(404u16))
        .transpose()?;
    let actor = actor?;
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(&mut tx, &account, board, access::Operation::SelectedRead)?;
    let entries = match item {
        Some(item) => {
            realtime::current_row(&mut tx, board, item)
                .map_err(|_| 503u16)?
                .ok_or(404u16)?;
            history::entries(&mut tx, board, item).map_err(|_| 503u16)?
        }
        None => {
            let offset = query_value(query, "offset")
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(0)
                .max(0);
            let limit = query_value(query, "limit")
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(200)
                .clamp(1, 500);
            history::board_entries(&mut tx, board, offset, limit).map_err(|_| 503u16)?
        }
    };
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
    let item_scope = item.is_some();
    let group_names: HashMap<String, String> = if item_scope {
        HashMap::new()
    } else {
        let ids: HashSet<String> = entries
            .iter()
            .filter(|entry| entry.column_id.is_none() && entry.field == "GroupId")
            .flat_map(|entry| [entry.before.clone(), entry.after.clone()])
            .filter(|value| !value.is_empty())
            .collect();
        if ids.is_empty() {
            HashMap::new()
        } else {
            let ids: Vec<String> = ids.into_iter().collect();
            tx.query(
                "SELECT id,name FROM board_groups WHERE board_id=$1 AND id=ANY($2)",
                &[&board.as_uuid(), &ids],
            )
            .map_err(|_| 503u16)?
            .into_iter()
            .map(|row| (row.get(0), row.get(1)))
            .collect()
        }
    };
    let entries = entries
        .into_iter()
        .filter(|entry| {
            // The item feed leaves structural moves and timer spans to their
            // dedicated surfaces. The board log is the whole audit trail, so
            // archive/restore, moves and every captured change stay visible.
            if !item_scope {
                return true;
            }
            match entry.column_id {
                Some(column) => !timers.contains(&column),
                None => !matches!(entry.field.as_str(), "GroupId" | "State"),
            }
        })
        .map(|e| ActivityEntry {
            id: e.id,
            board_id: board.as_uuid(),
            item_id: e.item_id,
            actor_id: e.actor_id,
            actor_name: e.actor_name,
            occurred_at: e.occurred_at,
            field: e.field,
            before: group_names.get(&e.before).cloned().unwrap_or(e.before),
            after: group_names.get(&e.after).cloned().unwrap_or(e.after),
            revision: e.revision,
        })
        .collect::<Vec<_>>();
    tx.commit().map_err(|_| 503u16)?;
    Ok((serde_json::to_vec(&entries).map_err(|_| 500u16)?, None))
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key).then_some(value)
    })
}
