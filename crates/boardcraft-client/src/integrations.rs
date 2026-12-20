use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    /// The board's saved integrations, newest first (Owner only).
    pub fn integrations(&self, board: Uuid) -> Result<Vec<BoardIntegration>, super::EditError> {
        let (entries, _): (Vec<BoardIntegration>, _) =
            self.send_op(ops::workspace::list_integrations(board)?)?;
        ops::workspace::checked_integrations(entries, board)
    }

    /// Create or update one integration at the accepted revision.
    pub fn save_integration(
        &self,
        board: Uuid,
        input: &SaveBoardIntegration,
    ) -> Result<BoardIntegration, super::EditError> {
        let (entry, _): (BoardIntegration, _) =
            self.send_op(ops::workspace::save_integration(board, input)?)?;
        ops::workspace::checked_integration(entry, board)
    }
}
