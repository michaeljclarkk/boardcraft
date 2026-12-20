use crate::*;

#[cfg(not(target_family = "wasm"))]
impl EditClient {
    pub fn read_status_labels(&self, board: Uuid, column: Uuid) -> Result<StatusLabels, EditError> {
        let (labels, _): (StatusLabels, _) =
            self.send_op(ops::status::read_status_labels(board, column)?)?;
        ops::status::checked_status_labels(labels, column)
    }

    /// Submit a partial patch once. Read configuration after an uncertain reply.
    pub fn save_status_label(
        &self,
        board: Uuid,
        column: Uuid,
        key: &str,
        edit: &StatusLabelEdit,
    ) -> Result<SavedStatusLabel, EditError> {
        let (saved, _) = self.send_op_with_decoder(
            ops::status::save_status_label(board, column, key, edit)?,
            crate::gql::decode_status_label_save,
        )?;
        saved.checked_choice(key, edit)
    }

    pub fn read_status(&self, board: Uuid) -> Result<StatusTable, EditError> {
        let (table, _): (StatusTable, _) = self.send_op(ops::status::read_status(board)?)?;
        ops::status::checked_status(table)
    }

    pub fn read_status_defaults(&self) -> Result<StatusDefaults, EditError> {
        let (defaults, _): (StatusDefaults, _) =
            self.send_op(ops::status::read_status_defaults()?)?;
        ops::status::checked_status_defaults(defaults)
    }

    pub fn save_status_defaults(
        &self,
        input: SaveStatusDefaults,
    ) -> Result<StatusDefaults, EditError> {
        let (saved, _): (StatusDefaults, _) =
            self.send_op(ops::status::save_status_defaults(&input)?)?;
        ops::status::checked_saved_status_defaults(&input, saved)
    }

    /// Submit once. An uncertain response needs an authorized read, never a replay.
    /// The returned value includes automatic effects accepted in the same transaction.
    pub fn set_status(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        revision: i64,
        value: Option<String>,
    ) -> Result<StatusCell, EditError> {
        self.set_status_edit(
            board,
            column,
            item,
            &StatusEdit {
                revision,
                value,
                operation_id: None,
            },
        )
    }

    /// A repeated operation can recover its accepted automation without running it again.
    pub fn set_status_edit(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: &StatusEdit,
    ) -> Result<StatusCell, EditError> {
        let (saved, _): (StatusCell, _) =
            self.send_op(ops::status::set_status(board, column, item, edit)?)?;
        ops::status::checked_status_cell(saved, item, edit)
    }
}
