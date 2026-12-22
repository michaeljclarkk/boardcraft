//! Authorized Connect boards transport; persistence rules remain in board::store.
use crate::{ApiError, ApiResult, access, read_json};
use boardcraft_api::{
    CellValue, ColumnKind, ConnectionCell, ConnectionItemChoice, ConnectionItemPage,
    ConnectionLink, ConnectionPreview, SaveBoardConnections, StatusChoice, StatusLabels, TeamName,
};
use boardcraft_board::{BoardId, ItemId, store};
use postgres::Client;
use tiny_http::Method;
use uuid::Uuid;

#[derive(Default)]
struct Query {
    search: String,
    offset: u32,
    target: Option<Uuid>,
}
fn query(raw: &str, items: bool) -> Result<Query, u16> {
    let mut result = Query::default();
    let mut keys = std::collections::HashSet::new();
    if !raw.is_empty() {
        for pair in raw.split('&') {
            let (key, value) = pair.split_once('=').ok_or(400u16)?;
            if !keys.insert(key) {
                return Err(400);
            }
            let bytes = value.as_bytes();
            for (index, byte) in bytes.iter().enumerate() {
                if *byte == b'%'
                    && (bytes.get(index + 1).is_none_or(|b| !b.is_ascii_hexdigit())
                        || bytes.get(index + 2).is_none_or(|b| !b.is_ascii_hexdigit()))
                {
                    return Err(400);
                }
            }
            let value = percent_encoding::percent_decode_str(value)
                .decode_utf8()
                .map_err(|_| 400u16)?;
            match key {
                "search" => result.search = value.into_owned(),
                "offset" => {
                    let digits = value
                        .strip_prefix('-')
                        .or_else(|| value.strip_prefix('+'))
                        .unwrap_or(&value);
                    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(400);
                    }
                    let offset: i64 = value.parse().map_err(|_| 422u16)?;
                    if !(0..=100_000).contains(&offset) {
                        return Err(422);
                    }
                    result.offset = offset as u32;
                }
                "target_board" if items => {
                    result.target = Some(
                        value
                            .parse::<Uuid>()
                            .ok()
                            .filter(|id| !id.is_nil())
                            .ok_or(400u16)?,
                    )
                }
                _ => return Err(400),
            }
        }
    }
    if result.search.encode_utf16().count() > 240 {
        return Err(422);
    }
    if items && result.target.is_none() {
        return Err(400);
    }
    result.search = result.search.trim().to_owned();
    Ok(result)
}

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &crate::realtime::Hub,
) -> ApiResult<ApiError> {
    let actor = actor?;
    let (path, raw) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<_> = path
        .strip_prefix("/navigation/connections/")
        .ok_or(404u16)?
        .split('/')
        .collect();
    let board = parts
        .first()
        .and_then(|v| v.parse().ok())
        .and_then(BoardId::new)
        .ok_or(404u16)?;
    enum Action {
        Preview(ItemId),
        Boards(Query),
        Items(Uuid, Query),
        Read(Uuid, ItemId),
        Save(Uuid, ItemId, SaveBoardConnections),
    }
    let action = match (req.method(), parts.as_slice()) {
        (&Method::Get, [_, "preview", item]) if raw.is_empty() => {
            if req.body_length().unwrap_or(0) != 0
                || req
                    .headers()
                    .iter()
                    .any(|header| header.field.equiv("Transfer-Encoding"))
            {
                return Err(400.into());
            }
            Action::Preview(item.parse().ok().and_then(ItemId::new).ok_or(404u16)?)
        }
        (&Method::Get, [_, "boards"]) => Action::Boards(query(raw, false)?),
        (&Method::Get, [_, column, "items"]) => {
            Action::Items(column.parse().map_err(|_| 404u16)?, query(raw, true)?)
        }
        (&Method::Get, [_, column, item]) if raw.is_empty() => Action::Read(
            column.parse().map_err(|_| 404u16)?,
            item.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
        ),
        (&Method::Put, [_, column, item]) if raw.is_empty() => Action::Save(
            column.parse().map_err(|_| 404u16)?,
            item.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
            read_json(req)?,
        ),
        _ => return Err(404.into()),
    };
    let changed_item = match &action {
        Action::Save(_, item, _) => Some(item.as_uuid()),
        _ => None,
    };
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    let can_edit = access::authorize(
        &mut tx,
        &account,
        board,
        if matches!(action, Action::Save(..)) {
            access::Operation::SelectedWrite
        } else {
            access::Operation::SelectedRead
        },
    )?;
    let body = match action {
        Action::Preview(item) => {
            // SelectedRead above is evaluated on every request/retry, before names.
            let row = tx.query_opt(
                "SELECT b.name,i.title,g.id,g.name,g.colour FROM board_policies b
                 JOIN board_items i ON i.board_id=b.board_id
                 JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
                 WHERE b.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active
                 FOR SHARE OF b,i,g", &[&board.as_uuid(), &item.as_uuid()]
            ).map_err(|_| 503u16)?.ok_or(404u16)?;
            let columns = crate::column_cells::read_table(&mut tx, board, account.id, false, Some(item))?;
            let mut status_labels = Vec::new();
            for column in &columns.columns {
                if column.kind == ColumnKind::Status {
                    let choices = boardcraft_board::columns::read_status_labels(&mut tx, board, column.id)
                        .map_err(crate::columns::status)?.into_iter().map(|choice| StatusChoice {
                            key: choice.key, label: choice.label, color: choice.color, state: choice.state,
                        }).collect();
                    status_labels.push(StatusLabels { actor_id: account.id, column_id: column.id, choices, can_edit: false });
                }
            }
            let people = access::connection_people(&mut tx, board)?;
            let mut preview = ConnectionPreview::new(board.as_uuid(), item.as_uuid(),
                row.get(0), row.get(1), row.get(2), row.get(3), row.get(4), columns, status_labels, people);
            preview.extensions = hub.plugins.ui(&mut tx, |id| id == board.as_uuid())
                .remove(&board.as_uuid()).unwrap_or_default();
            preview.can_edit = can_edit;
            preview.can_approve = can_edit && account.role == boardcraft_account::Role::Owner;
            // Only resolve principals present on this authorized item, including retained
            // assignments to teams no longer offered by the picker.
            let team_ids: Vec<Uuid> = preview.columns.cells.iter()
                .filter_map(|cell| match &cell.value {
                    CellValue::People(Some(value)) => Some(value.people()),
                    _ => None,
                })
                .flatten()
                .filter_map(|id| id.strip_prefix("team:")?.parse().ok())
                .collect();
            if !team_ids.is_empty() {
                preview.team_names = tx.query(
                    "SELECT id,name FROM teams WHERE id=ANY($1) ORDER BY id", &[&team_ids]
                ).map_err(|_| 503u16)?.into_iter()
                    .map(|row| TeamName { id: row.get(0), name: row.get(1) })
                    .collect();
            }
            serde_json::to_vec(&preview)
        }
        Action::Boards(query) => {
            serde_json::to_vec(&access::connection_board_page(&mut tx, account.id, &query.search, query.offset)?)
        }
        Action::Items(column, query) => {
            let target = query.target.ok_or(400u16)?;
            let visible = access::visible_connection_boards(&mut tx, account.id, &[target])?;
            let target_name = visible.iter().find(|entry| entry.id == target).ok_or(403u16)?.name.clone();
            access::authorize(&mut tx, &account, BoardId::new(target).ok_or(404u16)?, access::Operation::SelectedRead)?;
            let config = tx.query_opt(
                "SELECT $3=ANY(connected_board_ids),kind='dependency' FROM board_columns
                 WHERE board_id=$1 AND id=$2 AND kind IN ('connect_boards','dependency') AND state=0 FOR SHARE",
                &[&board.as_uuid(), &column, &target],
            ).map_err(|_| 503u16)?.ok_or(404u16)?;
            if !config.get::<_, bool>(0) { return Err(422.into()); }
            let dependency: bool = config.get(1);
            let rows = tx.query(
                "SELECT i.id,i.title,g.id,g.name,g.colour FROM board_items i
                 JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
                 WHERE i.board_id=$1 AND i.state=0 AND g.active AND strpos(lower(i.title),lower($2))>0
                 AND (NOT $4 OR i.parent_item_id IS NULL OR EXISTS (
                     SELECT 1 FROM board_items p WHERE (p.board_id,p.id)=(i.board_id,i.parent_item_id) AND p.state=0))
                 ORDER BY g.position,g.id,i.position,i.id LIMIT 51 OFFSET $3",
                &[&target, &query.search, &i64::from(query.offset), &dependency],
            ).map_err(|error| { log::error!("connection_items sqlstate={:?}", error.code()); 503u16 })?;
            let has_more = rows.len() > 50;
            let items = rows.into_iter().take(50).map(|row| ConnectionItemChoice::new(row.get(0), target, row.get(1), target_name.clone(), row.get(2), row.get(3), row.get(4))).collect();
            serde_json::to_vec(&ConnectionItemPage::new(items, has_more, query.offset))
        }
        Action::Read(column, item) => {
            let cell = store::read_connection_cell(&mut tx, board, column, item).map_err(error)?;
            let ids: Vec<_> = cell.links.iter().map(|link| link.board_id).collect();
            let visible = access::visible_connection_boards(&mut tx, account.id, &ids)?;
            serde_json::to_vec(&masked(cell, &visible))
        }
        Action::Save(column, item, input) => {
            let configured: Vec<Uuid> = tx.query_opt("SELECT connected_board_ids FROM board_columns WHERE board_id=$1 AND id=$2 AND kind IN ('connect_boards','dependency') AND state=0", &[&board.as_uuid(), &column]).map_err(|_| 503u16)?.ok_or(404u16)?.get(0);
            let visible = access::visible_connection_boards(&mut tx, account.id, &configured)?;
            let mut allowed: Vec<_> = visible.iter().map(|entry| entry.id).collect();
            allowed.sort_unstable();
            for target in &allowed { access::authorize(&mut tx, &account, BoardId::new(*target).ok_or(404u16)?, access::Operation::SelectedRead)?; }
            let input = store::SaveBoardConnections::new(input.item_revision, input.column_revision, input.target_item_ids);
            let cell = store::save_board_connections(&mut tx, board, column, item, &input, &allowed).map_err(error)?;
            let ids: Vec<_> = cell.links.iter().map(|link| link.board_id).collect();
            let visible = access::visible_connection_boards(&mut tx, account.id, &ids)?;
            serde_json::to_vec(&masked(cell, &visible))
        }
    }.map_err(|_| 503u16)?;
    tx.commit().map_err(|_| 503u16)?;
    if let Some(item) = changed_item {
        hub.publish_board(
            db,
            boardcraft_api::ChangeKind::CellChanged,
            board.as_uuid(),
            item,
        );
    }
    Ok((body, None))
}

pub(super) fn masked(
    cell: store::ConnectionCell,
    visible: &[boardcraft_api::ConnectionBoardChoice],
) -> ConnectionCell {
    ConnectionCell::new(
        cell.item_revision,
        cell.column_revision,
        cell.links
            .into_iter()
            .map(|link| {
                let available =
                    link.available && visible.iter().any(|board| board.id == link.board_id);
                ConnectionLink::new(
                    link.item_id,
                    link.board_id,
                    if available {
                        link.item_name
                    } else {
                        "Unavailable item".into()
                    },
                    available,
                )
            })
            .collect(),
        cell.total_count,
        cell.has_more,
    )
    .with_original_text(cell.original_text)
}
pub(super) fn error(error: store::ConnectionError) -> ApiError {
    match error {
        store::ConnectionError::Missing => 404.into(),
        store::ConnectionError::Invalid => 422.into(),
        store::ConnectionError::Conflict => 409.into(),
        store::ConnectionError::DependencyCycle => ApiError::DependencyCycle,
        store::ConnectionError::Database(error) => {
            log::error!("connections sqlstate={:?}", error.code());
            503.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn connections_query_is_strict_bounded_and_preserves_search() {
        let q = query("search=a%2Bb%20%26%F0%9F%98%80&offset=100000", false).unwrap();
        assert_eq!(q.search, "a+b &😀");
        assert_eq!(q.offset, 100000);
        for raw in [
            "search=x&search=y",
            "offset=no",
            "unknown=x",
            "target_board=bad",
            "search=%FF",
            "search=%F",
        ] {
            assert!(matches!(query(raw, false), Err(400)), "{raw}");
        }
        for raw in [
            "offset=100001",
            "offset=-1",
            "offset=999999999999999999999999999",
        ] {
            assert!(matches!(query(raw, false), Err(422)), "{raw}");
        }
        assert!(matches!(
            query(&format!("search={}", "😀".repeat(121)), false),
            Err(422)
        ));
        assert!(matches!(query("", true), Err(400)));
    }
    #[test]
    fn connections_mask_policy_and_workspace_unavailability() {
        let cell = store::ConnectionCell::new(
            1,
            1,
            vec![store::ConnectionLink::new(
                Uuid::from_u128(1),
                Uuid::from_u128(2),
                "Secret".into(),
                true,
            )],
            1,
            false,
        );
        let masked = masked(cell, &[]);
        assert!(!masked.links[0].available);
        assert_eq!(masked.links[0].item_name, "Unavailable item");
    }
}
