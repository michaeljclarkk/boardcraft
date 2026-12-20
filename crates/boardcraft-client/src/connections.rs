use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn connection_preview(
        &self,
        board: Uuid,
        item: Uuid,
    ) -> Result<ConnectionPreview, EditError> {
        let (preview, _): (ConnectionPreview, _) = self.gql_as(
            "GET",
            &format!("/navigation/connections/{board}/preview/{item}"),
            None,
        )?;
        preview.checked(board, item)
    }
    pub fn connection_boards(
        &self,
        board: Uuid,
        search: &str,
        offset: u32,
    ) -> Result<ConnectionBoardPage, EditError> {
        let (page, _): (ConnectionBoardPage, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/connections/{board}/boards?search={}&offset={offset}",
                crate::encode_query(search)
            ),
            None,
        )?;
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
        let (page, _): (ConnectionItemPage, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/connections/{board}/{column}/items?target_board={target_board}&search={}&offset={offset}",
                crate::encode_query(search)
            ),
            None,
        )?;
        page.checked(target_board, offset)
    }
    pub fn connection_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
    ) -> Result<ConnectionCell, EditError> {
        let (cell, _): (ConnectionCell, _) = self.gql_as(
            "GET",
            &format!("/navigation/connections/{board}/{column}/{item}"),
            None,
        )?;
        cell.checked()
    }
    pub fn save_connections(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: &SaveBoardConnections,
    ) -> Result<ConnectionCell, EditError> {
        let (cell, _): (ConnectionCell, _) = self.gql_as(
            "PUT",
            &format!("/navigation/connections/{board}/{column}/{item}"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let cell = cell.checked()?;
        if cell.item_revision < input.item_revision || cell.column_revision != input.column_revision
        {
            return Err(EditError::Transport);
        }
        Ok(cell)
    }
}
