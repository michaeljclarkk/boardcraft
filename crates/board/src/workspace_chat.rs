//! Workspace chat messages.
//!
//! The caller owns workspace visibility and access checks, the workspace lock
//! and the transaction. These operations apply the persisted message ordering,
//! idempotency and soft-delete rules inside that transaction.

use postgres::{Row, Transaction};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const MESSAGE_FIELDS: &str = "id,workspace_id,sequence,author_id,author_name,body,
    to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
    to_char(deleted_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')";

#[derive(Debug)]
pub enum WorkspaceChatError {
    Missing,
    Conflict,
    Database(postgres::Error),
}

impl From<postgres::Error> for WorkspaceChatError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub sequence: i32,
    pub author_id: Uuid,
    pub author_name: String,
    pub body: String,
    pub created_at: String,
    pub deleted_at: Option<String>,
}

#[derive(Debug)]
pub struct MessagePage {
    pub messages: Vec<ChatMessage>,
    pub has_more: bool,
    pub next_before_sequence: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LatestMessage {
    pub workspace_id: Uuid,
    pub text: String,
    pub created_at: String,
}

fn message(row: &Row) -> ChatMessage {
    ChatMessage {
        id: row.get(0),
        workspace_id: row.get(1),
        sequence: row.get(2),
        author_id: row.get(3),
        author_name: row.get(4),
        body: row.get(5),
        created_at: row.get(6),
        deleted_at: row.get(7),
    }
}

/// Serialize one client message identity inside the caller's transaction.
pub fn lock_message_identity(tx: &mut Transaction<'_>, id: Uuid) -> Result<(), WorkspaceChatError> {
    let key = format!("workspace-chat-message:{}", id.simple());
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&key],
    )?;
    Ok(())
}

/// Accept one message for an identity or return the already accepted message.
///
/// Callers take [`lock_message_identity`] and lock the workspace first. A
/// repeated identity returns the saved row only when workspace, author and
/// content hash still agree.
pub fn send_message(
    tx: &mut Transaction<'_>,
    workspace_id: Uuid,
    id: Uuid,
    author_id: Uuid,
    text: &str,
) -> Result<ChatMessage, WorkspaceChatError> {
    let hash = Sha256::digest(text.as_bytes()).to_vec();
    let lookup =
        format!("SELECT {MESSAGE_FIELDS},content_hash FROM workspace_chat_messages WHERE id=$1");
    if let Some(row) = tx.query_opt(&lookup, &[&id])? {
        if row.get::<_, Uuid>(1) != workspace_id
            || row.get::<_, Uuid>(3) != author_id
            || row.get::<_, Vec<u8>>(8) != hash
        {
            return Err(WorkspaceChatError::Conflict);
        }
        return Ok(message(&row));
    }
    let sql = format!(
        "INSERT INTO workspace_chat_messages(id,workspace_id,sequence,author_id,author_name,body,content_hash)
        VALUES($1,$2,(SELECT COALESCE(max(sequence),0)+1 FROM workspace_chat_messages WHERE workspace_id=$2),
            $3,(SELECT username FROM accounts WHERE id=$3),$4,$5) RETURNING {MESSAGE_FIELDS}"
    );
    let row = tx.query_one(&sql, &[&id, &workspace_id, &author_id, &text, &hash])?;
    Ok(message(&row))
}

/// Newest page of workspace messages, returned in ascending sequence order.
pub fn message_page(
    tx: &mut Transaction<'_>,
    workspace_id: Uuid,
    before_sequence: Option<i32>,
    take: i32,
) -> Result<MessagePage, WorkspaceChatError> {
    let sql = format!(
        "SELECT {MESSAGE_FIELDS} FROM workspace_chat_messages WHERE workspace_id=$1 AND ($2::int IS NULL OR sequence<$2) ORDER BY sequence DESC LIMIT $3"
    );
    let mut messages: Vec<_> = tx
        .query(
            &sql,
            &[&workspace_id, &before_sequence, &i64::from(take + 1)],
        )?
        .iter()
        .map(message)
        .collect();
    let has_more = messages.len() > take as usize;
    messages.truncate(take as usize);
    messages.reverse();
    let next_before_sequence = if has_more {
        messages.first().map(|message| message.sequence)
    } else {
        None
    };
    Ok(MessagePage {
        messages,
        has_more,
        next_before_sequence,
    })
}

/// The newest non-deleted message for each listed workspace.
///
/// Text is projected to the first 160 characters, matching the channel list.
pub fn latest_messages(
    tx: &mut Transaction<'_>,
    workspace_ids: &[Uuid],
) -> Result<Vec<LatestMessage>, WorkspaceChatError> {
    if workspace_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = tx.query(
        "SELECT DISTINCT ON (workspace_id) workspace_id,left(body,160),
                to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM workspace_chat_messages
         WHERE workspace_id=ANY($1) AND deleted_at IS NULL
         ORDER BY workspace_id,sequence DESC",
        &[&workspace_ids],
    )?;
    Ok(rows
        .into_iter()
        .map(|row| LatestMessage {
            workspace_id: row.get(0),
            text: row.get(1),
            created_at: row.get(2),
        })
        .collect())
}

/// Author of one message in the workspace, when it exists.
pub fn message_author(
    tx: &mut Transaction<'_>,
    workspace_id: Uuid,
    message_id: Uuid,
) -> Result<Option<Uuid>, WorkspaceChatError> {
    Ok(tx
        .query_opt(
            "SELECT author_id FROM workspace_chat_messages WHERE id=$1 AND workspace_id=$2",
            &[&message_id, &workspace_id],
        )?
        .map(|row| row.get(0)))
}

/// Clear the body and record the first deletion time, returning the tombstone.
pub fn soft_delete_message(
    tx: &mut Transaction<'_>,
    workspace_id: Uuid,
    message_id: Uuid,
) -> Result<ChatMessage, WorkspaceChatError> {
    let sql = format!(
        "UPDATE workspace_chat_messages SET body='',deleted_at=coalesce(deleted_at,clock_timestamp()) WHERE id=$1 AND workspace_id=$2 RETURNING {MESSAGE_FIELDS}"
    );
    let row = tx
        .query_opt(&sql, &[&message_id, &workspace_id])?
        .ok_or(WorkspaceChatError::Missing)?;
    Ok(message(&row))
}
