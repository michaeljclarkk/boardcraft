//! Due scheduled updates become one durable item update and one receipt.
//! [Boardcraft] The publisher is the only writer that turns an intent into a
//! visible post; replaying a published receipt is a no-op.
//!
//! The board owns the scheduled update rows, their rich-content validation,
//! attachment preparation, optimistic revisions, retry state and the publish
//! savepoint that reuses the normal accepted-update boundary.
use crate::store::conversations::{ConversationError, PostAttachment, SavePost, content};
use crate::store::{content_type, prepare_form_file};
use crate::{BoardId, ItemId};
use postgres::{Client, Transaction};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use uuid::Uuid;

pub const MAXIMUM_AUTOMATIC_ATTEMPTS: i32 = 5;

const SCHEDULED_COLUMNS: &str = "id,item_id,parent_id,author_id,html,body_source,body_format,
    to_char(scheduled_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS scheduled_at,
    state,revision,
    to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at,
    to_char(published_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS published_at,
    to_char(next_attempt_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS next_attempt_at,
    attempts,automatic_attempts,error,board_id,
    file_id,file_name,file_size,file_content_type,file_sha256,inline_width";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduledState {
    Pending,
    Published,
    Cancelled,
    Failed,
}

/// One durable scheduled update. File bytes stay in the row until publication;
/// the file metadata fields are projected once the intent is published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledUpdate {
    pub id: Uuid,
    pub item_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub author_id: Uuid,
    pub html: String,
    pub body_source: String,
    pub body_format: String,
    pub scheduled_at: String,
    pub state: ScheduledState,
    pub revision: u32,
    pub created_at: String,
    pub published_at: Option<String>,
    pub next_attempt_at: Option<String>,
    pub attempts: u32,
    pub automatic_attempts: u32,
    pub error: Option<String>,
    pub file_id: Option<Uuid>,
    pub file_name: Option<String>,
    pub file_size: Option<i64>,
    pub file_content_type: Option<String>,
}

/// The accepted rich schedule write. `scheduled_at` is validated inside the
/// caller's transaction so a bad instant never aborts the enclosing work.
pub struct NewScheduledUpdate {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub expected_revision: i64,
    pub html: String,
    pub format: String,
    pub scheduled_at: String,
    pub attachments: Vec<PostAttachment>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledUpdatePage {
    pub posts: Vec<ScheduledUpdate>,
    pub has_more: bool,
}

fn present(row: &postgres::Row) -> ScheduledUpdate {
    let state = match row.get::<_, String>("state").as_str() {
        "published" => ScheduledState::Published,
        "cancelled" => ScheduledState::Cancelled,
        "failed" => ScheduledState::Failed,
        _ => ScheduledState::Pending,
    };
    ScheduledUpdate {
        id: row.get("id"),
        item_id: row.get("item_id"),
        parent_id: row.get("parent_id"),
        author_id: row.get("author_id"),
        html: row.get("html"),
        body_source: row.get("body_source"),
        body_format: row.get("body_format"),
        scheduled_at: row.get("scheduled_at"),
        state,
        revision: u32::try_from(row.get::<_, i32>("revision")).unwrap_or(0),
        created_at: row.get("created_at"),
        published_at: row.get("published_at"),
        next_attempt_at: row.get("next_attempt_at"),
        attempts: u32::try_from(row.get::<_, i32>("attempts")).unwrap_or(0),
        automatic_attempts: u32::try_from(row.get::<_, i32>("automatic_attempts")).unwrap_or(0),
        error: row.get("error"),
        file_id: row.get("file_id"),
        file_name: row.get("file_name"),
        file_size: row.get("file_size"),
        file_content_type: row.get("file_content_type"),
    }
}

fn load_post(tx: &mut Transaction<'_>, id: Uuid) -> Result<ScheduledUpdate, ConversationError> {
    let row = tx
        .query_opt(
            &format!("SELECT {SCHEDULED_COLUMNS} FROM scheduled_updates WHERE id=$1"),
            &[&id],
        )?
        .ok_or(ConversationError::Missing)?;
    Ok(present(&row))
}

pub fn read_one(db: &mut Client, id: Uuid) -> Result<ScheduledUpdate, postgres::Error> {
    let row = db.query_one(
        &format!("SELECT {SCHEDULED_COLUMNS} FROM scheduled_updates WHERE id=$1"),
        &[&id],
    )?;
    Ok(present(&row))
}

fn lock_item(tx: &mut Transaction<'_>, board: Uuid, item: Uuid) -> Result<i64, ConversationError> {
    tx.query_opt(
        "SELECT i.revision FROM board_items i JOIN board_groups g
         ON (g.board_id,g.id)=(i.board_id,i.group_id)
         WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active
         FOR UPDATE OF i FOR SHARE OF g",
        &[&board, &item],
    )?
    .map(|row| row.get(0))
    .ok_or(ConversationError::Missing)
}

fn bump_item_revision(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
) -> Result<(), ConversationError> {
    tx.execute(
        "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
        &[&board, &item],
    )?;
    Ok(())
}

fn owned_row(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    actor: Uuid,
    owner: bool,
) -> Result<postgres::Row, ConversationError> {
    let row = tx
        .query_opt(
            &format!("SELECT {SCHEDULED_COLUMNS} FROM scheduled_updates WHERE id=$1 FOR UPDATE"),
            &[&id],
        )?
        .ok_or(ConversationError::Missing)?;
    if row.get::<_, Uuid>("board_id") != board || row.get::<_, Uuid>("item_id") != item {
        return Err(ConversationError::Missing);
    }
    if row.get::<_, Uuid>("author_id") != actor && !owner {
        return Err(ConversationError::Forbidden);
    }
    Ok(row)
}

fn validate_when(tx: &mut Transaction<'_>, when: &str) -> Result<(), ConversationError> {
    tx.batch_execute("SAVEPOINT scheduled_when")
        .map_err(ConversationError::Database)?;
    let checked = tx.query_one(
        "SELECT ($1::text::timestamptz > clock_timestamp())
            AND ($1::text::timestamptz <= clock_timestamp() + interval '1 year')",
        &[&when],
    );
    let valid = match checked {
        Ok(row) => row.get::<_, bool>(0),
        Err(_) => {
            tx.batch_execute("ROLLBACK TO SAVEPOINT scheduled_when")
                .map_err(ConversationError::Database)?;
            false
        }
    };
    tx.batch_execute("RELEASE SAVEPOINT scheduled_when")
        .map_err(ConversationError::Database)?;
    if valid {
        Ok(())
    } else {
        Err(ConversationError::Invalid)
    }
}

fn same_instant(
    tx: &mut Transaction<'_>,
    when: &str,
    stored: &str,
) -> Result<bool, ConversationError> {
    tx.batch_execute("SAVEPOINT scheduled_when")
        .map_err(ConversationError::Database)?;
    let result = tx.query_one(
        "SELECT $1::text::timestamptz = $2::text::timestamptz",
        &[&when, &stored],
    );
    let same = match result {
        Ok(row) => Some(row.get::<_, Option<bool>>(0).unwrap_or(false)),
        Err(_) => {
            tx.batch_execute("ROLLBACK TO SAVEPOINT scheduled_when")
                .map_err(ConversationError::Database)?;
            None
        }
    };
    tx.batch_execute("RELEASE SAVEPOINT scheduled_when")
        .map_err(ConversationError::Database)?;
    Ok(same.unwrap_or(false))
}

fn mention_names(tx: &mut Transaction<'_>) -> Result<HashMap<String, String>, ConversationError> {
    let mut names: HashMap<String, String> = tx
        .query("SELECT id::text,username FROM accounts WHERE active", &[])?
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    if tx
        .query_one("SELECT to_regclass('teams') IS NOT NULL", &[])?
        .get::<_, bool>(0)
    {
        names.extend(
            tx.query(
                "SELECT 'team:'||id::text,name FROM teams WHERE NOT deleted",
                &[],
            )?
            .into_iter()
            .map(|row| (row.get(0), row.get(1))),
        );
    }
    Ok(names)
}

pub fn list(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    actor: Uuid,
    owner: bool,
    offset: u32,
) -> Result<ScheduledUpdatePage, ConversationError> {
    if offset > 100_000 {
        return Err(ConversationError::Invalid);
    }
    let active: bool = tx
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM board_items i JOIN board_groups g
             ON (g.board_id,g.id)=(i.board_id,i.group_id)
             WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active)",
            &[&board, &item],
        )?
        .get(0);
    if !active {
        return Err(ConversationError::Missing);
    }
    let rows = tx.query(
        &format!(
            "SELECT {SCHEDULED_COLUMNS} FROM scheduled_updates
             WHERE board_id=$1 AND item_id=$2
               AND ($3::boolean OR author_id=$4)
               AND state IN ('pending','failed')
             ORDER BY scheduled_at,id LIMIT 51 OFFSET $5"
        ),
        &[&board, &item, &owner, &actor, &i64::from(offset)],
    )?;
    let has_more = rows.len() > 50;
    Ok(ScheduledUpdatePage {
        posts: rows.iter().take(50).map(present).collect(),
        has_more,
    })
}

const SCHEDULED_INLINE_WIDTH: u16 = 480;

struct ScheduledFile {
    id: Uuid,
    name: String,
    content_type: String,
    content: Vec<u8>,
    size: i64,
    sha256: Vec<u8>,
}

fn scheduled_file(
    attachments: &[PostAttachment],
) -> Result<Option<ScheduledFile>, ConversationError> {
    if attachments.len() > 1 {
        return Err(ConversationError::Invalid);
    }
    let Some(file) = attachments.first() else {
        return Ok(None);
    };
    let name = prepare_form_file(file.id, &file.name, &file.content)
        .map_err(|_| ConversationError::Invalid)?;
    Ok(Some(ScheduledFile {
        id: file.id,
        name,
        content_type: content_type(&file.content).to_string(),
        content: file.content.clone(),
        size: file.content.len() as i64,
        sha256: Sha256::digest(&file.content).to_vec(),
    }))
}

pub fn schedule_rich(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    author: Uuid,
    input: &NewScheduledUpdate,
) -> Result<ScheduledUpdate, ConversationError> {
    if input.id.is_nil() || !matches!(input.format.as_str(), "markdown" | "html" | "editor") {
        return Err(ConversationError::Invalid);
    }
    let item_revision = lock_item(tx, board, item)?;
    let attachment = scheduled_file(&input.attachments)?;
    let local = attachment.as_ref().map(|file| content::LocalFile {
        name: file.name.clone(),
        content_type: file.content_type.clone(),
    });
    let mut source = content::normalize_source(&input.html).map_err(ConversationError::Content)?;
    if let (Some(file), Some(local)) = (&attachment, &local) {
        source = content::append_file(&source, file.id, local, SCHEDULED_INLINE_WIDTH);
    }
    if let Some(row) = tx.query_opt(
        &format!("SELECT {SCHEDULED_COLUMNS} FROM scheduled_updates WHERE id=$1 FOR UPDATE"),
        &[&input.id],
    )? {
        let same_when = same_instant(
            tx,
            &input.scheduled_at,
            &row.get::<_, String>("scheduled_at"),
        )?;
        let state = row.get::<_, String>("state");
        let same_file = match (&attachment, row.get::<_, Option<Uuid>>("file_id")) {
            (None, None) => true,
            (Some(file), Some(id)) if file.id == id => {
                row.get::<_, Option<Vec<u8>>>("file_sha256").as_deref()
                    == Some(file.sha256.as_slice())
            }
            _ => false,
        };
        let matches = row.get::<_, Uuid>("board_id") == board
            && row.get::<_, Uuid>("item_id") == item
            && row.get::<_, Option<Uuid>>("parent_id") == input.parent_id
            && row.get::<_, Uuid>("author_id") == author
            && row.get::<_, String>("body_source") == source
            && row.get::<_, String>("body_format") == input.format
            && same_when
            && same_file
            && state != "cancelled";
        if !matches {
            return Err(ConversationError::Conflict);
        }
        return Ok(present(&row));
    }
    validate_when(tx, &input.scheduled_at)?;
    if input.expected_revision < 1 || input.expected_revision > item_revision {
        return Err(ConversationError::Conflict);
    }
    let exists: bool = tx
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM item_updates WHERE id=$1)",
            &[&input.id],
        )?
        .get(0);
    if exists {
        return Err(ConversationError::Conflict);
    }
    if let Some(parent) = input.parent_id {
        let valid: bool = tx
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM item_updates
                 WHERE id=$1 AND board_id=$2 AND item_id=$3
                   AND parent_id IS NULL AND NOT deleted)",
                &[&parent, &board, &item],
            )?
            .get(0);
        if !valid {
            return Err(ConversationError::Invalid);
        }
    }
    if let Some(file) = &attachment {
        let file_exists: bool = tx
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM column_files WHERE id=$1)",
                &[&file.id],
            )?
            .get(0);
        let scheduled_exists: bool = tx
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM scheduled_updates WHERE file_id=$1 AND id<>$2)",
                &[&file.id, &input.id],
            )?
            .get(0);
        if file_exists || scheduled_exists {
            return Err(ConversationError::Conflict);
        }
    }
    let names = mention_names(tx)?;
    let mut files = HashMap::new();
    if let (Some(file), Some(local)) = (&attachment, &local) {
        files.insert(file.id, local.clone());
    }
    let rendered = content::render(&source, &input.format, &names, &files, None)
        .map_err(ConversationError::Content)?;
    let (file_id, file_name, file_content, file_size, file_content_type, file_sha256) =
        match &attachment {
            Some(file) => (
                Some(file.id),
                Some(file.name.as_str()),
                Some(&file.content),
                Some(file.size),
                Some(file.content_type.as_str()),
                Some(&file.sha256),
            ),
            None => (None, None, None, None, None, None),
        };
    tx.execute(
        "INSERT INTO scheduled_updates(
            id,board_id,item_id,parent_id,author_id,body,html,body_source,body_format,mention_ids,
            scheduled_at,state,next_attempt_at,
            file_id,file_name,file_content,file_size,file_content_type,file_sha256,inline_width)
         VALUES($1,$2,$3,$4,$5,$6,$7,$6,$8,$9,$10::text::timestamptz,'pending',$10::text::timestamptz,
                $11,$12,$13,$14,$15,$16,$17)",
        &[
            &input.id,
            &board,
            &item,
            &input.parent_id,
            &author,
            &rendered.source,
            &rendered.html,
            &input.format,
            &rendered.mention_ids,
            &input.scheduled_at,
            &file_id,
            &file_name,
            &file_content,
            &file_size,
            &file_content_type,
            &file_sha256,
            &(SCHEDULED_INLINE_WIDTH as i32),
        ],
    )?;
    bump_item_revision(tx, board, item)?;
    load_post(tx, input.id)
}

pub fn cancel(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: i32,
    actor: Uuid,
    owner: bool,
) -> Result<ScheduledUpdate, ConversationError> {
    let row = owned_row(tx, board, item, id, actor, owner)?;
    if row.get::<_, String>("state") == "cancelled" {
        return Ok(present(&row));
    }
    if row.get::<_, i32>("revision") != revision {
        return Err(ConversationError::Conflict);
    }
    if row.get::<_, String>("state") == "published" {
        return Err(ConversationError::Conflict);
    }
    tx.execute(
        "UPDATE scheduled_updates
         SET state='cancelled',next_attempt_at=NULL,html='',body_source='',mention_ids='{}',
             error=NULL,file_content=NULL,
             revision=revision+1
         WHERE id=$1",
        &[&id],
    )?;
    bump_item_revision(tx, board, item)?;
    load_post(tx, id)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Retry carries the explicit transaction, schedule target, author and access scope"
)]
pub fn retry(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: i32,
    scheduled_at: &str,
    actor: Uuid,
    owner: bool,
) -> Result<ScheduledUpdate, ConversationError> {
    validate_when(tx, scheduled_at)?;
    let row = owned_row(tx, board, item, id, actor, owner)?;
    if row.get::<_, i32>("revision") != revision {
        return Err(ConversationError::Conflict);
    }
    let state = row.get::<_, String>("state");
    if !matches!(state.as_str(), "pending" | "failed") {
        return Err(ConversationError::Conflict);
    }
    lock_item(tx, board, item)?;
    if let Some(parent) = row.get::<_, Option<Uuid>>("parent_id") {
        let valid: bool = tx
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM item_updates
                 WHERE id=$1 AND board_id=$2 AND item_id=$3 AND NOT deleted)",
                &[&parent, &board, &item],
            )?
            .get(0);
        if !valid {
            return Err(ConversationError::Invalid);
        }
    }
    tx.execute(
        "UPDATE scheduled_updates
         SET scheduled_at=$2::text::timestamptz,next_attempt_at=$2::text::timestamptz,state='pending',
             automatic_attempts=0,error=NULL,revision=revision+1
         WHERE id=$1",
        &[&id, &scheduled_at],
    )?;
    bump_item_revision(tx, board, item)?;
    load_post(tx, id)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Edit carries the explicit transaction, schedule target, content and access scope"
)]
pub fn edit(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    expected_revision: i32,
    html: &str,
    format: &str,
    actor: Uuid,
    owner: bool,
) -> Result<ScheduledUpdate, ConversationError> {
    if !matches!(format, "markdown" | "html" | "editor") {
        return Err(ConversationError::Content(content::RenderError::Format));
    }
    let row = owned_row(tx, board, item, id, actor, owner)?;
    if row.get::<_, i32>("revision") != expected_revision {
        return Err(ConversationError::Conflict);
    }
    let state = row.get::<_, String>("state");
    if !matches!(state.as_str(), "pending" | "failed") {
        return Err(ConversationError::Conflict);
    }
    lock_item(tx, board, item)?;
    let names = mention_names(tx)?;
    let previous = row.get::<_, String>("html");
    let file_id = row.get::<_, Option<Uuid>>("file_id");
    let file_name = row.get::<_, Option<String>>("file_name");
    let file_content_type = row.get::<_, Option<String>>("file_content_type");
    let inline_width = u16::try_from(row.get::<_, i32>("inline_width").clamp(80, 1200))
        .unwrap_or(SCHEDULED_INLINE_WIDTH);
    let mut files = HashMap::new();
    let mut source = content::normalize_source(html).map_err(ConversationError::Content)?;
    if let (Some(file_id), Some(file_name), Some(file_content_type)) =
        (file_id, file_name, file_content_type)
    {
        let local = content::LocalFile {
            name: file_name,
            content_type: file_content_type,
        };
        source = content::append_file(&source, file_id, &local, inline_width);
        files.insert(file_id, local);
    }
    let rendered = content::render(
        &source,
        format,
        &names,
        &files,
        (!previous.is_empty()).then_some(previous.as_str()),
    )
    .map_err(ConversationError::Content)?;
    tx.execute(
        "UPDATE scheduled_updates
         SET body=$2,html=$3,body_source=$2,body_format=$4,mention_ids=$5,revision=revision+1
         WHERE id=$1",
        &[
            &id,
            &rendered.source,
            &rendered.html,
            &format,
            &rendered.mention_ids,
        ],
    )?;
    bump_item_revision(tx, board, item)?;
    load_post(tx, id)
}

/// Make a pending/failed row due without publishing it inside the caller's transaction.
pub fn prepare_publish_now(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: i32,
    actor: Uuid,
    owner: bool,
) -> Result<(ScheduledUpdate, bool), ConversationError> {
    let row = owned_row(tx, board, item, id, actor, owner)?;
    let state = row.get::<_, String>("state");
    if state == "published" {
        return Ok((present(&row), false));
    }
    if row.get::<_, i32>("revision") != revision {
        return Err(ConversationError::Conflict);
    }
    if state == "cancelled" {
        return Err(ConversationError::Conflict);
    }
    tx.execute(
        "UPDATE scheduled_updates
         SET next_attempt_at=now(),state='pending',automatic_attempts=0,revision=revision+1
         WHERE id=$1",
        &[&id],
    )?;
    Ok((load_post(tx, id)?, true))
}

pub fn publish_due(db: &mut Client) -> Result<usize, postgres::Error> {
    let ids: Vec<Uuid> = db
        .query(
            "SELECT id FROM scheduled_updates
             WHERE state IN ('pending','failed')
               AND automatic_attempts < $1
               AND next_attempt_at IS NOT NULL
               AND next_attempt_at <= now()
             ORDER BY next_attempt_at, id
             LIMIT 50",
            &[&MAXIMUM_AUTOMATIC_ATTEMPTS],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    let mut published = 0;
    for id in ids {
        match publish_one(db, id) {
            Ok(true) => published += 1,
            Ok(false) => {}
            Err(error) => {
                mark_failed(db, id, &error)?;
            }
        }
    }
    Ok(published)
}

/// One lock, one post identity and one receipt commit together. The item must
/// still be active on the same board; a removed item fails permanently.
pub fn publish_one(db: &mut Client, id: Uuid) -> Result<bool, postgres::Error> {
    let mut tx = db.transaction()?;
    let row = tx.query_opt(
        "SELECT board_id,item_id,parent_id,author_id,body,body_source,body_format,html,mention_ids,revision,
                file_id,file_name,file_content,file_size,file_content_type,inline_width
         FROM scheduled_updates
         WHERE id=$1 AND state IN ('pending','failed')
           AND automatic_attempts < $2
           AND next_attempt_at IS NOT NULL AND next_attempt_at <= now()
         FOR UPDATE SKIP LOCKED",
        &[&id, &MAXIMUM_AUTOMATIC_ATTEMPTS],
    )?;
    let Some(row) = row else {
        tx.commit()?;
        return Ok(false);
    };
    let board: Uuid = row.get(0);
    let item: Uuid = row.get(1);
    let parent: Option<Uuid> = row.get(2);
    let author: Uuid = row.get(3);
    let body: String = row.get(4);
    let body_source: String = row.get(5);
    let body_format: String = row.get(6);
    let html: String = row.get(7);
    let mention_ids: Vec<String> = row.get(8);
    let revision: i32 = row.get(9);
    let file_id: Option<Uuid> = row.get(10);
    let file_name: Option<String> = row.get(11);
    let file_content: Option<Vec<u8>> = row.get(12);
    let _file_size: Option<i64> = row.get(13);
    let file_content_type: Option<String> = row.get(14);
    let _inline_width: i32 = row.get(15);
    let current_revision: Option<i64> = tx
        .query_opt(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2 AND state=0",
            &[&board, &item],
        )?
        .map(|row| row.get(0));
    let Some(item_revision) = current_revision else {
        tx.execute(
            "UPDATE scheduled_updates
             SET state='failed',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
                 next_attempt_at=NULL,revision=revision+1,
                 error='The item is no longer active on this board.'
             WHERE id=$1",
            &[&id],
        )?;
        tx.execute(
            "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
            &[&board, &item],
        )?;
        tx.commit()?;
        return Ok(false);
    };
    if let Some(parent) = parent {
        let owned: bool = tx
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM item_updates
                 WHERE id=$1 AND board_id=$2 AND item_id=$3
                   AND parent_id IS NULL AND NOT deleted)",
                &[&parent, &board, &item],
            )?
            .get(0);
        if !owned {
            tx.execute(
                "UPDATE scheduled_updates
                 SET state='failed',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
                     next_attempt_at=NULL,revision=revision+1,
                     error='The replied-to update is no longer available.'
                 WHERE id=$1",
                &[&id],
            )?;
            tx.execute(
                "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
                &[&board, &item],
            )?;
            tx.commit()?;
            return Ok(false);
        }
    }
    if file_id.is_some()
        && (file_name.is_none() || file_content.is_none() || file_content_type.is_none())
    {
        tx.execute(
            "UPDATE scheduled_updates
             SET state='failed',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
                 next_attempt_at=NULL,revision=revision+1,
                 error='The scheduled attachment is unavailable. Retry or attach it again.'
             WHERE id=$1",
            &[&id],
        )?;
        tx.execute(
            "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
            &[&board, &item],
        )?;
        tx.commit()?;
        return Ok(false);
    }
    // Reuse the normal accepted-update boundary so mentions, notifications,
    // automations, rendering and item-revision advancement are the same as a
    // normally authored update. The post identity remains the scheduled id and
    // the savepoint keeps validation/DB failures recoverable in this transaction.
    let published_body = if body_source.is_empty() {
        body
    } else {
        body_source
    };
    let published_format = if published_body.is_empty() || html.is_empty() {
        "markdown".to_string()
    } else {
        body_format
    };
    let _ = (mention_ids, file_content_type, _file_size, _inline_width);
    let attachments = match (file_id, file_name, file_content) {
        (Some(id), Some(name), Some(content)) => {
            vec![PostAttachment { id, name, content }]
        }
        _ => Vec::new(),
    };
    tx.batch_execute("SAVEPOINT scheduled_publish")?;
    let saved = crate::store::conversations::save(
        &mut tx,
        BoardId::new(board).expect("scheduled board"),
        ItemId::new(item).expect("scheduled item"),
        author,
        false,
        &SavePost {
            id,
            parent_id: parent,
            item_revision,
            body: published_body,
            body_format: published_format,
            attachments,
        },
    );
    if let Err(error) = saved {
        tx.batch_execute("ROLLBACK TO SAVEPOINT scheduled_publish")?;
        tx.batch_execute("RELEASE SAVEPOINT scheduled_publish")?;
        let (message, retry) = match error {
            ConversationError::Content(error) => (error.message().to_string(), false),
            ConversationError::Database(error) => {
                log::error!(
                    "scheduled update {} publish sqlstate={:?}",
                    id,
                    error.code()
                );
                (
                    "Publishing could not be completed. Your scheduled content is retained. Retry or choose another time."
                        .to_string(),
                    true,
                )
            }
            ConversationError::Invalid => (
                "The scheduled update was rejected. Review its content and retry.".to_string(),
                false,
            ),
            ConversationError::Forbidden => (
                "The author can no longer publish this scheduled update.".to_string(),
                false,
            ),
            ConversationError::Conflict => (
                "This scheduled update changed. Reload before continuing.".to_string(),
                false,
            ),
            ConversationError::Missing => (
                "The item or replied-to update is no longer available.".to_string(),
                false,
            ),
        };
        tx.execute(
            "UPDATE scheduled_updates
             SET state='failed',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
                 next_attempt_at=CASE WHEN $3::boolean AND automatic_attempts+1 < $4
                     THEN now() + (power(2, automatic_attempts) * interval '1 minute') ELSE NULL END,
                 error=$2,revision=revision+1
             WHERE id=$1",
            &[&id, &message, &retry, &MAXIMUM_AUTOMATIC_ATTEMPTS],
        )?;
        tx.execute(
            "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
            &[&board, &item],
        )?;
        tx.commit()?;
        return Ok(false);
    }
    tx.batch_execute("RELEASE SAVEPOINT scheduled_publish")?;
    tx.execute(
        "UPDATE scheduled_updates
         SET state='published',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
             published_at=clock_timestamp(),next_attempt_at=NULL,error=NULL,file_content=NULL,
             revision=revision+1
         WHERE id=$1 AND revision=$2",
        &[&id, &revision],
    )?;
    tx.commit()?;
    Ok(true)
}

fn mark_failed(db: &mut Client, id: Uuid, error: &postgres::Error) -> Result<(), postgres::Error> {
    log::error!("scheduled update {} failed sqlstate={:?}", id, error.code());
    if let Some(row) = db.query_opt(
        "UPDATE scheduled_updates
         SET state='failed',attempts=attempts+1,automatic_attempts=automatic_attempts+1,
             next_attempt_at=CASE WHEN automatic_attempts+1 >= $2 THEN NULL
                 ELSE now() + (power(2, automatic_attempts) * interval '1 minute') END,
             error='Publishing could not be completed. Your scheduled content is retained. Retry or choose another time.',
             revision=revision+1
         WHERE id=$1 AND state IN ('pending','failed')
         RETURNING board_id,item_id",
        &[&id, &MAXIMUM_AUTOMATIC_ATTEMPTS],
    )? {
        let board: Uuid = row.get(0);
        let item: Uuid = row.get(1);
        db.execute(
            "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
            &[&board, &item],
        )?;
    }
    Ok(())
}

/// Product entry point for "Post now" (delay 0) and a scheduled post. The job
/// claims the row at `next_attempt_at`; the intent is durable immediately.
#[allow(clippy::too_many_arguments)]
pub fn schedule(
    tx: &mut Transaction<'_>,
    id: Uuid,
    board: Uuid,
    item: Uuid,
    author: Uuid,
    body: &str,
    delay_seconds: i32,
) -> Result<(), postgres::Error> {
    let delay_seconds = delay_seconds.max(0);
    let inserted = tx.execute(
        "INSERT INTO scheduled_updates(
            id,board_id,item_id,author_id,body,body_source,body_format,scheduled_at,state,next_attempt_at)
         VALUES($1,$2,$3,$4,$5,$5,'markdown',now()+($6::int * interval '1 second'),'pending',
                now()+($6::int * interval '1 second'))",
        &[&id, &board, &item, &author, &body, &delay_seconds],
    )?;
    if inserted > 0 {
        tx.execute(
            "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
            &[&board, &item],
        )?;
    }
    Ok(())
}
