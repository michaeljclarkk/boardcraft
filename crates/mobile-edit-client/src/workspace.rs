use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateBoard {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
}

/// The reference app's `BoardRecord`: the navigation list entry plus the organization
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

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    /// Every visible board with its organization fields, in host order.
    pub fn list_board_records(&self) -> Result<Vec<BoardRecord>, super::EditError> {
        let (catalog, _): (BoardCatalog, _) = self.gql_as("GET", "/navigation/boards", None)?;
        Ok(catalog.boards)
    }

    pub fn board_record(&self, board: Uuid) -> Result<BoardRecord, super::EditError> {
        let (record, _): (BoardRecord, _) =
            self.gql_as("GET", &format!("/navigation/boards/{board}/record"), None)?;
        Ok(record)
    }

    pub fn rename_board(
        &self,
        board: Uuid,
        input: &RenameBoard,
    ) -> Result<BoardRecord, super::EditError> {
        self.board_action("PUT", board, "name", input)
    }

    pub fn change_board_state(
        &self,
        board: Uuid,
        input: &ChangeBoardState,
    ) -> Result<BoardRecord, super::EditError> {
        self.board_action("PUT", board, "state", input)
    }

    pub fn set_board_folder(
        &self,
        board: Uuid,
        input: &SetBoardFolder,
    ) -> Result<BoardRecord, super::EditError> {
        self.board_action("PUT", board, "folder", input)
    }

    pub fn move_board(
        &self,
        board: Uuid,
        input: &MoveBoard,
    ) -> Result<BoardRecord, super::EditError> {
        self.board_action("PUT", board, "workspace", input)
    }

    pub fn set_board_template(
        &self,
        board: Uuid,
        input: &SetBoardTemplate,
    ) -> Result<BoardRecord, super::EditError> {
        self.board_action("PUT", board, "template", input)
    }

    pub fn set_board_access(
        &self,
        board: Uuid,
        input: &SetBoardAccess,
    ) -> Result<BoardRecord, super::EditError> {
        self.board_action("PUT", board, "type", input)
    }

    pub fn copy_board_structure(
        &self,
        board: Uuid,
        input: &CopyBoardStructure,
    ) -> Result<BoardRecord, super::EditError> {
        self.board_action("POST", board, "duplicate", input)
    }

    /// Archived and deleted boards in one visible workspace, ready to restore.
    pub fn archived_boards(&self, workspace: Uuid) -> Result<Vec<BoardRecord>, super::EditError> {
        let (records, _): (Vec<BoardRecord>, _) = self.gql_as(
            "GET",
            &format!("/navigation/workspaces/{workspace}/archived-boards"),
            None,
        )?;
        Ok(records)
    }

    fn board_action<T: Serialize>(
        &self,
        method: &str,
        board: Uuid,
        action: &str,
        input: &T,
    ) -> Result<BoardRecord, super::EditError> {
        let path = format!("/navigation/boards/{board}/{action}");
        let body = serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?;
        let (record, _): (BoardRecord, _) = self.gql_as(method, &path, Some(body))?;
        Ok(record)
    }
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
