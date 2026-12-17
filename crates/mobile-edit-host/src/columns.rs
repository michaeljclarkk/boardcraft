use crate::{ApiResult, access, read_json};
use boardcraft_board::{BoardId, ItemId, columns, store};
use boardcraft_mobile_edit_client::{
    SaveStatusDefaults, SavedStatusLabel, StatusCell, StatusChoice, StatusEdit, StatusLabelEdit,
    StatusLabelRevisions, StatusLabels, StatusTable,
};
use postgres::Client;
use tiny_http::Method;
use uuid::Uuid;

pub(super) fn status_defaults_route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    let actor = actor?;
    let write = match req.method() {
        &Method::Get => None,
        &Method::Put => Some(read_json::<SaveStatusDefaults>(req)?),
        _ => return Err(404),
    };
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    if write.is_some() && account.role != boardcraft_account::Role::Owner {
        return Err(403);
    }
    let defaults = if let Some(input) = write {
        let labels: Vec<store::StatusDefaultLabel> = input
            .labels
            .into_iter()
            .map(|label| store::StatusDefaultLabel::new(label.id, label.name, label.color))
            .collect();
        store::save_status_defaults(&mut tx, input.expected_revision, &labels).map_err(|error| {
            match error {
                store::StatusDefaultsError::Conflict => 409u16,
                store::StatusDefaultsError::Invalid => 422u16,
            }
        })?
    } else {
        store::read_status_defaults(&mut tx).map_err(|_| 503u16)?
    };
    tx.commit().map_err(|_| 503u16)?;
    let body = serde_json::to_vec(&defaults).map_err(|_| 500u16)?;
    Ok((body, None))
}

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &crate::realtime::Hub,
) -> ApiResult {
    let actor = actor?;
    if path.contains("/labels") {
        return labels_route(db, req, path, actor, hub);
    }
    let mut path = path.trim_start_matches("/navigation/status/").split('/');
    let board = path
        .next()
        .and_then(|id| id.parse().ok())
        .and_then(BoardId::new)
        .ok_or(404u16)?;
    let write = match (req.method(), path.next(), path.next(), path.next()) {
        (&Method::Get, None, None, None) => None,
        (&Method::Put, Some(c), Some(i), None) => Some((
            c.parse::<Uuid>().map_err(|_| 404u16)?,
            i.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
            read_json::<StatusEdit>(req)?,
        )),
        _ => return Err(404),
    };
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    let op = if write.is_some() {
        access::Operation::SelectedWrite
    } else {
        access::Operation::SelectedRead
    };
    access::authorize(&mut tx, &account, board, op)?;
    let mut changed_cell = None;
    let body = if let Some((col, item, draft)) = write {
        let actor_name: String = tx
            .query_one("SELECT username FROM accounts WHERE id=$1", &[&account.id])
            .map_err(|_| 503u16)?
            .get(0);
        let (mut row, previous, source) = if let Some(operation_id) = draft.operation_id {
            columns::set_status_with_operation(
                &mut tx,
                board,
                col,
                item,
                draft.revision,
                draft.value,
                account.id,
                operation_id,
            )
            .map_err(status)?
        } else {
            let (row, previous) = columns::set_status_with_previous(
                &mut tx,
                board,
                col,
                item,
                draft.revision,
                draft.value,
            )
            .map_err(status)?;
            let source = format!("status:{}", row.revision);
            (row, previous, source)
        };
        if previous != row.value {
            boardcraft_board::automation::apply(
                &mut tx,
                board,
                item,
                boardcraft_board::automation::Event::column_changed(
                    account.id,
                    &col.to_string(),
                    previous.clone(),
                    row.value.clone(),
                    Some(source),
                ),
            )
            .map_err(|error| match error {
                boardcraft_board::automation::EngineError::Rejected(message) => {
                    log::warn!("automation rejected: {message}");
                    422u16
                }
                boardcraft_board::automation::EngineError::Database(error) => {
                    log::error!("automation execution sqlstate={:?}", error.code());
                    500u16
                }
            })?;
            row = columns::read_status_cell(&mut tx, board, col, item).map_err(status)?;
        }
        boardcraft_board::history::record_status_change(
            &mut tx,
            board,
            col,
            item,
            row.revision,
            previous.as_deref(),
            row.value.as_deref(),
            account.id,
            &actor_name,
        )
        .map_err(status)?;
        let saved = cell(row);
        let body = serde_json::to_vec(&saved);
        changed_cell = Some(boardcraft_mobile_edit_client::TypedCell {
            column_id: col,
            item_id: saved.item_id,
            revision: saved.revision,
            value: boardcraft_mobile_edit_client::CellValue::Status(saved.value),
        });
        body
    } else {
        let t = columns::read_status(&mut tx, board).map_err(status)?;
        serde_json::to_vec(&project_status(t))
    }
    .map_err(|_| 503u16)?;
    tx.commit().map_err(|_| 503u16)?;
    if let Some(saved) = changed_cell {
        hub.publish_cell(db, board.as_uuid(), saved, body.len());
    }
    Ok((body, None))
}

pub(super) fn project_status(table: columns::Table) -> StatusTable {
    StatusTable {
        column_id: table.id,
        title: table.title,
        choices: table
            .choices
            .into_iter()
            .map(|choice| StatusChoice {
                key: choice.key,
                label: choice.label,
                color: choice.color,
                state: choice.state,
            })
            .collect(),
        cells: table.cells.into_iter().map(cell).collect(),
    }
}

fn labels_route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: access::Actor,
    hub: &crate::realtime::Hub,
) -> ApiResult {
    let parts: Vec<_> = path
        .trim_start_matches("/navigation/status/")
        .split('/')
        .collect();
    let [board, column, "labels", ..] = parts.as_slice() else {
        return Err(404);
    };
    let board = board.parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let column = column.parse::<Uuid>().map_err(|_| 404u16)?;
    let write = match (req.method(), parts.len()) {
        (&Method::Get, 3) => None,
        (&Method::Put, 4) => Some((parts[3], read_json::<StatusLabelEdit>(req)?)),
        _ => return Err(404),
    };
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(
        &mut tx,
        &account,
        board,
        if write.is_some() {
            access::Operation::SelectedOwner
        } else {
            access::Operation::SelectedRead
        },
    )?;
    let wrote = write.is_some();
    let structure=wrote.then(||crate::activity::Structure::capture(&mut tx,board.as_uuid())).transpose()?;
    let bytes = if let Some((key, patch)) = write {
        let saved = columns::save_status_label(
            &mut tx,
            board,
            column,
            key,
            patch.label.as_deref(),
            patch.color.as_deref(),
        )
        .map_err(status)?;
        serde_json::to_vec(&SavedStatusLabel {
            choice: StatusChoice {
                key: saved.choice.key,
                label: saved.choice.label,
                color: saved.choice.color,
                state: saved.choice.state,
            },
            revisions: Some(StatusLabelRevisions {
                previous_board_revision: saved.previous_board_revision,
                board_revision: saved.board_revision,
                previous_column_revision: saved.previous_column_revision,
                column_revision: saved.column_revision,
            }),
        })
    } else {
        let choices = columns::read_status_labels(&mut tx, board, column)
            .map_err(status)?
            .into_iter()
            .map(|c| StatusChoice {
                key: c.key,
                label: c.label,
                color: c.color,
                state: c.state,
            })
            .collect();
        serde_json::to_vec(&StatusLabels {
            actor_id: account.id,
            column_id: column,
            choices,
            can_edit: account.role == boardcraft_account::Role::Owner,
        })
    }
    .map_err(|_| 503u16)?;
    if let Some(before)=structure {before.record(&mut tx,account.id)?;}
    tx.commit().map_err(|_| 503u16)?;
    if wrote {
        hub.publish_board(
            db,
            boardcraft_mobile_edit_client::ChangeKind::BoardChanged,
            board.as_uuid(),
            Uuid::nil(),
        );
    }
    Ok((bytes, None))
}
fn cell(c: columns::Cell) -> StatusCell {
    StatusCell {
        item_id: c.item,
        revision: c.revision,
        value: c.value,
    }
}
pub(super) fn status(e: columns::Error) -> u16 {
    match e {
        columns::Error::Missing => 404,
        columns::Error::Invalid => 422,
        columns::Error::Conflict => 409,
        columns::Error::Store(e) => {
            log::error!("status cell database error: {e}");
            503
        }
    }
}
