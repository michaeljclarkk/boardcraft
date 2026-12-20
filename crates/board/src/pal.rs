//! Durable Pal chats, turns and messages.
//!
//! A chat owns ordered messages; a turn is the accepted execution intent. The
//! caller owns access policy and the transaction. These operations apply the
//! persistent ownership checks and state transitions inside that transaction;
//! provider transport, scheduling and protocol shaping stay with the server.

use postgres::{GenericClient, Row, Transaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MAXIMUM_CONTEXT_CHARACTERS: usize = 100_000;
const TURN_FIELDS: &str = "id,chat_id,state,attempts,error_code,error_message,revision";

#[derive(Debug)]
pub enum PalError {
    Database(postgres::Error),
    Rejected(String),
}

impl From<postgres::Error> for PalError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

impl std::fmt::Display for PalError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(_) => formatter.write_str("The pal store failed."),
            Self::Rejected(message) => formatter.write_str(message),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PalMessage {
    pub id: Uuid,
    pub chat_id: Uuid,
    pub turn_id: Uuid,
    pub role: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PalTurn {
    pub id: Uuid,
    pub chat_id: Uuid,
    pub state: String,
    pub attempts: i32,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PalChat {
    pub id: Uuid,
    pub title: String,
    pub messages: Vec<PalMessage>,
    pub turns: Vec<PalTurn>,
}

/// One message in the provider context built from a chat's stored history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMessage {
    pub role: String,
    pub body: String,
}

fn turn_record(row: &Row) -> PalTurn {
    PalTurn {
        id: row.get(0),
        chat_id: row.get(1),
        state: row.get(2),
        attempts: row.get(3),
        error_code: row.get(4),
        error_message: row.get(5),
        revision: row.get(6),
    }
}

/// Accept one turn and its user message. Repeated identities return the saved
/// turn after checking that chat, owner and prompt still agree.
#[allow(clippy::too_many_arguments)]
pub fn start_turn(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    chat_id: Uuid,
    turn_id: Uuid,
    title: &str,
    prompt: &str,
) -> Result<PalTurn, PalError> {
    if chat_id.is_nil() || turn_id.is_nil() || prompt.trim().is_empty() {
        return Err(PalError::Rejected(
            "Start a pal turn with a chat identity and a prompt.".into(),
        ));
    }
    if prompt.encode_utf16().count() > 100_000 {
        return Err(PalError::Rejected(
            "The pal prompt is longer than the accepted 100,000 characters.".into(),
        ));
    }
    let existing = tx.query_opt(
        "SELECT owner_id FROM pal_chats WHERE id=$1 FOR UPDATE",
        &[&chat_id],
    )?;
    match existing {
        Some(row) if row.get::<_, Uuid>(0) != owner => {
            return Err(PalError::Rejected(
                "This chat belongs to another person.".into(),
            ));
        }
        Some(_) => {
            if !title.trim().is_empty() {
                tx.execute(
                    "UPDATE pal_chats SET title=$2,updated_at=clock_timestamp()
                     WHERE id=$1 AND title=''",
                    &[&chat_id, &title.chars().take(200).collect::<String>()],
                )?;
            }
        }
        None => {
            tx.execute(
                "INSERT INTO pal_chats(id,owner_id,title) VALUES($1,$2,$3)",
                &[
                    &chat_id,
                    &owner,
                    &title.chars().take(200).collect::<String>(),
                ],
            )?;
        }
    }
    if let Some(row) = tx.query_opt(
        "SELECT id,chat_id,state,attempts,error_code,error_message,revision
         FROM pal_turns WHERE id=$1 FOR UPDATE",
        &[&turn_id],
    )? {
        let turn = turn_record(&row);
        let saved = tx.query_one(
            "SELECT owner_id,prompt FROM pal_turns WHERE id=$1",
            &[&turn_id],
        )?;
        let saved: (Uuid, String) = (saved.get(0), saved.get(1));
        if saved.0 != owner || turn.chat_id != chat_id || saved.1 != prompt {
            return Err(PalError::Rejected(
                "This turn identity already belongs to another request.".into(),
            ));
        }
        return Ok(turn);
    }
    tx.execute(
        "INSERT INTO pal_turns(id,chat_id,owner_id,prompt) VALUES($1,$2,$3,$4)",
        &[&turn_id, &chat_id, &owner, &prompt],
    )?;
    record_message(tx, chat_id, turn_id, "user", prompt)?;
    tx.execute(
        "UPDATE pal_chats SET updated_at=clock_timestamp() WHERE id=$1",
        &[&chat_id],
    )?;
    let row = tx.query_one(
        &format!("SELECT {TURN_FIELDS} FROM pal_turns WHERE id=$1"),
        &[&turn_id],
    )?;
    Ok(turn_record(&row))
}

/// Append a message to a turn. The database's message constraints decide the
/// accepted roles and body limits. Callers own the transaction.
pub fn record_message(
    tx: &mut Transaction<'_>,
    chat_id: Uuid,
    turn_id: Uuid,
    role: &str,
    body: &str,
) -> Result<Uuid, PalError> {
    let id = Uuid::new_v4();
    tx.execute(
        "INSERT INTO pal_messages(id,chat_id,turn_id,role,body)
         VALUES($1,$2,$3,$4,$5)",
        &[&id, &chat_id, &turn_id, &role, &body],
    )?;
    Ok(id)
}

pub fn read_turn(
    db: &mut impl GenericClient,
    owner: Uuid,
    turn_id: Uuid,
) -> Result<PalTurn, PalError> {
    db.query_opt(
        &format!("SELECT {TURN_FIELDS} FROM pal_turns WHERE id=$1 AND owner_id=$2"),
        &[&turn_id, &owner],
    )?
    .as_ref()
    .map(turn_record)
    .ok_or_else(|| PalError::Rejected("This pal turn is unavailable.".into()))
}

pub fn read_chat(
    db: &mut impl GenericClient,
    owner: Uuid,
    chat_id: Uuid,
) -> Result<PalChat, PalError> {
    let chat = db
        .query_opt(
            "SELECT id,title FROM pal_chats WHERE id=$1 AND owner_id=$2",
            &[&chat_id, &owner],
        )?
        .ok_or_else(|| PalError::Rejected("This pal chat is unavailable.".into()))?;
    let messages = db
        .query(
            "SELECT id,chat_id,turn_id,role,body FROM pal_messages
             WHERE chat_id=$1 ORDER BY created_at,id LIMIT 500",
            &[&chat_id],
        )?
        .into_iter()
        .map(|row| PalMessage {
            id: row.get(0),
            chat_id: row.get(1),
            turn_id: row.get(2),
            role: row.get(3),
            body: row.get(4),
        })
        .collect();
    let turns = db
        .query(
            &format!(
                "SELECT {TURN_FIELDS} FROM pal_turns WHERE chat_id=$1
                 ORDER BY created_at,id LIMIT 200"
            ),
            &[&chat_id],
        )?
        .iter()
        .map(turn_record)
        .collect();
    Ok(PalChat {
        id: chat.get(0),
        title: chat.get(1),
        messages,
        turns,
    })
}

/// Fail running turns whose worker stopped before its five-minute deadline.
/// The caller commits the transaction so the interrupted state survives a sweep
/// that stops before enqueueing later work.
pub fn fail_interrupted_turns(tx: &mut Transaction<'_>) -> Result<usize, PalError> {
    let interrupted = tx.execute(
        "UPDATE pal_turns
         SET state='failed',error_code='INTERRUPTED',
             error_message='The worker stopped before this turn completed. Partial text and accepted actions are retained; review them before resending.',
             execution_deadline=NULL,revision=revision+1,updated_at=clock_timestamp()
         WHERE state='running' AND execution_deadline < clock_timestamp()",
        &[],
    )?;
    Ok(interrupted as usize)
}

/// Queued turns the sweep should enqueue, oldest first.
pub fn queued_turn_ids(db: &mut impl GenericClient) -> Result<Vec<Uuid>, PalError> {
    let queued: Vec<Uuid> = db
        .query(
            "SELECT id FROM pal_turns WHERE state='queued'
             ORDER BY created_at,id LIMIT 50",
            &[],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    Ok(queued)
}

/// Claim one queued turn for an execution, returning its chat when this caller
/// won the claim. A turn that is not queued is left untouched.
pub fn claim_turn(
    tx: &mut Transaction<'_>,
    turn_id: Uuid,
    execution_id: Uuid,
) -> Result<Option<Uuid>, PalError> {
    let row = tx.query_opt(
        "UPDATE pal_turns
         SET state='running',attempts=attempts+1,execution_id=$2,
             execution_deadline=clock_timestamp()+interval '5 minutes',
             revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state='queued'
         RETURNING chat_id",
        &[&turn_id, &execution_id],
    )?;
    Ok(row.map(|row| row.get(0)))
}

/// Build the provider context from the chat's stored messages. The newest
/// accepted messages are retained first, up to fifty messages and the character
/// budget, then returned in chronological order after the system instruction.
pub fn load_context(
    db: &mut impl GenericClient,
    chat_id: Uuid,
) -> Result<Vec<ContextMessage>, PalError> {
    let rows = db.query(
        "SELECT role,body FROM pal_messages WHERE chat_id=$1
         ORDER BY created_at,id LIMIT 200",
        &[&chat_id],
    )?;
    let mut messages = vec![ContextMessage {
        role: "system".to_owned(),
        body: "You are Pal, the Boardcraft assistant. Answer the person's request directly and concisely."
            .to_owned(),
    }];
    let mut characters = messages[0].body.len();
    let mut pending = Vec::new();
    for row in rows.into_iter().rev() {
        let message = ContextMessage {
            role: row.get(0),
            body: row.get(1),
        };
        if !matches!(message.role.as_str(), "user" | "assistant" | "system") {
            continue;
        }
        characters += message.body.len();
        if characters > MAXIMUM_CONTEXT_CHARACTERS || pending.len() >= 50 {
            break;
        }
        pending.push(message);
    }
    pending.reverse();
    messages.extend(pending);
    Ok(messages)
}

/// Complete a running turn only for the execution that owns it, appending the
/// assistant reply once. A stale or repeated completion changes nothing.
pub fn complete_turn(
    tx: &mut Transaction<'_>,
    turn_id: Uuid,
    execution: Uuid,
    chat: Uuid,
    reply: &str,
) -> Result<(), PalError> {
    let updated = tx.execute(
        "UPDATE pal_turns
         SET state='completed',error_code=NULL,error_message=NULL,
             execution_deadline=NULL,revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state='running' AND execution_id=$2",
        &[&turn_id, &execution],
    )?;
    if updated > 0 {
        record_message(tx, chat, turn_id, "assistant", reply)?;
        tx.execute(
            "UPDATE pal_chats SET updated_at=clock_timestamp() WHERE id=$1",
            &[&chat],
        )?;
    }
    Ok(())
}

/// Fail a running turn only for the execution that owns it. A stale failure
/// changes nothing.
pub fn fail_turn(
    tx: &mut Transaction<'_>,
    turn_id: Uuid,
    execution: Uuid,
    code: &str,
    message: &str,
) -> Result<(), PalError> {
    tx.execute(
        "UPDATE pal_turns
         SET state='failed',error_code=$3,error_message=$4,
             execution_deadline=NULL,revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state='running' AND execution_id=$2",
        &[&turn_id, &execution, &code, &message],
    )?;
    Ok(())
}
