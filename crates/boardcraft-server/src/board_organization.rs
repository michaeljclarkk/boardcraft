//! Owner-only board organization: rename, lifecycle state, folder/workspace
//! movement, template/type changes, duplication and workspace recovery.
use boardcraft_account::Role;
use boardcraft_board::{BoardId, store};
use postgres::{Client, Transaction};
use serde::{Deserialize, Serialize};
use tiny_http::Method;
use uuid::Uuid;

use crate::{ApiResult, access, read_json, wire::WireRequest};

const NAME_LIMIT: usize = 160;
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
    let mut structure = None;
    let body = match action {
        Action::Record(board) => {
            let record = load(&mut tx, &account, board, false, false)?.ok_or(404u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
        }
        Action::Rename(board, draft) => {
            owner(&account)?;
            let record = load(&mut tx, &account, board, true, true)?.ok_or(404u16)?;
            structure = Some(crate::activity::Structure::capture(&mut tx, board)?);
            if draft
                .workspace_id
                .is_some_and(|id| id != record.workspace_id)
            {
                return Err(422);
            }
            conflict(record.revision, draft.revision)?;
            let name = board_name(&draft.name)?;
            tx.execute(
                "UPDATE board_policies SET name=$2,position=COALESCE($3,position),modified_at=now() WHERE board_id=$1",
                &[&board, &name, &draft.position],
            )
            .map_err(unavailable)?;
            bump(&mut tx, board)?;
            let record = load(&mut tx, &account, board, true, false)?.ok_or(404u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
        }
        Action::State(board, draft) => {
            owner(&account)?;
            let record = load(&mut tx, &account, board, true, true)?.ok_or(404u16)?;
            structure = Some(crate::activity::Structure::capture(&mut tx, board)?);
            conflict(record.revision, draft.revision)?;
            let state = resource_state(&draft.state)?;
            tx.execute(
                "UPDATE board_policies SET state=$2,active=$2='active',modified_at=now()
                 WHERE board_id=$1",
                &[&board, &state],
            )
            .map_err(unavailable)?;
            bump(&mut tx, board)?;
            let record = load(&mut tx, &account, board, true, false)?.ok_or(404u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
        }
        Action::Folder(board, draft) => {
            owner(&account)?;
            let record = load(&mut tx, &account, board, true, true)?.ok_or(404u16)?;
            structure = Some(crate::activity::Structure::capture(&mut tx, board)?);
            conflict(record.revision, draft.revision)?;
            let folder = draft.folder.as_deref().map(folder_name).transpose()?;
            tx.execute(
                "UPDATE board_policies SET folder=$2,modified_at=now() WHERE board_id=$1",
                &[&board, &folder],
            )
            .map_err(unavailable)?;
            bump(&mut tx, board)?;
            let record = load(&mut tx, &account, board, true, false)?.ok_or(404u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
        }
        Action::Workspace(board, draft) => {
            owner(&account)?;
            let record = load(&mut tx, &account, board, true, true)?.ok_or(404u16)?;
            structure = Some(crate::activity::Structure::capture(&mut tx, board)?);
            conflict(record.revision, draft.revision)?;
            if draft.workspace_id.is_nil() {
                return Err(422);
            }
            let sql = format!(
                "SELECT 1 FROM workspaces w WHERE w.id=$2 AND {} FOR SHARE",
                access::workspace_visible("FOR SHARE")
            );
            tx.query_opt(&sql, &[&account.id, &draft.workspace_id])
                .map_err(unavailable)?
                .ok_or(404u16)?;
            tx.execute(
                "UPDATE board_policies
                 SET workspace_id=$2,folder=NULL,modified_at=now() WHERE board_id=$1",
                &[&board, &draft.workspace_id],
            )
            .map_err(unavailable)?;
            bump(&mut tx, board)?;
            let record = load(&mut tx, &account, board, true, false)?.ok_or(404u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
        }
        Action::Template(board, draft) => {
            owner(&account)?;
            let record = load(&mut tx, &account, board, true, true)?.ok_or(404u16)?;
            structure = Some(crate::activity::Structure::capture(&mut tx, board)?);
            conflict(record.revision, draft.revision)?;
            tx.execute(
                "UPDATE board_policies SET is_template=$2,modified_at=now() WHERE board_id=$1",
                &[&board, &draft.template],
            )
            .map_err(unavailable)?;
            bump(&mut tx, board)?;
            let record = load(&mut tx, &account, board, true, false)?.ok_or(404u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
        }
        Action::Access(board, draft) => {
            owner(&account)?;
            let record = load(&mut tx, &account, board, true, true)?.ok_or(404u16)?;
            structure = Some(crate::activity::Structure::capture(&mut tx, board)?);
            conflict(record.revision, draft.revision)?;
            let kind = match draft.access_type.as_str() {
                "main" => "main",
                "private" => "private",
                "shareable" => "shareable",
                _ => return Err(422),
            };
            let mut ids = draft.subscriber_ids;
            ids.sort_unstable();
            ids.dedup();
            if ids.len() > 2000 || ids.iter().any(Uuid::is_nil) {
                return Err(422);
            }
            if kind == "main" {
                ids.clear();
            }
            if !ids.is_empty() {
                let roles: Vec<String> = tx
                    .query(
                        "SELECT role::text FROM accounts WHERE id=ANY($1) AND active",
                        &[&ids],
                    )
                    .map_err(unavailable)?
                    .into_iter()
                    .map(|row| row.get(0))
                    .collect();
                if roles.len() != ids.len()
                    || (kind != "shareable"
                        && roles.iter().any(|role| role.eq_ignore_ascii_case("guest")))
                {
                    return Err(422);
                }
            }
            tx.execute(
                "UPDATE board_policies SET kind=$2,modified_at=now() WHERE board_id=$1",
                &[&board, &kind],
            )
            .map_err(unavailable)?;
            tx.execute("DELETE FROM board_subscribers WHERE board_id=$1", &[&board])
                .map_err(unavailable)?;
            if !ids.is_empty() {
                tx.execute(
                    "INSERT INTO board_subscribers(board_id,account_id)
                     SELECT $1,unnest($2::uuid[])",
                    &[&board, &ids],
                )
                .map_err(unavailable)?;
            }
            bump(&mut tx, board)?;
            let record = load(&mut tx, &account, board, true, false)?.ok_or(404u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
        }
        Action::Duplicate(board, draft) => {
            owner(&account)?;
            let source = load(&mut tx, &account, board, true, true)?.ok_or(404u16)?;
            if source.state != "active" {
                return Err(422);
            }
            conflict(source.revision, draft.revision)?;
            let copy = BoardId::new(draft.id).ok_or(422u16)?;
            let name = board_name(&draft.name)?;
            if tx
                .query_opt(
                    "SELECT 1 FROM board_policies WHERE board_id=$1",
                    &[&copy.as_uuid()],
                )
                .map_err(unavailable)?
                .is_some()
            {
                return Err(409);
            }
            let include_items = match draft.content.as_str() {
                "structure" => false,
                "items" => true,
                _ => return Err(422),
            };
            let source_board = BoardId::new(board).ok_or(404u16)?;
            store::duplicate_board_structure(
                &mut tx,
                source_board,
                copy,
                include_items,
                account.id,
            )
            .map_err(order_error)?;
            tx.execute(
                "INSERT INTO board_policies
                 (board_id,workspace_id,name,position,kind,creator_id,active,state,
                  folder,is_template,created_at,modified_at)
                 VALUES($1,$2,$3,0,$4,$5,true,'active',$6,$7,now(),now())",
                &[
                    &copy.as_uuid(),
                    &source.workspace_id,
                    &name,
                    &source.access_type,
                    &account.id,
                    &source.folder,
                    &draft.template,
                ],
            )
            .map_err(unavailable)?;
            crate::access::founding_owner(&mut tx, copy.as_uuid(), account.id)
                .map_err(unavailable)?;
            if source.access_type != "main" {
                tx.execute(
                    "INSERT INTO board_subscribers(board_id,account_id)
                     SELECT $1,account_id FROM board_subscribers WHERE board_id=$2
                     ON CONFLICT DO NOTHING",
                    &[&copy.as_uuid(), &board],
                )
                .map_err(unavailable)?;
            }
            let record = load(&mut tx, &account, copy.as_uuid(), true, false)?.ok_or(500u16)?;
            serde_json::to_vec(&record).map_err(|_| 500u16)?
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
    if let Some(before) = structure {
        before.record(&mut tx, account.id)?;
    }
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

fn load(
    tx: &mut Transaction<'_>,
    account: &boardcraft_account::Account,
    board: Uuid,
    owner: bool,
    lock: bool,
) -> Result<Option<BoardRecord>, u16> {
    let visible = if owner {
        "TRUE".to_owned()
    } else {
        access::board_visible("")
    };
    let sql = format!(
        "SELECT b.board_id,b.workspace_id,b.name,b.position,r.revision,b.state,
                b.kind,b.folder,b.is_template,(f.account_id IS NOT NULL),
                coalesce(array(SELECT s.account_id FROM board_subscribers s
                               WHERE s.board_id=b.board_id ORDER BY s.account_id), ARRAY[]::uuid[])
         FROM board_policies b
         JOIN boards r ON r.id=b.board_id
         JOIN workspaces w ON w.id=b.workspace_id
         LEFT JOIN board_favorites f ON f.board_id=b.board_id AND f.account_id=$1
         WHERE b.board_id=$2 AND {} AND {} {}",
        visible,
        access::workspace_visible(""),
        if lock { "FOR UPDATE OF b,r" } else { "" }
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

fn conflict(current: i64, expected: i64) -> Result<(), u16> {
    if current == expected {
        Ok(())
    } else {
        Err(409)
    }
}

fn bump(tx: &mut Transaction<'_>, board: Uuid) -> Result<(), u16> {
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board],
    )
    .map_err(unavailable)?;
    Ok(())
}

fn board_name(raw: &str) -> Result<String, u16> {
    let name = raw.trim();
    if name.is_empty() || name.contains('\0') || name.encode_utf16().count() > NAME_LIMIT {
        return Err(422);
    }
    Ok(name.to_owned())
}

fn folder_name(raw: &str) -> Result<String, u16> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(422);
    }
    if name.contains('\0') || name.encode_utf16().count() > NAME_LIMIT {
        return Err(422);
    }
    Ok(name.to_owned())
}

fn resource_state(raw: &str) -> Result<&'static str, u16> {
    match raw {
        "active" => Ok("active"),
        "archived" => Ok("archived"),
        "deleted" => Ok("deleted"),
        _ => Err(422),
    }
}

fn uuid(raw: &str) -> Result<Uuid, u16> {
    Uuid::parse_str(raw).map_err(|_| 404u16)
}

fn order_error(error: store::ReorderError) -> u16 {
    match error {
        store::ReorderError::Conflict => 409,
        store::ReorderError::Invalid => 422,
        store::ReorderError::Missing => 404,
        store::ReorderError::TooLarge => 413,
        store::ReorderError::Database(error) => {
            log::error!("board organization sqlstate={:?}", error.code());
            500
        }
    }
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!("board organization unavailable sqlstate={:?}", error.code());
    503
}
