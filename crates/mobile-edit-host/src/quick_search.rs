//! The phone's bounded, access-filtered search and personal recent destinations.
use crate::{ApiResult, access, read_json};
use boardcraft_mobile_edit_client::{QuickSearchKind, QuickSearchPage, QuickSearchRow};
use postgres::{Client, Row, Transaction};
use tiny_http::Method;
use uuid::Uuid;

const PAGE_SIZE: i64 = 20;

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    let actor = actor?;
    let mut tx = db.transaction().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?.id;
    let (path, parameters) = path.split_once('?').unwrap_or((path, ""));
    let body = match (req.method(), path) {
        (&Method::Get, "/navigation/quick-search") => {
            let mut query = None;
            let mut offset = None;
            for parameter in parameters.split('&') {
                match parameter.split_once('=') {
                    Some(("query", value)) if query.is_none() => {
                        query = Some(
                            percent_encoding::percent_decode_str(value)
                                .decode_utf8()
                                .map_err(|_| 422u16)?,
                        );
                    }
                    Some(("offset", value)) if offset.is_none() => {
                        offset = Some(value.parse::<i64>().map_err(|_| 422u16)?);
                    }
                    _ => return Err(422),
                }
            }
            let page = read(
                &mut tx,
                account,
                query.as_deref().ok_or(422u16)?,
                offset.ok_or(422u16)?,
            )?;
            serde_json::to_vec(&page).expect("serializable Quick Search")
        }
        (&Method::Put, "/navigation/quick-search/visit") if parameters.is_empty() => {
            let visit = read_json::<Visit>(req)?;
            record_visit(&mut tx, account, visit)?;
            b"true".to_vec()
        }
        _ => return Err(404),
    };
    tx.commit().map_err(unavailable)?;
    Ok((body, None))
}

fn candidates() -> String {
    format!(
        "WITH visible_workspaces AS (
             SELECT w.id,w.name FROM workspaces w WHERE {}
         ), visible_boards AS (
             SELECT b.board_id AS id,b.name,w.name AS workspace_name
             FROM board_policies b JOIN visible_workspaces w ON w.id=b.workspace_id
             WHERE {}
         ), candidates AS (
             SELECT 'board' AS kind,b.id,b.id AS board_id,b.name AS title,
                    concat_ws(' · ',b.name,b.workspace_name) AS subtitle,
                    NULL::timestamptz AS created_at,0 AS kind_order FROM visible_boards b
             UNION ALL
             SELECT 'item',i.id,b.id,i.title,concat_ws(' · ',b.name,b.workspace_name),i.created_at,1
             FROM board_items i JOIN visible_boards b ON b.id=i.board_id
             JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
             WHERE i.state=0 AND g.active AND NOT g.deleted
             AND (i.parent_item_id IS NULL OR EXISTS (
                SELECT 1 FROM board_items p JOIN board_groups pg ON (pg.board_id,pg.id)=(p.board_id,p.group_id)
                WHERE (p.board_id,p.id)=(i.board_id,i.parent_item_id) AND p.state=0 AND pg.active AND NOT pg.deleted))
             UNION ALL
             SELECT 'workspace',w.id,NULL,w.name,w.name,NULL,2 FROM visible_workspaces w
         )",
        access::workspace_visible(""),
        access::board_visible("")
    )
}

fn query_text(query: &str) -> Result<&str, u16> {
    if query.encode_utf16().count() > 240 || query.chars().any(char::is_control) {
        return Err(422);
    }
    Ok(query.trim())
}

fn read(
    tx: &mut Transaction<'_>,
    account: Uuid,
    query: &str,
    offset: i64,
) -> Result<QuickSearchPage, u16> {
    let query = query_text(query)?;
    if !(0..=50_000).contains(&offset) {
        return Err(422);
    }
    if query.is_empty() {
        let recents = tx
            .query(
                "SELECT query FROM quick_search_queries WHERE account_id=$1
             ORDER BY searched_at DESC,query LIMIT 8",
                &[&account],
            )
            .map_err(unavailable)?
            .into_iter()
            .map(|row| row.get(0))
            .collect();
        let sql = format!(
            "{}, visits AS (
                SELECT kind,target_id,visited_at FROM quick_search_visits WHERE account_id=$1
                UNION ALL
                SELECT 'board',board_id,visited_at FROM board_visits WHERE account_id=$1
             )
             SELECT c.kind,c.id,c.board_id,c.title,c.subtitle FROM visits v
             JOIN candidates c ON (c.kind,c.id)=(v.kind,v.target_id)
             ORDER BY v.visited_at DESC,c.kind_order,c.id LIMIT $2",
            candidates()
        );
        let rows = tx
            .query(&sql, &[&account, &PAGE_SIZE])
            .map_err(unavailable)?;
        return Ok(QuickSearchPage {
            rows: rows.iter().map(result_row).collect(),
            recents,
            total: 0,
            has_more: false,
        });
    }
    let term = if query.len() >= 2 {
        query
            .strip_prefix('"')
            .and_then(|query| query.strip_suffix('"'))
            .unwrap_or(query)
    } else {
        query
    };
    let sql = format!(
        "{}, term AS (SELECT lower(normalize($2::text,NFC) COLLATE \"und-x-icu\") AS value),
         matched AS MATERIALIZED (
             SELECT c.*,CASE WHEN t.value<>'' AND normalized.title=t.value THEN 0
                             WHEN t.value<>'' AND starts_with(normalized.title,t.value) THEN 1
                             ELSE 2 END AS relevance
             FROM candidates c CROSS JOIN term t
             CROSS JOIN LATERAL (SELECT lower(normalize(c.title,NFC) COLLATE \"und-x-icu\") AS title) normalized
             WHERE strpos(normalized.title,t.value)>0
         ), counts AS (SELECT count(*) AS total FROM matched)
         SELECT p.kind,p.id,p.board_id,p.title,p.subtitle,counts.total
         FROM counts LEFT JOIN LATERAL (
             SELECT * FROM matched
             ORDER BY relevance,kind_order,created_at DESC NULLS LAST,title,id OFFSET $3 LIMIT $4
         ) p ON true
         ORDER BY p.relevance,p.kind_order,p.created_at DESC NULLS LAST,p.title,p.id", candidates()
    );
    let rows = tx
        .query(&sql, &[&account, &term, &offset, &PAGE_SIZE])
        .map_err(unavailable)?;
    let total: i64 = rows[0].get(5);
    let rows: Vec<_> = rows
        .iter()
        .filter(|row| row.get::<_, Option<Uuid>>(1).is_some())
        .map(result_row)
        .collect();
    Ok(QuickSearchPage {
        has_more: offset + (rows.len() as i64) < total,
        total: total as usize,
        rows,
        recents: Vec::new(),
    })
}

fn result_row(row: &Row) -> QuickSearchRow {
    QuickSearchRow {
        kind: match row.get::<_, &str>(0) {
            "board" => QuickSearchKind::Board,
            "item" => QuickSearchKind::Item,
            "workspace" => QuickSearchKind::Workspace,
            _ => unreachable!("candidate kinds are fixed"),
        },
        id: row.get(1),
        board_id: row.get(2),
        title: row.get(3),
        subtitle: row.get(4),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Visit {
    board_id: Option<Uuid>,
    kind: QuickSearchKind,
    id: Uuid,
    query: String,
}

fn record_visit(tx: &mut Transaction<'_>, account: Uuid, visit: Visit) -> Result<(), u16> {
    let query = query_text(&visit.query)?;
    let kind = match visit.kind {
        QuickSearchKind::Board => "board",
        QuickSearchKind::Item => "item",
        QuickSearchKind::Workspace => "workspace",
    };
    // The account lock serializes the upsert and retention across simultaneous visits.
    // Use the same lock namespace for both collections.
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        &[&format!("boardcraft.quick-search:{account}")],
    )
    .map_err(unavailable)?;
    let sql = format!(
        "{} SELECT 1 FROM candidates WHERE kind=$2 AND id=$3 AND ($4::uuid IS NULL OR board_id=$4)",
        candidates()
    );
    tx.query_opt(&sql, &[&account, &kind, &visit.id, &visit.board_id])
        .map_err(unavailable)?
        .ok_or(404u16)?;
    if visit.kind != QuickSearchKind::Board {
        tx.execute(
            "INSERT INTO quick_search_visits (account_id,kind,target_id)
             VALUES ($1,$2,$3) ON CONFLICT (account_id,kind,target_id)
             DO UPDATE SET visited_at=clock_timestamp()",
            &[&account, &kind, &visit.id],
        )
        .map_err(unavailable)?;
        tx.execute(
            "DELETE FROM quick_search_visits WHERE account_id=$1 AND (kind,target_id) IN (
               SELECT kind,target_id FROM quick_search_visits WHERE account_id=$1
               ORDER BY visited_at DESC,kind,target_id OFFSET 100)",
            &[&account],
        )
        .map_err(unavailable)?;
    }
    if query.encode_utf16().count() > 2 {
        tx.execute(
            "INSERT INTO quick_search_queries (account_id,query) VALUES ($1,$2)
             ON CONFLICT (account_id,query) DO UPDATE SET searched_at=clock_timestamp()",
            &[&account, &query],
        )
        .map_err(unavailable)?;
        tx.execute(
            "DELETE FROM quick_search_queries WHERE account_id=$1 AND query IN (
               SELECT query FROM quick_search_queries WHERE account_id=$1
               ORDER BY searched_at DESC,query OFFSET 20)",
            &[&account],
        )
        .map_err(unavailable)?;
    }
    Ok(())
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!("quick search unavailable sqlstate={:?}", error.code());
    503
}
