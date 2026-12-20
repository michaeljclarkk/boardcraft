use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn undo_board_log(&self, board: Uuid, id: Uuid) -> Result<(), super::EditError> {
        let _: (bool, _) = self.send_op(ops::activity::undo_board_log(board, id)?)?;
        Ok(())
    }
    pub fn board_log(
        &self,
        board: Uuid,
        query: &BoardLogQuery,
    ) -> Result<BoardLogPage, super::EditError> {
        self.send_op_value(ops::activity::board_log(board, query)?)
    }
    pub fn export_board_log(
        &self,
        board: Uuid,
        query: &BoardLogQuery,
    ) -> Result<Vec<u8>, super::EditError> {
        self.send_op_value(ops::activity::export_board_log(board, query)?)
    }
}
#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn captured_item_activity(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
        search: &str,
    ) -> Result<CapturedActivityPage, super::EditError> {
        let (page, _): (CapturedActivityPage, _) = self.send_op(
            ops::activity::captured_item_activity(board, item, offset, search)?,
        )?;
        page.checked(board, item, offset, search)
    }
    /// Fetch this item's changes using the current session, newest first.
    pub fn item_activity(
        &self,
        board: Uuid,
        item: Uuid,
    ) -> Result<Vec<ActivityEntry>, super::EditError> {
        let entries: Vec<ActivityEntry> =
            self.send_op_value(ops::activity::item_activity(board, item)?)?;
        ops::activity::checked_item_activity(entries, board, item)
    }

    /// Fetch board-wide changes using the current session, newest first.
    pub fn board_activity(
        &self,
        board: Uuid,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<ActivityEntry>, super::EditError> {
        let entries: Vec<ActivityEntry> =
            self.send_op_value(ops::activity::board_activity(board, offset, limit)?)?;
        ops::activity::checked_board_activity(entries, board)
    }
}
