use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    /// Every visible board with its organization fields, in host order.
    pub fn list_board_records(&self) -> Result<Vec<BoardRecord>, super::EditError> {
        let (catalog, _): (BoardCatalog, _) = self.send_op(ops::workspace::list_boards()?)?;
        Ok(catalog.boards)
    }

    pub fn board_record(&self, board: Uuid) -> Result<BoardRecord, super::EditError> {
        self.send_op_value(ops::workspace::board_record(board)?)
    }

    pub fn rename_board(
        &self,
        board: Uuid,
        input: &RenameBoard,
    ) -> Result<BoardRecord, super::EditError> {
        self.send_op_value(ops::workspace::rename_board(board, input)?)
    }

    pub fn change_board_state(
        &self,
        board: Uuid,
        input: &ChangeBoardState,
    ) -> Result<BoardRecord, super::EditError> {
        self.send_op_value(ops::workspace::change_board_state(board, input)?)
    }

    pub fn set_board_folder(
        &self,
        board: Uuid,
        input: &SetBoardFolder,
    ) -> Result<BoardRecord, super::EditError> {
        self.send_op_value(ops::workspace::set_board_folder(board, input)?)
    }

    pub fn move_board(
        &self,
        board: Uuid,
        input: &MoveBoard,
    ) -> Result<BoardRecord, super::EditError> {
        self.send_op_value(ops::workspace::move_board(board, input)?)
    }

    pub fn set_board_template(
        &self,
        board: Uuid,
        input: &SetBoardTemplate,
    ) -> Result<BoardRecord, super::EditError> {
        self.send_op_value(ops::workspace::set_board_template(board, input)?)
    }

    pub fn set_board_access(
        &self,
        board: Uuid,
        input: &SetBoardAccess,
    ) -> Result<BoardRecord, super::EditError> {
        self.send_op_value(ops::workspace::set_board_access(board, input)?)
    }

    pub fn copy_board_structure(
        &self,
        board: Uuid,
        input: &CopyBoardStructure,
    ) -> Result<BoardRecord, super::EditError> {
        self.send_op_value(ops::workspace::copy_board_structure(board, input)?)
    }

    /// Archived and deleted boards in one visible workspace, ready to restore.
    pub fn archived_boards(&self, workspace: Uuid) -> Result<Vec<BoardRecord>, super::EditError> {
        self.send_op_value(ops::workspace::archived_boards(workspace)?)
    }
}
