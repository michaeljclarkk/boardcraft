use crate::*;

#[cfg(not(target_family = "wasm"))]
impl EditClient {
    /// One explicit selected-root command; recovery reads do not call this method.
    pub fn archive_main_table_selection(
        &self,
        board: Uuid,
        operation: Uuid,
        board_revision: i64,
        items: &[(Uuid, i64)],
    ) -> Result<(), EditError> {
        self.lifecycle_selection(board, operation, board_revision, items, false)
    }
    pub fn delete_main_table_selection(
        &self,
        board: Uuid,
        operation: Uuid,
        board_revision: i64,
        items: &[(Uuid, i64)],
    ) -> Result<(), EditError> {
        self.lifecycle_selection(board, operation, board_revision, items, true)
    }
    fn lifecycle_selection(
        &self,
        board: Uuid,
        operation: Uuid,
        board_revision: i64,
        items: &[(Uuid, i64)],
        trash: bool,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Selection {
                operation,
                board_revision,
                items: items.to_vec(),
                action: if trash {
                    SelectionAction::Delete
                } else {
                    SelectionAction::Archive
                },
            },
        )
    }
    pub fn read_main_table_archive(
        &self,
        board: Uuid,
        cursor: Option<(i64, i64)>,
    ) -> Result<ArchiveRead, EditError> {
        self.read_legacy_recovery(board, cursor, false)
    }
    pub fn read_main_table_trash(&self, board: Uuid) -> Result<ArchiveRead, EditError> {
        self.read_legacy_recovery(board, None, true)
    }
    pub fn read_recovery(
        &self,
        board: Uuid,
        request: RecoveryRequest,
    ) -> Result<ArchiveRead, EditError> {
        let (read, _): (ArchiveRead, _) = self.send_op(ops::archive::recovery(board, &request)?)?;
        read.checked_for(&request)
    }

    fn read_legacy_recovery(
        &self,
        board: Uuid,
        cursor: Option<(i64, i64)>,
        trash: bool,
    ) -> Result<ArchiveRead, EditError> {
        let kind = if trash { "trash" } else { "archive" };
        let mut path = format!("/navigation/boards/{board}/main-table/{kind}");
        if let Some((revision, offset)) = cursor {
            path += &format!("/groups/{revision}/{offset}");
        }
        let (read, _): (ArchiveRead, _) = self.gql_as("GET", &path, None)?;
        read.checked(trash, cursor)
    }

    /// One explicit command. A lost acknowledgment is not permission to replay.
    pub fn archive_main_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        operation: Uuid,
        board_revision: i64,
        item_revision: i64,
        restore: bool,
    ) -> Result<(), EditError> {
        self.lifecycle_item(
            board,
            item,
            operation,
            board_revision,
            item_revision,
            if restore { "restore" } else { "archive" },
        )
    }
    pub fn restore_main_table_deleted_item(
        &self,
        board: Uuid,
        item: Uuid,
        operation: Uuid,
        board_revision: i64,
        item_revision: i64,
    ) -> Result<(), EditError> {
        self.lifecycle_item(
            board,
            item,
            operation,
            board_revision,
            item_revision,
            "restore-deleted",
        )
    }
    fn lifecycle_item(
        &self,
        board: Uuid,
        item: Uuid,
        operation: Uuid,
        board_revision: i64,
        item_revision: i64,
        action: &str,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Root {
                id: item,
                operation,
                board_revision,
                revision: item_revision,
                action: match action {
                    "archive" => RootAction::Archive,
                    "restore-deleted" => RootAction::RestoreDeleted,
                    _ => RootAction::Restore,
                },
            },
        )
    }

    /// Undo and recovery Restore share this board-baselined group operation.
    pub fn archive_main_table_group(
        &self,
        board: Uuid,
        group: &str,
        board_revision: i64,
        restore: bool,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Group {
                id: group.into(),
                board_revision,
                restore,
                delete: false,
                move_items_to_group_id: None,
            },
        )
    }
}
