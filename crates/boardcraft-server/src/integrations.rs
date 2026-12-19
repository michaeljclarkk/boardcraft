//! Owner-only saved board integrations. The application reads and saves one
//! Aircall setup per board at an accepted revision; delivery to the provider
//! belongs to the integration service and is not part of the board rules.
use boardcraft_account::Role;
use boardcraft_board::{
    BoardId,
    store::integrations::{
        self, IntegrationError, IntegrationKind, SaveIntegration, save_integration,
    },
};
use postgres::Client;
use serde::{Deserialize, Serialize};
use tiny_http::Method;
use uuid::Uuid;

use crate::{ApiResult, access, read_json, wire::WireRequest};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(super) struct BoardIntegration {
    pub id: Uuid,
    pub board_id: Uuid,
    pub revision: i64,
    pub name: String,
    pub kind: String,
    pub group_id: String,
    pub phone_column_id: Option<Uuid>,
    pub reported_by_column_id: Option<Uuid>,
    pub message_column_id: Option<Uuid>,
    pub enabled: bool,
    pub has_token: bool,
    pub actor_id: Uuid,
    pub created_by: Uuid,
}

impl From<integrations::Integration> for BoardIntegration {
    fn from(entry: integrations::Integration) -> Self {
        Self {
            id: entry.id,
            board_id: entry.board_id,
            revision: entry.revision,
            name: entry.name,
            kind: entry.kind.as_str().to_owned(),
            group_id: entry.group_id,
            phone_column_id: entry.phone_column_id,
            reported_by_column_id: entry.reported_by_column_id,
            message_column_id: entry.message_column_id,
            enabled: entry.enabled,
            has_token: entry.has_token,
            actor_id: entry.actor_id,
            created_by: entry.created_by,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveDraft {
    id: Uuid,
    revision: i64,
    name: String,
    kind: String,
    group_id: String,
    #[serde(default)]
    phone_column_id: Option<Uuid>,
    #[serde(default)]
    reported_by_column_id: Option<Uuid>,
    #[serde(default)]
    message_column_id: Option<Uuid>,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    token: Option<String>,
}

pub(super) fn is_route(method: &Method, path: &str) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    let parts = segments(path);
    matches!(
        (method, parts.as_slice()),
        (&Method::Get, ["navigation", "boards", _, "integrations"])
            | (&Method::Put, ["navigation", "boards", _, "integrations"])
    )
}

pub(super) fn route(
    db: &mut Client,
    request: &mut dyn WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    let path = path.split('?').next().unwrap_or(path);
    let parts = segments(path);
    let board = match parts.as_slice() {
        ["navigation", "boards", board, "integrations"] => uuid(board)?,
        _ => return Err(404),
    };
    let actor = actor?;
    let board = BoardId::new(board).ok_or(404u16)?;
    let mut tx = db.transaction().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(&mut tx, &account, board, access::Operation::SelectedRead)?;
    let body = match request.method() {
        &Method::Get => {
            owner(&account)?;
            let entries = integrations::list_integrations(&mut tx, board).map_err(unavailable)?;
            serde_json::to_vec(
                &entries
                    .into_iter()
                    .map(BoardIntegration::from)
                    .collect::<Vec<_>>(),
            )
            .map_err(|_| 500u16)?
        }
        &Method::Put => {
            owner(&account)?;
            let draft: SaveDraft = read_json(request)?;
            let kind = match draft.kind.as_str() {
                "call" => IntegrationKind::Call,
                "sms" => IntegrationKind::Sms,
                _ => return Err(422),
            };
            let saved = save_integration(
                &mut tx,
                account.id,
                &SaveIntegration {
                    id: draft.id,
                    board,
                    revision: draft.revision,
                    name: &draft.name,
                    kind,
                    group: &draft.group_id,
                    phone_column_id: draft.phone_column_id,
                    reported_by_column_id: draft.reported_by_column_id,
                    message_column_id: draft.message_column_id,
                    enabled: draft.enabled,
                    token: draft.token.as_deref(),
                },
            )
            .map_err(integration_error)?;
            serde_json::to_vec(&BoardIntegration::from(saved)).map_err(|_| 500u16)?
        }
        _ => return Err(404),
    };
    tx.commit().map_err(unavailable)?;
    Ok((body, None))
}

fn segments(path: &str) -> Vec<&str> {
    path.trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .collect()
}

fn uuid(raw: &str) -> Result<Uuid, u16> {
    raw.parse().map_err(|_| 404u16)
}

fn owner(account: &boardcraft_account::Account) -> Result<(), u16> {
    if account.role == Role::Owner {
        Ok(())
    } else {
        Err(403)
    }
}

fn integration_error(error: IntegrationError) -> u16 {
    match error {
        IntegrationError::Invalid | IntegrationError::TooLarge => 422,
        IntegrationError::MissingItem => 404,
        IntegrationError::Conflict => 409,
        IntegrationError::Database(_) => 503,
    }
}

fn unavailable<T>(_: T) -> u16 {
    503
}
