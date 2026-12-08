use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateBoard {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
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
