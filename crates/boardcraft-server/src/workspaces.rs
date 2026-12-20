use boardcraft_account::Role;
use boardcraft_api::{
    BoardSummary, CreateBoard, WorkspaceAsset, WorkspaceCollaborator, WorkspaceDetails,
};
use boardcraft_board::{
    BoardId,
    organization::{self, OrganizationError},
};
use postgres::{Client, IsolationLevel, Transaction};
use tiny_http::Method;
use uuid::Uuid;

use crate::{ApiResult, access, read_json, wire::WireRequest};

pub(super) fn route(
    db: &mut Client,
    request: &mut dyn WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    let workspace = match (
        request.method(),
        path.split('/').collect::<Vec<_>>().as_slice(),
    ) {
        (&Method::Get, ["", "navigation", "workspaces", workspace, "details"]) => {
            Uuid::parse_str(workspace).map_err(|_| 404u16)?
        }
        (&Method::Post, ["", "navigation", "workspaces", workspace, "boards"]) => {
            let workspace = Uuid::parse_str(workspace).map_err(|_| 404u16)?;
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Draft {
                id: Uuid,
                workspace_id: Uuid,
                name: String,
                #[serde(default)]
                position: i32,
            }
            let Draft {
                id,
                workspace_id,
                name,
                position,
            } = read_json(request)?;
            let board = create_board(
                db,
                actor?,
                workspace,
                CreateBoard {
                    id,
                    workspace_id,
                    name,
                },
                position,
            )?;
            return Ok((serde_json::to_vec(&board).map_err(|_| 500u16)?, None));
        }
        _ => return Err(404),
    };
    let actor = actor?;
    let mut tx = db
        .build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .start()
        .map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?;
    let details = read_details(&mut tx, account.id, workspace)?;
    tx.commit().map_err(unavailable)?;
    Ok((serde_json::to_vec(&details).map_err(|_| 500u16)?, None))
}

fn create_board(
    db: &mut Client,
    actor: access::Actor,
    workspace: Uuid,
    input: CreateBoard,
    position: i32,
) -> Result<BoardSummary, u16> {
    let mut tx = db.transaction().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?;
    if account.role != Role::Owner {
        return Err(403);
    }
    BoardId::new(input.id).ok_or(422u16)?;
    let name = organization::validate_board_name(&input.name).map_err(organization_error)?;
    if input.workspace_id != workspace {
        return Err(422);
    }
    // Hold the workspace and its grant through commit, including on retry.
    let visible_workspace = format!(
        "SELECT 1 FROM workspaces w WHERE w.id=$2 AND {} FOR SHARE",
        access::workspace_visible("FOR SHARE")
    );
    tx.query_opt(&visible_workspace, &[&account.id, &workspace])
        .map_err(unavailable)?
        .ok_or(404u16)?;
    let created =
        organization::create_board(&mut tx, input.id, workspace, &name, position, account.id)
            .map_err(organization_error)?;
    if created.created {
        access::founding_owner(&mut tx, input.id, account.id).map_err(unavailable)?;
    }
    tx.commit().map_err(unavailable)?;
    Ok(BoardSummary {
        id: created.id,
        workspace_id: created.workspace_id,
        name: created.name,
    })
}

fn read_details(
    tx: &mut Transaction<'_>,
    actor: Uuid,
    workspace: Uuid,
) -> Result<WorkspaceDetails, u16> {
    let visible_workspace = format!(
        "SELECT w.creator_id FROM workspaces w WHERE w.id=$2 AND {}",
        access::workspace_visible("")
    );
    let owner: Uuid = tx
        .query_opt(&visible_workspace, &[&actor, &workspace])
        .map_err(unavailable)?
        .ok_or(404u16)?
        .get(0);

    let visible_assets = format!(
        "SELECT b.board_id, a.username,
                to_char(b.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
                to_char(b.modified_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
                b.folder, b.is_template, f.account_id IS NOT NULL
         FROM board_policies b
         LEFT JOIN accounts a ON a.id=b.creator_id AND a.active
         LEFT JOIN board_favorites f ON f.board_id=b.board_id AND f.account_id=$1
         WHERE b.workspace_id=$2 AND {}
         ORDER BY b.position,b.name,b.board_id LIMIT 2000",
        access::board_visible("")
    );
    let assets = tx
        .query(&visible_assets, &[&actor, &workspace])
        .map_err(unavailable)?
        .into_iter()
        .map(|row| WorkspaceAsset {
            board_id: row.get(0),
            creator: row.get(1),
            created_at: row.get(2),
            modified_at: row.get(3),
            folder: row.get(4),
            is_template: row.get(5),
            favorite: row.get(6),
        })
        .collect();

    // All supported account roles are internal application roles, including Viewer.
    let collaborators = tx
        .query(
            "SELECT a.username, p.title, a.email, a.id=$2
             FROM (SELECT $2::uuid AS id
                   UNION SELECT account_id FROM workspace_members WHERE workspace_id=$1) members
             JOIN accounts a ON a.id=members.id AND a.active
             LEFT JOIN personal_profiles p ON p.account_id=a.id
             ORDER BY lower(a.username),a.id",
            &[&workspace, &owner],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| WorkspaceCollaborator {
            name: row.get(0),
            title: row.get(1),
            email: row.get(2),
            owner: row.get(3),
        })
        .collect();
    Ok(WorkspaceDetails {
        assets,
        collaborators: Some(collaborators),
    })
}

fn unavailable(_: postgres::Error) -> u16 {
    log::error!("workspace details unavailable");
    503
}

fn organization_error(error: OrganizationError) -> u16 {
    match error {
        OrganizationError::Missing => 404,
        OrganizationError::Conflict => 409,
        OrganizationError::Invalid => 422,
        OrganizationError::Inconsistent => 500,
        OrganizationError::HistoryUnavailable => 503,
        OrganizationError::Structure(_) => 500,
        OrganizationError::Database(error) => unavailable(error),
    }
}
