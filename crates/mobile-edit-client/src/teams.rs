use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct DirectoryQuery {
    pub users: bool,
    pub search: String,
    pub role: String,
    pub mine: bool,
    pub deleted: bool,
    pub offset: usize,
    pub team: Option<Uuid>,
    pub inspect: Option<Uuid>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct DirectoryRequest {
    pub query: DirectoryQuery,
    pub action: Option<DirectoryAction>,
}

#[derive(Clone, Deserialize, Serialize)]
pub enum DirectoryAction {
    SaveUser {
        id: Option<Uuid>,
        revision: i32,
        username: String,
        email: String,
        role: String,
        active: bool,
        password: String,
    },
    EndSessions {
        id: Uuid,
        revision: i32,
        confirmed: bool,
    },
    DeleteUser {
        id: Uuid,
        revision: i32,
    },
    CreateTeam {
        id: Uuid,
        name: String,
        avatar: Option<String>,
        members: Vec<Uuid>,
    },
    ChangeTeam {
        id: Uuid,
        revision: i32,
        change: TeamChange,
    },
    RequestJoin {
        team: Uuid,
        request: Uuid,
    },
    ResolveJoin {
        team: Uuid,
        revision: i32,
        request: Uuid,
        decision: JoinDecision,
    },
}

#[derive(Clone, Deserialize, Serialize)]
pub enum TeamChange {
    Edit {
        name: String,
        avatar: Option<String>,
    },
    Add(Uuid),
    Remove(Uuid),
    Promote(Uuid),
    Demote(Uuid),
    Claim,
    Subscribe {
        board: Uuid,
        subscribed: bool,
    },
    Delete,
    Restore,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum JoinDecision {
    Approve,
    Reject,
    Cancel,
}

#[derive(Default, Clone, Deserialize, Serialize)]
pub struct DirectoryPage {
    pub error: Option<String>,
    pub current: Uuid,
    pub role: String,
    pub active_admins: usize,
    pub ended_sessions: Option<usize>,
    pub total: usize,
    pub users: Vec<ManagedUser>,
    pub teams: Vec<TeamSummary>,
    pub detail: Option<TeamDetail>,
    pub people: Vec<TeamPerson>,
    pub boards: Vec<TeamBoard>,
    pub access: Vec<String>,
    pub mail: MailSetup,
}
#[derive(Default, Clone, Deserialize, Serialize)]
pub struct MailSetup {
    pub inbound_domain: Option<String>,
    pub inbound_mx_host: Option<String>,
    pub outbound_domain: Option<String>,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct ManagedUser {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: String,
    pub active: bool,
    pub revision: i32,
    pub needs_password: bool,
    pub reset_requested: bool,
    pub session_count: usize,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct TeamSummary {
    pub id: Uuid,
    pub name: String,
    pub avatar: Option<String>,
    pub revision: i32,
    pub count: usize,
    pub member: bool,
    pub owner: bool,
    pub deleted: bool,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct TeamPerson {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    pub title: String,
    pub role: String,
    pub avatar: Option<String>,
    pub owner: bool,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct TeamBoard {
    pub id: Uuid,
    pub name: String,
    pub workspace: String,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct JoinRequest {
    pub id: Uuid,
    pub user: Uuid,
    pub name: String,
    pub state: String,
    pub created: String,
    pub cancelled_by_deletion: bool,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct TeamDetail {
    pub team: TeamSummary,
    pub members: Vec<TeamPerson>,
    pub requests: Vec<JoinRequest>,
    pub boards: Vec<TeamBoard>,
}
