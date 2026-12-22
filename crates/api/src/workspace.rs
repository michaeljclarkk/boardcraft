use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateBoard {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
}

/// The application's `BoardRecord`: the navigation list entry plus the organization
/// fields (state, folder, access type, template flag and favorite) the board
/// row menu and board actions need. The host exposes the same fields on the
/// navigation read, so Windows, browser and Android share this one shape.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardRecord {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub position: i32,
    pub revision: i64,
    pub state: String,
    #[serde(alias = "type")]
    pub access_type: String,
    pub folder: Option<String>,
    pub is_template: bool,
    pub favorite: bool,
    #[serde(default)]
    pub subscriber_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<crate::plugins::ui::Installed>,
}

/// The navigation read's board list, decoded as one payload.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardCatalog {
    pub boards: Vec<BoardRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameBoard {
    pub name: String,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeBoardState {
    pub state: String,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetBoardFolder {
    pub folder: Option<String>,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveBoard {
    pub workspace_id: Uuid,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetBoardTemplate {
    pub template: bool,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetBoardAccess {
    #[serde(rename = "type")]
    pub access_type: String,
    pub subscriber_ids: Vec<Uuid>,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyBoardStructure {
    pub id: Uuid,
    pub name: String,
    pub revision: i64,
    pub content: String,
    pub template: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceDetails {
    pub assets: Vec<WorkspaceAsset>,
    pub collaborators: Option<Vec<WorkspaceCollaborator>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceAsset {
    pub board_id: Uuid,
    pub creator: Option<String>,
    pub created_at: Option<String>,
    pub modified_at: Option<String>,
    pub folder: Option<String>,
    pub is_template: bool,
    pub favorite: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceCollaborator {
    pub name: String,
    pub title: Option<String>,
    pub email: Option<String>,
    pub owner: bool,
}
