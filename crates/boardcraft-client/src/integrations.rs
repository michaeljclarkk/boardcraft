use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    /// The board's saved integrations, newest first (Owner only).
    pub fn integrations(&self, board: Uuid) -> Result<Vec<BoardIntegration>, super::EditError> {
        let (entries, _): (Vec<BoardIntegration>, _) = self.gql_as(
            "GET",
            &format!("/navigation/boards/{board}/integrations"),
            None,
        )?;
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board)
        {
            return Err(super::EditError::HostFault);
        }
        Ok(entries)
    }

    /// Create or update one integration at the accepted revision.
    pub fn save_integration(
        &self,
        board: Uuid,
        input: &SaveBoardIntegration,
    ) -> Result<BoardIntegration, super::EditError> {
        let body = serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?;
        let (entry, _): (BoardIntegration, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/integrations"),
            Some(body),
        )?;
        if entry.id.is_nil() || entry.board_id != board {
            return Err(super::EditError::HostFault);
        }
        Ok(entry)
    }
}
