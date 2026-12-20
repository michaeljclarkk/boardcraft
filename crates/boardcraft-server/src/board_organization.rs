//! Owner-only board organization: rename, lifecycle state, folder/workspace
//! movement, template/type changes, duplication and workspace recovery.
use boardcraft_account::Role;
use boardcraft_board::organization::{self, BoardMetadata, DuplicateContent, OrganizationError};
use boardcraft_board::store::ReorderError;
use postgres::{Client, Transaction};
use serde::{Deserialize, Serialize};
use tiny_http::Method;
use uuid::Uuid;

use crate::{ApiResult, access, read_json, wire::WireRequest};

const BOARD_LIST_LIMIT: i64 = 500;

#[derive(Clone, Debug, Serialize)]
pub(super) struct BoardRecord {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub position: i32,
    pub revision: i64,
    pub state: String,
    #[serde(rename = "type")]
    pub access_type: String,
    pub folder: Option<String>,
    pub is_template: bool,
    pub favorite: bool,
    pub subscriber_ids: Vec<Uuid>,
}

impl From<BoardMetadata> for BoardRecord {
    fn from(record: BoardMetadata) -> Self {
        Self {
            id: record.id,
            workspace_id: record.workspace_id,
            name: record.name,
            position: record.position,
            revision: record.revision,
            state: record.state,
            access_type: record.kind,
            folder: record.folder,
            is_template: record.is_template,
            favorite: record.favorite,
            subscriber_ids: record.subscriber_ids,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameDraft {
    name: String,
    revision: i64,
    workspace_id: Option<Uuid>,
    position: Option<i32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateDraft {
    state: String,
    revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderDraft {
    folder: Option<String>,
    revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceDraft {
    workspace_id: Uuid,
    revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateDraft {
    template: bool,
    revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccessDraft {
    #[serde(rename = "type")]
    access_type: String,
    #[serde(default)]
    subscriber_ids: Vec<Uuid>,
    revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DuplicateDraft {
    id: Uuid,
    name: String,
    revision: i64,
    #[serde(default = "items_content")]
    content: String,
    #[serde(default)]
    template: bool,
}

fn items_content() -> String {
    "items".into()
}

pub(super) fn is_route(method: &Method, path: &str) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    let parts: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    matches!(
        (method, parts.as_slice()),
        (&Method::Get, ["navigation", "boards", _, "record"])
            | (
                &Method::Get,
                ["navigation", "workspaces", _, "archived-boards"]
            )
            | (
                &Method::Put,
                [
                    "navigation",
                    "boards",
                    _,
                    "name" | "state" | "folder" | "workspace" | "template" | "type",
                ],
            )
            | (&Method::Post, ["navigation", "boards", _, "duplicate"])
    )
}

pub(super) fn route(
    db: &mut Client,
    request: &mut dyn WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    let path = path.split('?').next().unwrap_or(path);
    let parts: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let action = match (request.method(), parts.as_slice()) {
        (&Method::Get, ["navigation", "boards", board, "record"]) => Action::Record(uuid(board)?),
        (&Method::Put, ["navigation", "boards", board, "name"]) => {
            Action::Rename(uuid(board)?, read_json(request)?)
        }
        (&Method::Put, ["navigation", "boards", board, "state"]) => {
            Action::State(uuid(board)?, read_json(request)?)
        }
        (&Method::Put, ["navigation", "boards", board, "folder"]) => {
            Action::Folder(uuid(board)?, read_json(request)?)
        }
        (&Method::Put, ["navigation", "boards", board, "workspace"]) => {
            Action::Workspace(uuid(board)?, read_json(request)?)
        }
        (&Method::Put, ["navigation", "boards", board, "template"]) => {
            Action::Template(uuid(board)?, read_json(request)?)
        }
        (&Method::Put, ["navigation", "boards", board, "type"]) => {
            Action::Access(uuid(board)?, read_json(request)?)
        }
        (&Method::Post, ["navigation", "boards", board, "duplicate"]) => {
            Action::Duplicate(uuid(board)?, read_json(request)?)
        }
        (&Method::Get, ["navigation", "workspaces", workspace, "archived-boards"]) => {
            Action::Archived(uuid(workspace)?)
        }
        _ => return Err(404),
    };
    let actor = actor?;
    let mut tx = db.transaction().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?;
    let body = match action {
        Action::Record(board) => {
            let record = load(&mut tx, &account, board)?.ok_or(404u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
        }
        Action::Rename(board, draft) => {
            owner(&account)?;
            let record = organization::rename_board(
                &mut tx,
                board,
                account.id,
                draft.revision,
                draft.workspace_id,
                &draft.name,
                draft.position,
            )
            .map_err(organization_error)?;
            serde_json::to_vec(&BoardRecord::from(record)).map_err(|_| 500u16)?
        }
        Action::State(board, draft) => {
            owner(&account)?;
            let record = organization::set_board_state(
                &mut tx,
                board,
                account.id,
                draft.revision,
                &draft.state,
            )
            .map_err(organization_error)?;
            serde_json::to_vec(&BoardRecord::from(record)).map_err(|_| 500u16)?
        }
        Action::Folder(board, draft) => {
            owner(&account)?;
            let record = organization::set_board_folder(
                &mut tx,
                board,
                account.id,
                draft.revision,
                draft.folder.as_deref(),
            )
            .map_err(organization_error)?;
            serde_json::to_vec(&BoardRecord::from(record)).map_err(|_| 500u16)?
        }
        Action::Workspace(board, draft) => {
            owner(&account)?;
            let record = organization::move_board_to_workspace(
                &mut tx,
                board,
                account.id,
                draft.revision,
                draft.workspace_id,
                |tx| {
                    let sql = format!(
                        "SELECT 1 FROM workspaces w WHERE w.id=$2 AND {} FOR SHARE",
                        access::workspace_visible("FOR SHARE")
                    );
                    tx.query_opt(&sql, &[&account.id, &draft.workspace_id])
                        .map_err(OrganizationError::Database)?
                        .ok_or(OrganizationError::Missing)?;
                    Ok(())
                },
            )
            .map_err(organization_error)?;
            serde_json::to_vec(&BoardRecord::from(record)).map_err(|_| 500u16)?
        }
        Action::Template(board, draft) => {
            owner(&account)?;
            let record = organization::set_board_template(
                &mut tx,
                board,
                account.id,
                draft.revision,
                draft.template,
            )
            .map_err(organization_error)?;
            serde_json::to_vec(&BoardRecord::from(record)).map_err(|_| 500u16)?
        }
        Action::Access(board, draft) => {
            owner(&account)?;
            let record = organization::set_board_access(
                &mut tx,
                board,
                account.id,
                draft.revision,
                &draft.access_type,
                &draft.subscriber_ids,
                |tx, kind, ids| {
                    if ids.is_empty() {
                        return Ok(());
                    }
                    let ids = ids.to_vec();
                    let roles: Vec<String> = tx
                        .query(
                            "SELECT role::text FROM accounts WHERE id=ANY($1) AND active",
                            &[&ids],
                        )
                        .map_err(OrganizationError::Database)?
                        .into_iter()
                        .map(|row| row.get(0))
                        .collect();
                    if roles.len() != ids.len()
                        || (kind != "shareable"
                            && roles.iter().any(|role| role.eq_ignore_ascii_case("guest")))
                    {
                        return Err(OrganizationError::Invalid);
                    }
                    Ok(())
                },
            )
            .map_err(organization_error)?;
            serde_json::to_vec(&BoardRecord::from(record)).map_err(|_| 500u16)?
        }
        Action::Duplicate(board, draft) => {
            owner(&account)?;
            let content = match draft.content.as_str() {
                "structure" => DuplicateContent::Structure,
                "items" => DuplicateContent::Items,
                // The board operation rejects this after the same source,
                // revision, copy-identity, name and existence checks as before.
                _ => DuplicateContent::Invalid,
            };
            let record = organization::duplicate_board(
                &mut tx,
                board,
                account.id,
                draft.revision,
                draft.id,
                &draft.name,
                content,
                draft.template,
            )
            .map_err(organization_error)?;
            crate::access::founding_owner(&mut tx, draft.id, account.id).map_err(unavailable)?;
            serde_json::to_vec(&BoardRecord::from(record)).map_err(|_| 500u16)?
        }
        Action::Archived(workspace) => {
            owner(&account)?;
            let sql = format!(
                "SELECT b.board_id,b.workspace_id,b.name,b.position,r.revision,b.state,
                        b.kind,b.folder,b.is_template,(f.account_id IS NOT NULL),
                        coalesce(array(SELECT s.account_id FROM board_subscribers s
                                       WHERE s.board_id=b.board_id ORDER BY s.account_id),
                                 ARRAY[]::uuid[])
                 FROM board_policies b
                 JOIN boards r ON r.id=b.board_id
                 JOIN workspaces w ON w.id=b.workspace_id
                 LEFT JOIN board_favorites f ON f.board_id=b.board_id AND f.account_id=$1
                 WHERE b.workspace_id=$2 AND b.state IN ('archived','deleted') AND {}
                 ORDER BY b.name,b.board_id LIMIT $3",
                access::workspace_visible("")
            );
            let records = tx
                .query(&sql, &[&account.id, &workspace, &BOARD_LIST_LIMIT])
                .map_err(unavailable)?
                .into_iter()
                .map(board_record)
                .collect::<Vec<_>>();
            serde_json::to_vec(&records).map_err(|_| 500u16)?
        }
    };
    tx.commit().map_err(unavailable)?;
    Ok((body, None))
}

enum Action {
    Record(Uuid),
    Rename(Uuid, RenameDraft),
    State(Uuid, StateDraft),
    Folder(Uuid, FolderDraft),
    Workspace(Uuid, WorkspaceDraft),
    Template(Uuid, TemplateDraft),
    Access(Uuid, AccessDraft),
    Duplicate(Uuid, DuplicateDraft),
    Archived(Uuid),
}

/// Read one visible board record for the acting account. The visibility
/// predicates are the server's access policy; the board crate owns the
/// organization mutations and their policy-free record read.
fn load(
    tx: &mut Transaction<'_>,
    account: &boardcraft_account::Account,
    board: Uuid,
) -> Result<Option<BoardRecord>, u16> {
    let sql = format!(
        "SELECT b.board_id,b.workspace_id,b.name,b.position,r.revision,b.state,
                b.kind,b.folder,b.is_template,(f.account_id IS NOT NULL),
                coalesce(array(SELECT s.account_id FROM board_subscribers s
                               WHERE s.board_id=b.board_id ORDER BY s.account_id), ARRAY[]::uuid[])
         FROM board_policies b
         JOIN boards r ON r.id=b.board_id
         JOIN workspaces w ON w.id=b.workspace_id
         LEFT JOIN board_favorites f ON f.board_id=b.board_id AND f.account_id=$1
         WHERE b.board_id=$2 AND {} AND {}",
        access::board_visible(""),
        access::workspace_visible(""),
    );
    Ok(tx
        .query_opt(&sql, &[&account.id, &board])
        .map_err(unavailable)?
        .map(board_record))
}

fn board_record(row: postgres::Row) -> BoardRecord {
    BoardRecord {
        id: row.get(0),
        workspace_id: row.get(1),
        name: row.get(2),
        position: row.get(3),
        revision: row.get(4),
        state: row.get(5),
        access_type: row.get(6),
        folder: row.get(7),
        is_template: row.get(8),
        favorite: row.get(9),
        subscriber_ids: row.get(10),
    }
}

fn owner(account: &boardcraft_account::Account) -> Result<(), u16> {
    if account.role == Role::Owner {
        Ok(())
    } else {
        Err(403)
    }
}

fn uuid(raw: &str) -> Result<Uuid, u16> {
    Uuid::parse_str(raw).map_err(|_| 404u16)
}

fn organization_error(error: OrganizationError) -> u16 {
    match error {
        OrganizationError::Missing => 404,
        OrganizationError::Conflict => 409,
        OrganizationError::Invalid => 422,
        OrganizationError::Inconsistent => 500,
        OrganizationError::HistoryUnavailable => 503,
        OrganizationError::Structure(error) => order_error(error),
        OrganizationError::Database(error) => unavailable(error),
    }
}

fn order_error(error: ReorderError) -> u16 {
    match error {
        ReorderError::Conflict => 409,
        ReorderError::Invalid => 422,
        ReorderError::Missing => 404,
        ReorderError::TooLarge => 413,
        ReorderError::Database(error) => {
            log::error!("board organization sqlstate={:?}", error.code());
            500
        }
    }
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!("board organization unavailable sqlstate={:?}", error.code());
    503
}
