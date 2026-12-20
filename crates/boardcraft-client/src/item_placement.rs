use crate::*;

#[cfg(not(target_family = "wasm"))]
impl EditClient {
    /// Save just the group field. Unlike toolbar append, this preserves position
    /// and creation order, and does not create a reorder receipt. Never retries.
    pub fn move_main_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        group: &str,
        expected_revision: i64,
    ) -> Result<SavedItem, EditError> {
        #[derive(Deserialize)]
        struct Saved {
            group_id: String,
            #[serde(flatten)]
            item: SavedItem,
        }
        let command = TableCommand::Move {
            id: item,
            group: group.into(),
            revision: expected_revision,
        };
        let (saved, _): (Saved, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/main-table/items/{item}/group"),
            Some(command.body()),
        )?;
        if saved.group_id.is_empty()
            || saved.item.id != item
            || saved.item.revision < expected_revision
            || saved.item.revision < 1
        {
            return Err(EditError::Transport);
        }
        Ok(saved.item)
    }

    /// Submit once; only a subsequent authorized read supplies accepted order.
    pub fn reorder_main_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        command: &ItemReorder,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Reorder {
                id: item,
                command: command.clone(),
            },
        )
    }
}
