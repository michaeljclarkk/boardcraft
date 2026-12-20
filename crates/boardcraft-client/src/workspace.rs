use crate::*;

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
