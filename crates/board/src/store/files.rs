//! Files-cell assets. Call within the caller's transaction; errors must roll it back.
use crate::{BoardId, ItemId};
use boardcraft_core::MAXIMUM_FILE_BYTES;
use postgres::{GenericClient, Transaction};
use uuid::Uuid;

const PAGE_SIZE: usize = boardcraft_core::FILE_PAGE_SIZE as usize;

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileEntry {
    pub id: Uuid,
    pub name: String,
    pub size: u64,
    pub content_type: String,
    pub owner_id: Uuid,
    pub created_at: String,
    pub post_id: Option<Uuid>,
}
impl FileEntry {
    pub fn new(
        id: Uuid,
        name: String,
        size: u64,
        content_type: String,
        owner_id: Uuid,
        created_at: String,
        post_id: Option<Uuid>,
    ) -> Self {
        Self {
            id,
            name,
            size,
            content_type,
            owner_id,
            created_at,
            post_id,
        }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FilePage {
    pub board_id: Uuid,
    pub column_id: Option<Uuid>,
    pub item_id: Uuid,
    pub item_revision: i64,
    pub column_revision: Option<i64>,
    pub total_count: u64,
    pub files: Vec<FileEntry>,
    pub has_more: bool,
    pub offset: u32,
}
impl FilePage {
    #[expect(
        clippy::too_many_arguments,
        reason = "Constructs the explicit Files snapshot record without a second context type"
    )]
    pub fn new(
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
        item_revision: i64,
        column_revision: i64,
        total_count: u64,
        files: Vec<FileEntry>,
        has_more: bool,
        offset: u32,
    ) -> Self {
        Self {
            board_id,
            column_id: Some(column_id),
            item_id,
            item_revision,
            column_revision: Some(column_revision),
            total_count,
            files,
            has_more,
            offset,
        }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct UploadColumnFile {
    pub id: Uuid,
    pub name: String,
    pub content: Vec<u8>,
    pub item_revision: i64,
    pub column_revision: i64,
}
impl UploadColumnFile {
    pub fn new(
        id: Uuid,
        name: String,
        content: Vec<u8>,
        item_revision: i64,
        column_revision: i64,
    ) -> Self {
        Self {
            id,
            name,
            content,
            item_revision,
            column_revision,
        }
    }
}

#[derive(Clone, Debug)]
pub struct UploadItemFile {
    pub id: Uuid,
    pub name: String,
    pub content: Vec<u8>,
    pub item_revision: i64,
}
impl UploadItemFile {
    pub fn new(id: Uuid, name: String, content: Vec<u8>, item_revision: i64) -> Self {
        Self {
            id,
            name,
            content,
            item_revision,
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct RemoveColumnFile {
    pub item_revision: i64,
    pub column_revision: i64,
}
impl RemoveColumnFile {
    pub fn new(item_revision: i64, column_revision: i64) -> Self {
        Self {
            item_revision,
            column_revision,
        }
    }
}

#[derive(Debug)]
pub enum FileError {
    Missing,
    Invalid,
    Forbidden,
    Conflict,
    Database(postgres::Error),
}
impl From<postgres::Error> for FileError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

// Board-before-column-before-item order is shared with schema/scalar writers.
fn column_context(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
) -> Result<i64, FileError> {
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR SHARE",
        &[&board.as_uuid()],
    )?
    .ok_or(FileError::Missing)?;
    Ok(db.query_opt("SELECT revision FROM board_columns WHERE board_id=$1 AND id=$2 AND kind='files' AND state=0 FOR SHARE",
        &[&board.as_uuid(), &column])?.ok_or(FileError::Missing)?.get(0))
}
fn item_context(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
) -> Result<i64, FileError> {
    Ok(db
        .query_opt(
            "SELECT i.revision FROM board_items i JOIN board_groups g
        ON (g.board_id,g.id)=(i.board_id,i.group_id)
        WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active
        FOR UPDATE OF i FOR SHARE OF g",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .ok_or(FileError::Missing)?
        .get(0))
}
fn entry(row: &postgres::Row) -> FileEntry {
    FileEntry {
        id: row.get(0),
        name: row.get(1),
        size: row.get::<_, i64>(2) as u64,
        content_type: row.get(3),
        owner_id: row.get(4),
        created_at: row.get(5),
        post_id: row.get(6),
    }
}
const METADATA: &str = "id,name,size,content_type,owner_id,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),post_id";

/// A bounded, totally ordered snapshot. The item lock keeps metadata/count/revisions coherent.
pub fn read_files(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    offset: u32,
) -> Result<FilePage, FileError> {
    if offset > 100_000 || !offset.is_multiple_of(PAGE_SIZE as u32) {
        return Err(FileError::Invalid);
    }
    let column_revision = column_context(db, board, column)?;
    let item_revision = item_context(db, board, item)?;
    let total_count: i64 = db.query_one("SELECT count(*) FROM column_files WHERE board_id=$1 AND column_id=$2 AND item_id=$3 AND NOT deleted",
        &[&board.as_uuid(), &column, &item.as_uuid()])?.get(0);
    let rows = db.query(&format!("SELECT {METADATA} FROM column_files WHERE board_id=$1 AND column_id=$2 AND item_id=$3 AND NOT deleted ORDER BY created_at DESC,id LIMIT 51 OFFSET $4"),
        &[&board.as_uuid(), &column, &item.as_uuid(), &i64::from(offset)])?;
    Ok(FilePage {
        board_id: board.as_uuid(),
        column_id: Some(column),
        item_id: item.as_uuid(),
        item_revision,
        column_revision: Some(column_revision),
        total_count: total_count as u64,
        has_more: rows.len() > PAGE_SIZE,
        files: rows.iter().take(PAGE_SIZE).map(entry).collect(),
        offset,
    })
}

fn sanitized_name(name: &str) -> Result<String, FileError> {
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .replace(['\r', '\n'], "_");
    if name.trim().is_empty() || name.encode_utf16().count() > 240 || name.contains('\0') {
        return Err(FileError::Invalid);
    }
    Ok(name)
}

pub fn prepare_form_file(id: Uuid, name: &str, content: &[u8]) -> Result<String, FileError> {
    if id.is_nil() || content.is_empty() || content.len() as u64 > MAXIMUM_FILE_BYTES {
        return Err(FileError::Invalid);
    }
    sanitized_name(name)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Persists the explicit file identity, owner, target and content in one transaction"
)]
pub(crate) fn attach_form_file(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    column: Option<Uuid>,
    actor: Uuid,
    id: Uuid,
    name: &str,
    content: &[u8],
) -> Result<(), FileError> {
    if db
        .query_opt("SELECT id FROM column_files WHERE id=$1", &[&id])?
        .is_some()
    {
        return Err(FileError::Conflict);
    }
    db.execute("INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,owner_id,name,size,content_type,content) VALUES($1,$2,$3,$4,$4,$5,$6,$7,$8,$9)",
        &[&id,&board.as_uuid(),&item.as_uuid(),&column,&actor,&name,&(content.len() as i64),&content_type(content),&content])?;
    Ok(())
}

pub fn read_item_files(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    offset: u32,
) -> Result<FilePage, FileError> {
    if offset > 100000 || !offset.is_multiple_of(PAGE_SIZE as u32) {
        return Err(FileError::Invalid);
    }
    let revision = item_context(db, board, item)?;
    let total: i64 = db
        .query_one(
            "SELECT count(*) FROM column_files WHERE board_id=$1 AND item_id=$2 AND NOT deleted",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .get(0);
    let rows=db.query(&format!("SELECT {METADATA} FROM column_files WHERE board_id=$1 AND item_id=$2 AND NOT deleted ORDER BY created_at,id LIMIT 51 OFFSET $3"),&[&board.as_uuid(),&item.as_uuid(),&i64::from(offset)])?;
    Ok(FilePage {
        board_id: board.as_uuid(),
        column_id: None,
        item_id: item.as_uuid(),
        item_revision: revision,
        column_revision: None,
        total_count: total as u64,
        files: rows.iter().take(PAGE_SIZE).map(entry).collect(),
        has_more: rows.len() > PAGE_SIZE,
        offset,
    })
}
pub fn read_item_file(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    file: Uuid,
) -> Result<Vec<u8>, FileError> {
    item_context(db, board, item)?;
    Ok(db.query_opt("SELECT content FROM column_files WHERE board_id=$1 AND item_id=$2 AND id=$3 AND NOT deleted",&[&board.as_uuid(),&item.as_uuid(),&file])?.ok_or(FileError::Missing)?.get(0))
}
/// Upload directly to the item's gallery, retaining the same identity across retries.
pub fn upload_item_file(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    actor: Uuid,
    input: &UploadItemFile,
) -> Result<FileEntry, FileError> {
    if actor.is_nil() || input.item_revision < 1 {
        return Err(FileError::Invalid);
    }
    let name = prepare_form_file(input.id, &input.name, &input.content)?;
    let revision = item_context(db, board, item)?;
    db.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&input.id.to_string()],
    )?;
    if let Some(row) = db.query_opt(&format!("SELECT {METADATA},board_id,item_id,column_id,deleted,content,original_column_id FROM column_files WHERE id=$1"), &[&input.id])? {
        if row.get::<_, Uuid>(4) != actor || row.get::<_, Uuid>(7) != board.as_uuid()
            || row.get::<_, Uuid>(8) != item.as_uuid() || row.get::<_, Option<Uuid>>(9).is_some()
            || row.get::<_, bool>(10) || row.get::<_, Option<Uuid>>(6).is_some()
            || row.get::<_, String>(1) != name || row.get::<_, Vec<u8>>(11) != input.content
            || row.get::<_, Option<Uuid>>(12).is_some() { return Err(FileError::Conflict); }
        return Ok(entry(&row));
    }
    if revision != input.item_revision {
        return Err(FileError::Conflict);
    }
    attach_form_file(
        db,
        board,
        item,
        None,
        actor,
        input.id,
        &name,
        &input.content,
    )?;
    db.execute(
        "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &item.as_uuid()],
    )?;
    let row = db.query_one(
        &format!("SELECT {METADATA} FROM column_files WHERE id=$1"),
        &[&input.id],
    )?;
    Ok(entry(&row))
}

pub fn remove_item_file(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    file: Uuid,
    actor: Uuid,
    is_owner: bool,
    expected: i64,
) -> Result<(), FileError> {
    let revision = item_context(db, board, item)?;
    let row=db.query_opt("SELECT owner_id,deleted,post_id FROM column_files WHERE board_id=$1 AND item_id=$2 AND id=$3 FOR UPDATE",&[&board.as_uuid(),&item.as_uuid(),&file])?.ok_or(FileError::Missing)?;
    if !is_owner && row.get::<_, Uuid>(0) != actor {
        return Err(FileError::Forbidden);
    }
    if row.get::<_, bool>(1) {
        return Ok(());
    }
    if row.get::<_, Option<Uuid>>(2).is_some() {
        return Err(FileError::Invalid);
    }
    if revision != expected {
        return Err(FileError::Conflict);
    }
    // Removing from the item's Files panel removes the asset rather than only its cell association.
    db.execute("UPDATE column_files SET deleted=true WHERE id=$1", &[&file])?;
    db.execute(
        "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &item.as_uuid()],
    )?;
    Ok(())
}

/// A UUID replay is accepted before checking stale item revisions, but never stale columns.
pub fn upload_file(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    actor: Uuid,
    input: &UploadColumnFile,
) -> Result<FileEntry, FileError> {
    if input.id.is_nil()
        || actor.is_nil()
        || input.content.is_empty()
        || input.content.len() as u64 > MAXIMUM_FILE_BYTES
    {
        return Err(FileError::Invalid);
    }
    let name = sanitized_name(&input.name)?;
    if column_context(db, board, column)? != input.column_revision {
        return Err(FileError::Conflict);
    }
    let revision = item_context(db, board, item)?;
    // Serializes the same upload identity even when attempted against different cells.
    db.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&input.id.to_string()],
    )?;
    if let Some(row) = db.query_opt(&format!("SELECT {METADATA},board_id,item_id,column_id,deleted,content FROM column_files WHERE id=$1"), &[&input.id])? {
        if row.get::<_, Uuid>(4) != actor || row.get::<_, Uuid>(7) != board.as_uuid() || row.get::<_, Uuid>(8) != item.as_uuid()
            || row.get::<_, Option<Uuid>>(9) != Some(column) || row.get::<_, bool>(10) || row.get::<_, Option<Uuid>>(6).is_some()
            || row.get::<_, String>(1) != name || row.get::<_, Vec<u8>>(11) != input.content { return Err(FileError::Conflict); }
        return Ok(entry(&row));
    }
    if input.item_revision != revision {
        return Err(FileError::Conflict);
    }
    let size = input.content.len() as i64;
    let row = db.query_one(&format!("INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,owner_id,name,size,content_type,content)
        VALUES($1,$2,$3,$4,$4,$5,$6,$7,$8,$9) RETURNING {METADATA}"),
        &[&input.id,&board.as_uuid(),&item.as_uuid(),&column,&actor,&name,&size,&content_type(&input.content),&input.content])?;
    advance(db, board, column, item)?;
    Ok(entry(&row))
}

/// Owners may remove any asset; members only their own. A shared update asset is detached.
#[expect(
    clippy::too_many_arguments,
    reason = "The transaction, selected-cell scope and authorized actor are explicit operation inputs"
)]
pub fn remove_file(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    file: Uuid,
    actor: Uuid,
    is_owner: bool,
    input: RemoveColumnFile,
) -> Result<(), FileError> {
    if column_context(db, board, column)? != input.column_revision {
        return Err(FileError::Conflict);
    }
    let revision = item_context(db, board, item)?;
    let row = db.query_opt("SELECT owner_id,column_id,deleted,post_id,original_column_id FROM column_files WHERE id=$1 AND board_id=$2 AND item_id=$3 FOR UPDATE",
        &[&file,&board.as_uuid(),&item.as_uuid()])?.ok_or(FileError::Missing)?;
    if actor != row.get::<_, Uuid>(0) && !is_owner {
        return Err(FileError::Forbidden);
    }
    if row.get::<_, Option<Uuid>>(4) != Some(column) {
        return Err(FileError::Missing);
    }
    if row.get::<_, bool>(2) || row.get::<_, Option<Uuid>>(1).is_none() {
        return Ok(());
    }
    if row.get::<_, Option<Uuid>>(1) != Some(column) {
        return Err(FileError::Missing);
    }
    if input.item_revision != revision {
        return Err(FileError::Conflict);
    }
    if row.get::<_, Option<Uuid>>(3).is_some() {
        db.execute(
            "UPDATE column_files SET column_id=NULL WHERE id=$1",
            &[&file],
        )?;
    } else {
        db.execute("UPDATE column_files SET deleted=true WHERE id=$1", &[&file])?;
    }
    advance(db, board, column, item)?;
    Ok(())
}

/// Empty one named deleted asset, or the oldest 50 due deleted assets.
///
/// A named purge only touches a hidden row that has not already been purged.
/// The recurring sweep keeps advancing when earlier work was lost; both forms
/// are idempotent and leave the caller to commit the transaction.
pub fn purge_deleted_files(
    tx: &mut Transaction<'_>,
    file: Option<Uuid>,
) -> Result<u64, postgres::Error> {
    if let Some(file) = file {
        tx.execute(
            "UPDATE column_files SET content='', content_purged_at=now()
             WHERE id=$1 AND deleted AND content_purged_at IS NULL",
            &[&file],
        )
    } else {
        tx.execute(
            "UPDATE column_files SET content='', content_purged_at=now()
             WHERE id IN (
                 SELECT id FROM column_files
                 WHERE deleted AND content_purged_at IS NULL
                 ORDER BY created_at, id
                 LIMIT 50
             )",
            &[],
        )
    }
}

/// Content is scoped to the selected active board/item/column, not a globally readable UUID.
pub fn read_file(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    file: Uuid,
) -> Result<Vec<u8>, FileError> {
    column_context(db, board, column)?;
    item_context(db, board, item)?;
    Ok(db.query_opt("SELECT content FROM column_files WHERE id=$1 AND board_id=$2 AND column_id=$3 AND item_id=$4 AND NOT deleted",
        &[&file,&board.as_uuid(),&column,&item.as_uuid()])?.ok_or(FileError::Missing)?.get(0))
}
fn advance(
    db: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
) -> Result<(), FileError> {
    let revision: i64 = db.query_one("UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2 RETURNING revision", &[&board.as_uuid(),&item.as_uuid()])?.get(0);
    db.execute(
        "INSERT INTO item_field_revisions(board_id,item_id,field,revision) VALUES($1,$2,$3,$4)
        ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision",
        &[
            &board.as_uuid(),
            &item.as_uuid(),
            &format!("cell:{column}"),
            &revision,
        ],
    )?;
    Ok(())
}

pub fn content_type(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else if bytes.starts_with(b"BM") {
        "image/bmp"
    } else if bytes.get(4..12) == Some(b"ftypavif") {
        "image/avif"
    } else if bytes.starts_with(b"%PDF-") {
        "application/pdf"
    } else if (bytes.get(25..52) == Some(b"** This is a LiteDB file **")
        && bytes.get(52) == Some(&7))
        || (bytes.get(32..59) == Some(b"** This is a LiteDB file **") && bytes.get(59) == Some(&8))
    {
        "application/x-litedb"
    } else {
        "application/octet-stream"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filenames_use_basename_crlf_and_utf16_limit() {
        assert_eq!(
            sanitized_name("C:\\selected\\a\r\nb.png").unwrap(),
            "a__b.png"
        );
        assert!(sanitized_name(&"😀".repeat(120)).is_ok());
        assert!(sanitized_name(&"😀".repeat(121)).is_err());
        assert!(sanitized_name("  ").is_err());
    }
    #[test]
    fn content_is_sniffed_not_trusted_from_the_extension() {
        assert_eq!(content_type(b"%PDF-file"), "application/pdf");
        assert_eq!(content_type(b"RIFF1234WEBP"), "image/webp");
        assert_eq!(content_type(b"not a png"), "application/octet-stream");
    }
}
