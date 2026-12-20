use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn connection_preview(
        &self,
        board: Uuid,
        item: Uuid,
    ) -> Result<ConnectionPreview, EditError> {
        let (preview, _): (ConnectionPreview, _) =
            self.send_op(ops::connections::preview(board, item)?)?;
        preview.checked(board, item)
    }
    pub fn connection_boards(
        &self,
        board: Uuid,
        search: &str,
        offset: u32,
    ) -> Result<ConnectionBoardPage, EditError> {
        let (page, _): (ConnectionBoardPage, _) =
            self.send_op(ops::connections::boards(board, search, offset)?)?;
        page.checked()
    }
    pub fn connection_items(
        &self,
        board: Uuid,
        column: Uuid,
        target_board: Uuid,
        search: &str,
        offset: u32,
    ) -> Result<ConnectionItemPage, EditError> {
        let (page, _): (ConnectionItemPage, _) = self.send_op(ops::connections::items(
            board,
            column,
            target_board,
            search,
            offset,
        )?)?;
        page.checked(target_board, offset)
    }
    pub fn connection_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
    ) -> Result<ConnectionCell, EditError> {
        let (cell, _): (ConnectionCell, _) =
            self.send_op(ops::connections::cell(board, column, item)?)?;
        cell.checked()
    }
    pub fn save_connections(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: &SaveBoardConnections,
    ) -> Result<ConnectionCell, EditError> {
        let (cell, _): (ConnectionCell, _) =
            self.send_op(ops::connections::save(board, column, item, input)?)?;
        ops::connections::checked_saved_cell(cell, input)
    }
}
