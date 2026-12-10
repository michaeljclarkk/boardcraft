//! Saved board integrations: the reference's per-board Aircall setup with an
//! accepted revision, destination group, typed destination columns and a hashed
//! webhook token. Delivery to the provider belongs to the integration service,
//! not the board rules.
use super::{BoardId, reorder::lock_board};
use postgres::{GenericClient, Transaction};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use uuid::Uuid;

pub const MAXIMUM_INTEGRATIONS: i64 = 50;
const NAME_LIMIT: usize = 160;
const TOKEN_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegrationKind {
    Call,
    Sms,
}

impl IntegrationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Sms => "sms",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "call" => Some(Self::Call),
            "sms" => Some(Self::Sms),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Integration {
    pub id: Uuid,
    pub board_id: Uuid,
    pub revision: i64,
    pub name: String,
    pub kind: IntegrationKind,
    pub group_id: String,
    pub phone_column_id: Option<Uuid>,
    pub reported_by_column_id: Option<Uuid>,
    pub message_column_id: Option<Uuid>,
    pub enabled: bool,
    pub has_token: bool,
    pub actor_id: Uuid,
    pub created_by: Uuid,
}

pub struct SaveIntegration<'a> {
    pub id: Uuid,
    pub board: BoardId,
    pub revision: i64,
    pub name: &'a str,
    pub kind: IntegrationKind,
    pub group: &'a str,
    pub phone_column_id: Option<Uuid>,
    pub reported_by_column_id: Option<Uuid>,
    pub message_column_id: Option<Uuid>,
    pub enabled: bool,
    pub token: Option<&'a str>,
}

#[derive(Debug)]
pub enum IntegrationError {
    Invalid,
    MissingItem,
    Conflict,
    TooLarge,
    Database(postgres::Error),
}

impl From<postgres::Error> for IntegrationError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

const FIELDS: &str = "id,board_id,revision,name,kind,group_id,phone_column_id,
    reported_by_column_id,message_column_id,enabled,token_hash IS NOT NULL,actor_id,created_by";

fn integration(row: postgres::Row) -> Integration {
    Integration {
        id: row.get(0),
        board_id: row.get(1),
        revision: row.get(2),
        name: row.get(3),
        kind: IntegrationKind::parse(&row.get::<_, String>(4)).unwrap_or(IntegrationKind::Call),
        group_id: row.get(5),
        phone_column_id: row.get(6),
        reported_by_column_id: row.get(7),
        message_column_id: row.get(8),
        enabled: row.get(9),
        has_token: row.get(10),
        actor_id: row.get(11),
        created_by: row.get(12),
    }
}

/// Newest first, bounded like the reference's 50-entry board list.
pub fn list_integrations(
    client: &mut impl GenericClient,
    board: BoardId,
) -> Result<Vec<Integration>, postgres::Error> {
    Ok(client
        .query(
            &format!(
                "SELECT {FIELDS} FROM board_integrations WHERE board_id=$1
                 ORDER BY created_at DESC,id LIMIT $2"
            ),
            &[&board.as_uuid(), &MAXIMUM_INTEGRATIONS],
        )?
        .into_iter()
        .map(integration)
        .collect())
}

/// Text is trimmed and bounded; control characters are refused, exactly like the
/// reference's `Text` helper.
fn text(value: &str, maximum: usize, required: bool) -> Result<Option<String>, IntegrationError> {
    if value.chars().any(char::is_control) || value.encode_utf16().count() > maximum {
        return Err(IntegrationError::Invalid);
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return if required {
            Err(IntegrationError::Invalid)
        } else {
            Ok(None)
        };
    }
    Ok(Some(trimmed.to_owned()))
}

fn token_hash(token: &str) -> Result<Vec<u8>, IntegrationError> {
    if token.is_empty() {
        return Err(IntegrationError::Invalid);
    }
    if token.encode_utf16().count() > TOKEN_LIMIT
        || token.chars().any(char::is_whitespace)
        || token.chars().any(char::is_control)
    {
        return Err(IntegrationError::Invalid);
    }
    Ok(Sha256::digest(token.as_bytes()).to_vec())
}

/// Validate the typed destination columns. Phone and reported-by are Text
/// columns; the SMS body is Text or Long text. Every destination is distinct.
fn require_columns(
    tx: &mut Transaction<'_>,
    board: BoardId,
    phone: Option<Uuid>,
    reporter: Option<Uuid>,
    message: Option<Uuid>,
) -> Result<(), IntegrationError> {
    let mut expected: Vec<(Uuid, &str)> = Vec::new();
    if let Some(id) = phone {
        expected.push((id, "text"));
    }
    if let Some(id) = reporter {
        expected.push((id, "text"));
    }
    if let Some(id) = message {
        expected.push((id, "text_or_long_text"));
    }
    let unique: HashSet<Uuid> = expected.iter().map(|(id, _)| *id).collect();
    if unique.len() != expected.len() {
        return Err(IntegrationError::Invalid);
    }
    if expected.is_empty() {
        return Ok(());
    }
    let ids: Vec<Uuid> = expected.iter().map(|(id, _)| *id).collect();
    let rows = tx.query(
        "SELECT id,kind FROM board_columns WHERE board_id=$1 AND state=0 AND id=ANY($2)",
        &[&board.as_uuid(), &ids],
    )?;
    if rows.len() != ids.len() {
        return Err(IntegrationError::Invalid);
    }
    for row in rows {
        let id: Uuid = row.get(0);
        let kind: String = row.get(1);
        let wanted = expected
            .iter()
            .find(|(candidate, _)| *candidate == id)
            .map(|(_, kind)| *kind)
            .unwrap_or_default();
        let accepted = match wanted {
            "text" => kind == "text",
            _ => matches!(kind.as_str(), "text" | "long_text"),
        };
        if !accepted {
            return Err(IntegrationError::Invalid);
        }
    }
    Ok(())
}

/// Create or update one integration at the accepted revision.
pub fn save_integration(
    tx: &mut Transaction<'_>,
    actor: Uuid,
    cmd: &SaveIntegration<'_>,
) -> Result<Integration, IntegrationError> {
    use IntegrationError::*;
    if cmd.id.is_nil() || cmd.revision < 0 || cmd.revision == i64::MAX {
        return Err(Invalid);
    }
    let name = text(cmd.name, NAME_LIMIT, true)?.ok_or(Invalid)?;
    let group = text(cmd.group, 100, true)?.ok_or(Invalid)?;
    match cmd.kind {
        IntegrationKind::Call if cmd.message_column_id.is_some() => return Err(Invalid),
        IntegrationKind::Sms if cmd.message_column_id.is_none() => return Err(Invalid),
        _ => {}
    }
    require_columns(
        tx,
        cmd.board,
        cmd.phone_column_id,
        cmd.reported_by_column_id,
        cmd.message_column_id,
    )?;
    let hash = cmd.token.map(token_hash).transpose()?;

    lock_board(tx, cmd.board).map_err(|_| MissingItem)?;
    let existing = tx.query_opt(
        &format!("SELECT {FIELDS} FROM board_integrations WHERE id=$1 AND board_id=$2 FOR UPDATE"),
        &[&cmd.id, &cmd.board.as_uuid()],
    )?;
    let existing = existing.map(integration);
    if let Some(entry) = &existing {
        if entry.revision != cmd.revision {
            return Err(Conflict);
        }
        if entry.kind != cmd.kind {
            return Err(Invalid);
        }
    } else if cmd.revision != 0 {
        return Err(Conflict);
    }
    let has_token = hash.is_some() || existing.as_ref().is_some_and(|entry| entry.has_token);
    if cmd.enabled && !has_token {
        return Err(Invalid);
    }
    let group_active = tx
        .query_opt(
            "SELECT id FROM board_groups WHERE board_id=$1 AND id=$2 AND active FOR SHARE",
            &[&cmd.board.as_uuid(), &group],
        )?
        .is_some();
    if !group_active {
        return Err(Invalid);
    }
    if existing.is_none() {
        let count: i64 = tx
            .query_one(
                "SELECT count(*) FROM board_integrations WHERE board_id=$1",
                &[&cmd.board.as_uuid()],
            )?
            .get(0);
        if count >= MAXIMUM_INTEGRATIONS {
            return Err(TooLarge);
        }
    }
    let hash_arg = hash;
    // A conflicting insert is still checked against the table's constraints, so
    // the proposed row cannot be enabled without a hash of its own. The update
    // carries the requested flag and keeps the stored hash instead.
    let insert_enabled = cmd.enabled && hash_arg.is_some();
    let row = tx.query_one(
        &format!(
            "INSERT INTO board_integrations
               (id,board_id,revision,name,kind,group_id,phone_column_id,
                reported_by_column_id,message_column_id,enabled,token_hash,actor_id,created_by)
             VALUES($1,$2,1,$3,$4,$5,$6,$7,$8,$12,$10,$11,$11)
             ON CONFLICT(id) DO UPDATE SET
               revision=board_integrations.revision+1,name=excluded.name,
               group_id=excluded.group_id,phone_column_id=excluded.phone_column_id,
               reported_by_column_id=excluded.reported_by_column_id,
               message_column_id=excluded.message_column_id,enabled=$9,
               token_hash=coalesce(excluded.token_hash,board_integrations.token_hash),
               updated_at=clock_timestamp()
             RETURNING {FIELDS}"
        ),
        &[
            &cmd.id,
            &cmd.board.as_uuid(),
            &name,
            &cmd.kind.as_str(),
            &group,
            &cmd.phone_column_id,
            &cmd.reported_by_column_id,
            &cmd.message_column_id,
            &cmd.enabled,
            &hash_arg,
            &actor,
            &insert_enabled,
        ],
    )?;
    Ok(integration(row))
}

/// Flip the enabled flag at the accepted revision without changing any other
/// setting. A token must already be stored.
pub fn set_integration_enabled(
    tx: &mut Transaction<'_>,
    board: BoardId,
    id: Uuid,
    enabled: bool,
    expected: i64,
) -> Result<Integration, IntegrationError> {
    use IntegrationError::*;
    lock_board(tx, board).map_err(|_| MissingItem)?;
    let row = tx
        .query_opt(
            &format!(
                "SELECT {FIELDS} FROM board_integrations
                 WHERE id=$1 AND board_id=$2 FOR UPDATE"
            ),
            &[&id, &board.as_uuid()],
        )?
        .ok_or(MissingItem)?;
    let entry = integration(row);
    if entry.revision != expected {
        return Err(Conflict);
    }
    if enabled && !entry.has_token {
        return Err(Invalid);
    }
    let row = tx.query_one(
        &format!(
            "UPDATE board_integrations SET enabled=$3,revision=revision+1,
             updated_at=clock_timestamp() WHERE id=$1 AND board_id=$2 RETURNING {FIELDS}"
        ),
        &[&id, &board.as_uuid(), &enabled],
    )?;
    Ok(integration(row))
}
