use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct DirectoryQuery {
    #[serde(default)]
    pub permissions: bool,
    #[serde(default)]
    pub ownership: bool,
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
    Ownership(OwnershipAction),
    ApiKey {
        operation: KeyOperation,
        revision: i32,
    },
    WorkspaceAccess {
        id: Uuid,
        change: WorkspaceChange,
    },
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
    #[serde(default)]
    pub ownership: Option<OwnershipPage>,
    #[serde(default)]
    pub key: Option<KeyStatus>,
    #[serde(default)]
    pub sharing: Option<WorkspaceSharing>,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceEntry>,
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

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub enum KeyOperation {
    Status,
    Create,
    Reveal,
    Regenerate,
    Revoke,
}
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct KeyStatus {
    pub revision: i32,
    pub prefix: Option<String>,
    pub created: Option<String>,
    pub used: Option<String>,
    pub secret: Option<String>,
}
#[derive(Clone, Deserialize, Serialize)]
pub enum WorkspaceChange {
    Read,
    Create {
        name: String,
    },
    Save {
        name: String,
        revision: i32,
        position: i32,
    },
    Rename {
        name: String,
        revision: i32,
    },
    Archive {
        revision: i32,
    },
    Delete {
        revision: i32,
    },
    Restore {
        revision: i32,
    },
    Recovery,
    SetOpen {
        open: bool,
        revision: i32,
    },
    Member {
        account: Uuid,
        joined: bool,
    },
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub id: Uuid,
    pub name: String,
    pub revision: i32,
    pub active: bool,
    #[serde(default)]
    pub archived: bool,
    pub open: bool,
}
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct WorkspaceSharing {
    pub open: bool,
    pub creator: Uuid,
    pub members: Vec<Uuid>,
    pub revision: i32,
}

// Reference permission descriptions are shared by GraphQL and the interactive guide.
pub type PermissionCells = [&'static str; 4];
type Entry = (&'static str, &'static str, PermissionCells);
const ADMIN: PermissionCells = ["Yes", "No", "No", "No"];
const WRITE: PermissionCells = ["Yes", "Yes", "No", "No"];
const AUTHORED: PermissionCells = ["Any author", "Own only", "No", "No"];
const INTERNAL: PermissionCells = ["Yes", "Yes", "Yes", "No"];
pub const PERMISSION_GROUPS: &[(&str, &[Entry])] = &[
    (
        "Boards",
        &[
            (
                "Read main boards",
                "Members and Viewers must also have workspace access: an open workspace, or creator or member of a closed workspace.",
                INTERNAL,
            ),
            (
                "Read private boards",
                "Workspace access still applies. Admin's account role passes both visibility checks.",
                [
                    "Yes",
                    "Creator or subscriber",
                    "Creator or subscriber",
                    "No",
                ],
            ),
            (
                "Read shareable boards",
                "An individual board subscription gives a Guest access even in a closed workspace. It does not open other boards.",
                [
                    "Yes",
                    "Creator or subscriber",
                    "Creator or subscriber",
                    "Subscriber only",
                ],
            ),
            (
                "Create or rename a board",
                "Board ownership or a subscription does not grant the account Admin role required here.",
                ADMIN,
            ),
        ],
    ),
    (
        "Items and updates",
        &[
            (
                "Change an item name",
                "On an accessible active board; assignment and authorship are not required.",
                WRITE,
            ),
            (
                "Change item approval",
                "Changing the approval value requires Admin, even for the item's creator.",
                ADMIN,
            ),
            (
                "Post an update or reply",
                "Applies to a new post on an accessible item.",
                WRITE,
            ),
            (
                "Edit an update or reply",
                "Imported historical posts cannot be edited, even by Admin.",
                AUTHORED,
            ),
        ],
    ),
    (
        "Teams",
        &[
            ("Browse the team directory", "Lists active teams.", INTERNAL),
            (
                "Rename a team",
                "Team ownership is recorded on the team membership; belonging to the team alone is insufficient.",
                ["Yes", "Team owner only", "No", "No"],
            ),
        ],
    ),
    (
        "Views and workflows",
        &[
            (
                "Select a saved view",
                "Changes the signed-in person's selection on an accessible board.",
                ["Yes"; 4],
            ),
            (
                "Edit an author-created view",
                "Author restriction applies to non-preset views. Admin and Member may also edit presets.",
                AUTHORED,
            ),
            (
                "Save a board automation rule",
                "The account role is checked, not rule authorship. An archived or unresolved rule must be restored or resolved before editing.",
                ADMIN,
            ),
        ],
    ),
    (
        "Account and API",
        &[
            (
                "Manage local accounts",
                "Requires a current interactive Admin. You cannot demote, disable or delete yourself.",
                ADMIN,
            ),
            (
                "Create a personal API key",
                "Requires an interactive session. A key acts as its account and cannot manage keys or open the account directory.",
                ["Own only", "Own only", "Own only", "No"],
            ),
        ],
    ),
];

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum OwnershipAction {
    Choices {
        recipients: bool,
        search: String,
    },
    Preview {
        current_owner_id: Option<Uuid>,
        recipient_id: Uuid,
        after: Option<Uuid>,
    },
    Add {
        current_owner_id: Option<Uuid>,
        recipient_id: Uuid,
        selection: Vec<(Uuid, i32)>,
    },
}
#[derive(Clone, Default, Debug, Deserialize, Serialize)]
pub struct OwnershipPage {
    pub sources: Vec<OwnershipAccount>,
    pub recipients: Vec<OwnershipAccount>,
    pub boards: Vec<OwnershipBoard>,
    pub has_more: bool,
    pub result: Option<(i32, i32)>,
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct OwnershipAccount {
    pub id: Uuid,
    pub username: String,
    pub disabled: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct OwnershipBoard {
    pub board_id: Uuid,
    pub name: Option<String>,
    pub revision: i32,
}
