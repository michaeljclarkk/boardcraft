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
    let mut tx = db
        .build_transaction()
        .isolation_level(postgres::IsolationLevel::RepeatableRead)
        .start()
        .map_err(|_| 503u16)?;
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

use boardcraft_mobile_edit_client::{BoardLogEntry, BoardLogPage, BoardLogQuery};

pub(super) fn board_log(
    db: &mut Client,
    req: &dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    if req.method() != &Method::Get {
        return Err(404);
    }
    let (key, query) = path
        .strip_prefix("/navigation/board-log/")
        .and_then(|s| s.split_once('?'))
        .ok_or(404u16)?;
    let board = key.parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let raw = percent_encoding::percent_decode_str(query_value(query, "filters").ok_or(422u16)?)
        .decode_utf8()
        .map_err(|_| 422u16)?;
    let q: BoardLogQuery = serde_json::from_str(&raw).map_err(|_| 422u16)?;
    let export = query_value(query, "export") == Some("true");
    if q.offset > 1_000_000
        || q.search.encode_utf16().count() > 200
        || [&q.actor, &q.column, &q.group]
            .iter()
            .any(|s| s.len() > 1024)
        || (!q.since.is_empty()
            && (q.since.len() != 10
                || !q.since.bytes().enumerate().all(|(i, b)| {
                    if i == 4 || i == 7 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })))
    {
        return Err(422);
    }
    let mut tx = db
        .build_transaction()
        .isolation_level(postgres::IsolationLevel::RepeatableRead)
        .start()
        .map_err(|_| 503u16)?;
    let account = actor?.resolve(&mut tx)?;
    let can_write = access::authorize(&mut tx, &account, board, access::Operation::SelectedRead)?;
    let zone = crate::visual_context(&mut tx, account.id)
        .map_err(|_| 503u16)?
        .time_zone;
    let id = board.as_uuid();
    let mut page = BoardLogPage {
        actor_id: account.id,
        can_write,
        ..Default::default()
    };
    let limit = if export { 50001i64 } else { 51 };
    let offset = if export { 0 } else { i64::from(q.offset) };
    let activity = matches!(q.tab.as_str(), "" | "activity");
    if !activity && (export || !matches!(q.tab.as_str(), "updates" | "viewers")) {
        return Err(422);
    }
    if !q.since.is_empty()
        && !tx
            .query_one("SELECT pg_input_is_valid($1,'date')", &[&q.since])
            .map_err(|_| 503u16)?
            .get::<_, bool>(0)
    {
        return Err(422);
    }
    if activity {
        boardcraft_board::store::conversations::activity::prepare_board_activity(&mut tx, board)
            .map_err(|_| 503u16)?;
    }
    let result = (|| -> Result<(), postgres::Error> {
        page.today = tx
            .query_one(
                "SELECT to_char(now() AT TIME ZONE $1,'YYYY-MM-DD')",
                &[&zone],
            )?
            .get(0);
        if activity && !export {
            page.actors=tx.query("SELECT DISTINCT actor_name FROM board_activity_log WHERE board_id=$1 ORDER BY actor_name",&[&id])?.into_iter().map(|r|r.get(0)).collect();
            page.groups = tx
                .query(
                    "SELECT name FROM board_groups WHERE board_id=$1 AND active ORDER BY position",
                    &[&id],
                )?
                .into_iter()
                .map(|r| r.get(0))
                .collect();
            page.columns=tx.query("SELECT DISTINCT column_name FROM board_activity_log WHERE board_id=$1 AND column_name<>'' ORDER BY column_name",&[&id])?.into_iter().map(|r|r.get(0)).collect();
        }
        let source=match q.tab.as_str(){
            "viewers"=>"SELECT v.account_id::text AS event_id,NULL::uuid AS item_id,'' AS item_name,a.username AS actor_name,v.visited_at AS occurred_at,'Viewed board' AS description,'' AS column_name,'' AS before_value,'' AS after_value,0::bigint AS revision,'' AS before_color,'' AS after_color,NULL::uuid AS undo_id,'' AS undo_status,false AS ai,'' AS group_name FROM board_visits v JOIN accounts a ON a.id=v.account_id WHERE v.board_id=$1",
            "updates"=>"SELECT p.id::text,p.item_id,i.title,coalesce(a.username,'Unknown user'),p.created_at,p.body,'','','',i.revision,'','',NULL::uuid,'',false,g.name FROM item_updates p JOIN board_items i ON i.board_id=p.board_id AND i.id=p.item_id JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id LEFT JOIN accounts a ON a.id=p.author_id WHERE p.board_id=$1 AND p.parent_id IS NULL AND NOT p.deleted AND i.state=0 AND g.active AND NOT g.deleted
                AND (i.parent_item_id IS NULL OR EXISTS (SELECT 1 FROM board_items parent JOIN board_groups pg ON pg.board_id=parent.board_id AND pg.id=parent.group_id
                WHERE parent.board_id=i.board_id AND parent.id=i.parent_item_id AND parent.state=0 AND pg.active AND NOT pg.deleted))",
            _=>"SELECT l.event_id,l.item_id,coalesce(l.item_name,i.title,''),l.actor_name,l.occurred_at,l.description,l.column_name,l.before_value,l.after_value,l.revision,coalesce(l.before_color,''),coalesce(l.after_color,''),
                CASE WHEN r.owner_id=$11 AND t.id IS NOT NULL AND l.column_name='Name' THEN r.activity_id END,
                CASE WHEN r.undone_by IS NOT NULL THEN 'undone' WHEN i.revision=l.revision AND i.title=l.after_value AND i.state=0 AND g.active AND t.state NOT IN ('queued','running')
                    AND NOT EXISTS(SELECT 1 FROM automations au WHERE au.board_id=l.board_id AND au.enabled AND NOT au.archived)
                    AND NOT EXISTS(SELECT 1 FROM pal_activity_receipts other WHERE other.tool_receipt_id=r.tool_receipt_id AND other.activity_id<>r.activity_id) THEN 'ready' ELSE 'conflict' END,
                r.activity_id IS NOT NULL,g.name
                FROM board_activity_log l LEFT JOIN board_items i ON i.board_id=l.board_id AND i.id=l.item_id
                LEFT JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id
                LEFT JOIN pal_activity_receipts r ON r.activity_id=l.activity_id
                LEFT JOIN pal_turns t ON t.id=r.turn_id AND t.owner_id=r.owner_id
                WHERE l.board_id=$1"
        };
        let sql = format!(
            r#"WITH log(event_id,item_id,item_name,actor_name,stamp,description,field,old_value,new_value,revision,old_color,new_color,undo_id,undo_status,ai,group_name) AS ({source})
            SELECT event_id,item_id,item_name,actor_name,
            coalesce(to_char(stamp AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),''),
            coalesce(to_char(stamp AT TIME ZONE $2,'YYYY-MM-DD'),''),coalesce(to_char(stamp AT TIME ZONE $2,'HH24:MI'),''),
            description,field,old_value,new_value,revision,old_color,new_color,undo_id,undo_status,coalesce(group_name,'')
            FROM log WHERE ($3='' OR actor_name=$3) AND ($4='' OR field=$4) AND ($5='' OR group_name=$5)
            AND ($6='' OR stamp>=NULLIF($6,'')::date::timestamp AT TIME ZONE $2)
            AND (NOT $7 OR ai) AND ($8='' OR strpos(lower(concat_ws(' ',item_name,actor_name,description,field,old_value,new_value)),$8)>0)
            AND $11::uuid IS NOT NULL ORDER BY stamp DESC NULLS LAST,event_id DESC LIMIT $9 OFFSET $10"#
        );
        let rows = tx.query(
            &sql,
            &[
                &id,
                &zone,
                &q.actor,
                &q.column,
                &q.group,
                &q.since,
                &q.ai_only,
                &q.search.trim().to_lowercase(),
                &limit,
                &offset,
                &account.id,
            ],
        )?;
        page.has_more = rows.len() == limit as usize;
        for r in rows.into_iter().take(limit as usize - 1) {
            let undo_id = if can_write { r.try_get(14)? } else { None };
            page.entries.push(BoardLogEntry {
                post: None,
                field_kind: String::new(),
                group_name: r.try_get(16)?,
                id: r.try_get(0)?,
                item_id: r.try_get(1)?,
                item_name: r.try_get(2)?,
                actor_name: r.try_get(3)?,
                occurred_at: r.try_get(4)?,
                local_date: r.try_get(5)?,
                local_time: r.try_get(6)?,
                description: r.try_get(7)?,
                field: r.try_get(8)?,
                before: r.try_get(9)?,
                after: r.try_get(10)?,
                revision: r.try_get(11)?,
                before_color: r.try_get(12)?,
                after_color: r.try_get(13)?,
                undo_id,
                undo_status: if undo_id.is_some() {
                    r.try_get(15)?
                } else {
                    String::new()
                },
            });
        }
        Ok(())
    })();
    result.map_err(|err| {
        log::error!("Board activity query failed: {err:?}");
        503u16
    })?;
    if activity && !export && !page.entries.is_empty() {
        // Old and imported activity predates color snapshots. Decorate only
        // exact, unambiguous matches without replacing a stored label or color.
        let kinds = tx.query(
            "SELECT title, min(kind::text) FROM board_columns WHERE board_id=$1 GROUP BY title HAVING count(DISTINCT kind)=1",
            &[&id],
        ).map_err(|_| 503u16)?;
        let kinds: HashMap<&str, &str> = kinds.iter().map(|r| (r.get(0), r.get(1))).collect();
        let colors = tx
            .query(
                "SELECT c.title,l.label,min(l.color)
            FROM status_labels l JOIN board_columns c ON c.id=l.column_id
            WHERE c.board_id=$1 AND c.kind='status' AND l.label<>''
            GROUP BY c.title,l.label HAVING count(DISTINCT l.color)=1",
                &[&id],
            )
            .map_err(|_| 503u16)?;
        let mut labels = HashMap::<(&str, &str), &str>::new();
        for row in &colors {
            labels.insert((row.get(0), row.get(1)), row.get(2));
        }
        for entry in &mut page.entries {
            if let Some(kind) = kinds.get(entry.field.as_str()) {
                entry.field_kind.push_str(kind);
            }
            for (value, color) in [
                (&entry.before, &mut entry.before_color),
                (&entry.after, &mut entry.after_color),
            ] {
                if color.is_empty()
                    && let Some(found) = labels.get(&(entry.field.as_str(), value.as_str()))
                {
                    color.push_str(found);
                }
            }
        }
    }
    if q.tab == "updates" {
        let ids: Vec<Uuid> = page
            .entries
            .iter()
            .filter_map(|e| e.id.parse().ok())
            .collect();
        let (posts, targets) =
            boardcraft_board::store::conversations::board_updates(&mut tx, board, account.id, &ids)
                .map_err(|_| 503u16)?;
        let mut posts: HashMap<_, _> =
            crate::conversations::present_posts(&mut tx, posts, &account, can_write)
                .map_err(|_| 503u16)?
                .into_iter()
                .map(|p| (p.id.to_string(), p))
                .collect();
        for entry in &mut page.entries {
            entry.post = posts.remove(&entry.id);
        }
        page.mention_targets = targets
            .into_iter()
            .map(|t| boardcraft_mobile_edit_client::PostMentionTarget {
                id: t.id,
                label: t.label,
                kind: t.kind,
                can_mention: t.can_mention,
            })
            .collect();
    }
    let body = if export {
        if page.has_more {
            return Err(422);
        }
        let name: String = tx
            .query_one("SELECT name FROM board_policies WHERE board_id=$1", &[&id])
            .map_err(|_| 503u16)?
            .get(0);
        let bytes = history::workbook(page.entries.iter().map(|e| {
            [
                e.occurred_at.as_str(),
                &name,
                &e.item_name,
                &e.actor_name,
                &e.description,
                &e.field,
                &e.before,
                &e.after,
            ]
        }))
        .map_err(|_| 500u16)?;
        serde_json::to_vec(&bytes)
    } else {
        page.server_time_ms = Some(
            tx.query_one(
                "SELECT floor(extract(epoch FROM clock_timestamp()) * 1000)::bigint",
                &[],
            )
            .map_err(|_| 503u16)?
            .get(0),
        );
        serde_json::to_vec(&page)
    }
    .map_err(|_| 500u16)?;
    tx.commit().map_err(|_| 503u16)?;
    Ok((body, None))
}

/// Only user-facing fields from explicit structure commands are recorded. Take both
/// snapshots under the board lock so temporary positions and retries never leak.
type Fields = std::collections::BTreeMap<String, String>;
pub(super) struct Structure {
    board: Uuid,
    rows: std::collections::BTreeMap<(String, String), Fields>,
}

impl Structure {
    pub(super) fn capture(tx: &mut postgres::Transaction<'_>, board: Uuid) -> Result<Self, u16> {
        tx.query_one("SELECT id FROM boards WHERE id=$1 FOR UPDATE", &[&board])
            .map_err(|_| 503u16)?;
        let mut rows = std::collections::BTreeMap::new();
        for row in tx.query("SELECT 'board',board_id::text,jsonb_build_object('Name',name,'WorkspaceId',workspace_id,'State',state,'Position',position)::text FROM board_policies WHERE board_id=$1
            UNION ALL SELECT 'group',id,jsonb_build_object('Name',name,'Color',colour,'State',CASE WHEN deleted THEN 'Deleted' WHEN active THEN 'Active' ELSE 'Archived' END,'Position',position)::text FROM board_groups WHERE board_id=$1
            UNION ALL SELECT 'column',id::text,jsonb_build_object('Name',title,'Kind',kind,'State',state,'Position',position,'Width',width)::text FROM board_columns WHERE board_id=$1
            UNION ALL SELECT 'label',l.column_id::text||':'||l.key,jsonb_build_object('Name',l.label,'Color',l.color,'Position',l.position,'State',l.state)::text FROM status_labels l JOIN board_columns c ON c.id=l.column_id WHERE c.board_id=$1",
            &[&board]).map_err(|_|503u16)?{
            let values:serde_json::Map<String,serde_json::Value>=serde_json::from_str(row.get(2)).map_err(|_|503u16)?;
            let fields=values.into_iter().filter(|(_,v)|!v.is_null()).map(|(k,v)|(k,v.as_str().map(str::to_owned).unwrap_or_else(||v.to_string()))).collect();
            rows.insert((row.get(0),row.get(1)),fields);
        }
        Ok(Self { board, rows })
    }
    pub(super) fn record(
        mut self,
        tx: &mut postgres::Transaction<'_>,
        actor: Uuid,
    ) -> Result<(), u16> {
        let final_rows = Self::capture(tx, self.board)?.rows;
        let mut add = |name: &str,
                       description: String,
                       field: &str,
                       before: &str,
                       after: &str|
         -> Result<(), u16> {
            tx.execute("INSERT INTO board_structure_activity(board_id,actor_id,actor_name,target_name,description,field,before_value,after_value)
                SELECT $1,id,username,$3,$4,$5,left($6,1000),left($7,1000) FROM accounts WHERE id=$2",
                &[&self.board,&actor,&name,&description,&field,&before,&after]).map_err(|_|503u16)?;
            Ok(())
        };
        for (key, fields) in final_rows {
            let name = fields.get("Name").map_or("", String::as_str);
            let Some(old) = self.rows.remove(&key) else {
                add(name, format!("Created {}", key.0), "", "", "")?;
                continue;
            };
            for (field, after) in &fields {
                let before = old.get(field).map_or("", String::as_str);
                if before != after {
                    add(name, format!("Changed {field}"), field, before, after)?;
                }
            }
        }
        for ((kind, _), fields) in self.rows {
            add(
                fields.get("Name").map_or("", String::as_str),
                format!("Removed {kind}"),
                "",
                "",
                "",
            )?;
        }
        Ok(())
    }
}
