use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn undo_board_log(&self, board: Uuid, id: Uuid) -> Result<(), super::EditError> {
        let _: (bool, _) = self.gql_as(
            "POST",
            &format!("/navigation/board-log/{board}/{id}/undo"),
            None,
        )?;
        Ok(())
    }
    pub fn board_log(
        &self,
        board: Uuid,
        query: &BoardLogQuery,
    ) -> Result<BoardLogPage, super::EditError> {
        self.gql_as("GET", &query.path(board, false), None)
            .map(|(page, _)| page)
    }
    pub fn export_board_log(
        &self,
        board: Uuid,
        query: &BoardLogQuery,
    ) -> Result<Vec<u8>, super::EditError> {
        self.gql_as("GET", &query.path(board, true), None)
            .map(|(bytes, _)| bytes)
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
        let (page, _): (CapturedActivityPage, _) = self.gql_as(
            "GET",
            &captured_activity_path(board, item, offset, search),
            None,
        )?;
        page.checked(board, item, offset, search)
    }
    /// Fetch this item's changes using the current session, newest first.
    pub fn item_activity(
        &self,
        board: Uuid,
        item: Uuid,
    ) -> Result<Vec<ActivityEntry>, super::EditError> {
        let (entries, _): (Vec<ActivityEntry>, _) =
            self.gql_as("GET", &format!("/navigation/activity/{board}/{item}"), None)?;
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board || entry.item_id != item)
        {
            return Err(super::EditError::HostFault);
        }
        Ok(entries)
    }

    /// Fetch board-wide changes using the current session, newest first.
    pub fn board_activity(
        &self,
        board: Uuid,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<ActivityEntry>, super::EditError> {
        let (entries, _): (Vec<ActivityEntry>, _) = self.gql_as(
            "GET",
            &format!("/navigation/activity/{board}?offset={offset}&limit={limit}"),
            None,
        )?;
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board || entry.item_id.is_nil())
        {
            return Err(super::EditError::HostFault);
        }
        Ok(entries)
    }
}
