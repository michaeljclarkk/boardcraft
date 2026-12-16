//! Selected-board authorization and binary framing for shared Files controls.
use crate::{ApiError, ApiResult, access, read_json};
use boardcraft_board::{BoardId, ItemId, store};
use boardcraft_mobile_edit_client::{FileEntry, FilePage, MAXIMUM_FILE_BYTES, RemoveColumnFile};
use postgres::Client;
use tiny_http::Method;
use uuid::Uuid;

pub(super) fn is_content_request(method: &Method, path: &str) -> bool {
    let path = path.strip_prefix("/web/api").unwrap_or(path);
    let path = path.split('?').next().unwrap_or(path);
    method == &Method::Get
        && (path
            .strip_prefix("/navigation/files/")
            .is_some_and(|path| path.split('/').count() == 4)
            || path
                .strip_prefix("/navigation/item-files/")
                .is_some_and(|path| path.split('/').count() == 3))
}

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &crate::realtime::Hub,
) -> ApiResult<ApiError> {
    if path.starts_with("/navigation/item-files/") {
        return item_route(db, req, path, actor, hub);
    }
    let actor = actor?;
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<_> = path
        .strip_prefix("/navigation/files/")
        .ok_or(404u16)?
        .split('/')
        .collect();
    if !(3..=4).contains(&parts.len()) {
        return Err(404.into());
    }
    let board = parts[0].parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let column = parts[1]
        .parse::<Uuid>()
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or(404u16)?;
    let item = parts[2].parse().ok().and_then(ItemId::new).ok_or(404u16)?;
    let file = parts
        .get(3)
        .map(|id| {
            id.parse::<Uuid>()
                .ok()
                .filter(|id| !id.is_nil())
                .ok_or(404u16)
        })
        .transpose()?;
    // Resolve current access before reading a potentially large request body.
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    let grant = access::authorize(
        &mut tx,
        &account,
        board,
        if req.method() == &Method::Get {
            access::Operation::SelectedRead
        } else {
            access::Operation::SelectedWrite
        },
    )?;
    enum Action {
        List(u32),
        Read(Uuid),
        Upload(store::UploadColumnFile),
        Remove(Uuid, RemoveColumnFile),
    }
    let action = match (req.method(), file) {
        (&Method::Get, None) => Action::List(offset(query)?),
        (&Method::Get, Some(file)) if query.is_empty() => Action::Read(file),
        (&Method::Post, Some(file)) => {
            let (item_revision, column_revision, name) = upload_query(query)?;
            if req
                .headers()
                .iter()
                .filter(|header| header.field.equiv("Content-Type"))
                .count()
                != 1
                || !req.headers().iter().any(|header| {
                    header.field.equiv("Content-Type")
                        && header.value.as_str() == "application/octet-stream"
                })
            {
                return Err(415.into());
            }
            if req
                .body_length()
                .is_some_and(|size| size as u64 > MAXIMUM_FILE_BYTES)
            {
                return Err(422.into());
            }
            let bytes = req
                .read_limited(MAXIMUM_FILE_BYTES)
                .map_err(|status| if status == 413 { 422 } else { status })?;
            if bytes.is_empty() || bytes.len() as u64 > MAXIMUM_FILE_BYTES {
                return Err(422.into());
            }
            Action::Upload(store::UploadColumnFile::new(
                file,
                name,
                bytes,
                item_revision,
                column_revision,
            ))
        }
        (&Method::Delete, Some(file)) if query.is_empty() => Action::Remove(file, read_json(req)?),
        _ => return Err(404.into()),
    };
    let is_owner = account.role == boardcraft_account::Role::Owner;
    let body = match action {
        Action::List(offset) => {
            let page = store::read_files(&mut tx, board, column, item, offset).map_err(error)?;
            let page = FilePage::new(
                page.board_id,
                page.column_id.expect("column file scope"),
                page.item_id,
                page.item_revision,
                page.column_revision.expect("column file scope"),
                page.total_count,
                page.files
                    .into_iter()
                    .map(|file| entry(file, account.id, is_owner, grant))
                    .collect(),
                page.has_more,
                page.offset,
            );
            serde_json::to_vec(&page).map_err(|_| 503u16)?
        }
        Action::Read(file) => {
            store::read_file(&mut tx, board, column, item, file).map_err(error)?
        }
        Action::Upload(input) => {
            let file = store::upload_file(&mut tx, board, column, item, account.id, &input)
                .map_err(error)?;
            serde_json::to_vec(&entry(file, account.id, is_owner, true)).map_err(|_| 503u16)?
        }
        Action::Remove(file, input) => {
            store::remove_file(
                &mut tx,
                board,
                column,
                item,
                file,
                account.id,
                is_owner,
                store::RemoveColumnFile::new(input.item_revision, input.column_revision),
            )
            .map_err(error)?;
            crate::job_workers::queue_file_purge(&mut tx, file).map_err(|_| 503u16)?;
            b"true".to_vec()
        }
    };
    tx.commit().map_err(|_| 503u16)?;
    if req.method() != &Method::Get {
        hub.publish_board(
            db,
            boardcraft_mobile_edit_client::ChangeKind::CellChanged,
            board.as_uuid(),
            item.as_uuid(),
        );
    }
    Ok((body, None))
}
fn item_route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &crate::realtime::Hub,
) -> ApiResult<ApiError> {
    let actor = actor?;
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parts = path
        .strip_prefix("/navigation/item-files/")
        .ok_or(404u16)?
        .split('/')
        .collect::<Vec<_>>();
    if !(2..=3).contains(&parts.len()) {
        return Err(404.into());
    }
    let board = parts[0].parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let item = parts[1].parse().ok().and_then(ItemId::new).ok_or(404u16)?;
    let file = parts
        .get(2)
        .map(|value| {
            value
                .parse::<Uuid>()
                .ok()
                .filter(|id| !id.is_nil())
                .ok_or(404u16)
        })
        .transpose()?;
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    let grant = access::authorize(
        &mut tx,
        &account,
        board,
        if req.method() == &Method::Get {
            access::Operation::SelectedRead
        } else {
            access::Operation::SelectedWrite
        },
    )?;
    let owner = account.role == boardcraft_account::Role::Owner;
    let body = match (req.method(), file) {
        (Method::Get, None) => {
            let page =
                store::read_item_files(&mut tx, board, item, offset(query)?).map_err(error)?;
            serde_json::to_vec(&FilePage::new_item(
                page.board_id,
                page.item_id,
                page.item_revision,
                page.total_count,
                page.files
                    .into_iter()
                    .map(|file| item_entry(file, account.id, owner, grant))
                    .collect(),
                page.has_more,
                page.offset,
            ))
            .map_err(|_| 503u16)?
        }
        (Method::Get, Some(file)) if query.is_empty() => {
            match store::read_item_file(&mut tx, board, item, file) {
                Ok(bytes) => bytes,
                Err(store::FileError::Missing) => tx
                    .query_opt(
                        "SELECT s.file_content FROM scheduled_updates s
                         JOIN board_items i ON (i.board_id,i.id)=(s.board_id,s.item_id)
                         JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
                         WHERE s.board_id=$1 AND s.item_id=$2 AND s.file_id=$3
                           AND i.state=0 AND g.active AND s.state IN ('pending','failed')
                           AND (s.author_id=$4 OR $5::boolean) AND s.file_content IS NOT NULL",
                        &[
                            &board.as_uuid(),
                            &item.as_uuid(),
                            &file,
                            &account.id,
                            &owner,
                        ],
                    )
                    .map_err(|_| 503u16)?
                    .ok_or(404u16)?
                    .get(0),
                Err(err) => return Err(error(err)),
            }
        }
        (Method::Post, Some(file)) => {
            let (revision, name) = item_upload_query(query)?;
            if req
                .headers()
                .iter()
                .filter(|header| header.field.equiv("Content-Type"))
                .count()
                != 1
                || !req.headers().iter().any(|header| {
                    header.field.equiv("Content-Type")
                        && header.value.as_str() == "application/octet-stream"
                })
            {
                return Err(415.into());
            }
            if req
                .body_length()
                .is_some_and(|size| size as u64 > MAXIMUM_FILE_BYTES)
            {
                return Err(422.into());
            }
            let bytes = req
                .read_limited(MAXIMUM_FILE_BYTES + 1)
                .map_err(|status| if status == 413 { 422 } else { status })?;
            if bytes.len() as u64 > MAXIMUM_FILE_BYTES {
                return Err(422.into());
            }
            let input = store::UploadItemFile::new(file, name, bytes, revision);
            let file =
                store::upload_item_file(&mut tx, board, item, account.id, &input).map_err(error)?;
            serde_json::to_vec(&entry(file, account.id, owner, grant)).map_err(|_| 503u16)?
        }
        (Method::Delete, Some(file)) if query.is_empty() => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Remove {
                item_revision: i64,
            }
            let input: Remove = read_json(req)?;
            store::remove_item_file(
                &mut tx,
                board,
                item,
                file,
                account.id,
                owner,
                input.item_revision,
            )
            .map_err(error)?;
            crate::job_workers::queue_file_purge(&mut tx, file).map_err(|_| 503u16)?;
            b"true".to_vec()
        }
        _ => return Err(404.into()),
    };
    tx.commit().map_err(|_| 503u16)?;
    if req.method() != &Method::Get {
        hub.publish_board(
            db,
            boardcraft_mobile_edit_client::ChangeKind::CellChanged,
            board.as_uuid(),
            item.as_uuid(),
        );
    }
    Ok((body, None))
}

pub(super) fn entry(
    file: store::FileEntry,
    actor: Uuid,
    is_owner: bool,
    can_write: bool,
) -> FileEntry {
    let can_remove = can_write && (is_owner || file.owner_id == actor);
    FileEntry::new(
        file.id,
        file.name,
        file.size,
        file.content_type,
        file.owner_id,
        file.created_at,
        file.post_id,
        can_remove,
    )
}
pub(super) fn item_entry(
    file: store::FileEntry,
    actor: Uuid,
    is_owner: bool,
    can_write: bool,
) -> FileEntry {
    let can_remove = can_write && file.post_id.is_none();
    entry(file, actor, is_owner, can_remove)
}
fn offset(query: &str) -> Result<u32, u16> {
    if query.is_empty() {
        return Ok(0);
    }
    let value = query
        .strip_prefix("offset=")
        .filter(|value| !value.contains('&'))
        .ok_or(400u16)?;
    let value = value.parse::<u32>().map_err(|_| 400u16)?;
    if value > 100_000 || !value.is_multiple_of(50) {
        return Err(422);
    }
    Ok(value)
}
fn upload_query(query: &str) -> Result<(i64, i64, String), u16> {
    let mut item = None;
    let mut column = None;
    let mut name = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').ok_or(400u16)?;
        match key {
            "item_revision" if item.is_none() => {
                item = Some(value.parse::<i64>().map_err(|_| 400u16)?)
            }
            "column_revision" if column.is_none() => {
                column = Some(value.parse::<i64>().map_err(|_| 400u16)?)
            }
            "name" if name.is_none() => {
                name = Some(
                    percent_encoding::percent_decode_str(value)
                        .decode_utf8()
                        .map_err(|_| 400u16)?
                        .into_owned(),
                )
            }
            _ => return Err(400),
        }
    }
    Ok((
        item.filter(|v| *v > 0).ok_or(422u16)?,
        column.filter(|v| *v > 0).ok_or(422u16)?,
        name.ok_or(400u16)?,
    ))
}
fn item_upload_query(query: &str) -> Result<(i64, String), u16> {
    let mut revision = None;
    let mut name = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').ok_or(400u16)?;
        match key {
            "item_revision" if revision.is_none() => {
                revision = Some(value.parse::<i64>().map_err(|_| 400u16)?)
            }
            "name" if name.is_none() => {
                name = Some(
                    percent_encoding::percent_decode_str(value)
                        .decode_utf8()
                        .map_err(|_| 400u16)?
                        .into_owned(),
                )
            }
            _ => return Err(400),
        }
    }
    Ok((
        revision.filter(|revision| *revision > 0).ok_or(422u16)?,
        name.ok_or(400u16)?,
    ))
}
fn error(error: store::FileError) -> ApiError {
    match error {
        store::FileError::Missing => 404.into(),
        store::FileError::Invalid => 422.into(),
        store::FileError::Forbidden => 403.into(),
        store::FileError::Conflict => 409.into(),
        store::FileError::Database(error) => {
            log::error!("column file storage sqlstate={:?}", error.code());
            503.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_queries_are_strict_and_reads_cannot_smuggle_write_parameters() {
        assert_eq!(
            item_upload_query("item_revision=2&name=a%2Bb%20%26"),
            Ok((2, "a+b &".into()))
        );
        assert!(item_upload_query("item_revision=0&name=a").is_err());
        assert!(item_upload_query("item_revision=2&name=a&column_revision=1").is_err());
        assert!(item_upload_query("item_revision=2&name=a&name=b").is_err());
        assert_eq!(offset("offset=50"), Ok(50));
        assert!(offset("offset=1").is_err());
        assert!(offset("offset=0&item_revision=1").is_err());
        assert!(upload_query("item_revision=1&column_revision=1&name=a%2Bb%20%26").is_ok());
        assert_eq!(
            upload_query("item_revision=1&column_revision=1&name=a%2Bb%20%26")
                .unwrap()
                .2,
            "a+b &"
        );
        assert!(upload_query("item_revision=1&column_revision=1&name=a&name=b").is_err());
        assert!(upload_query("item_revision=1&column_revision=1&name=a&owner_id=x").is_err());
    }
}
