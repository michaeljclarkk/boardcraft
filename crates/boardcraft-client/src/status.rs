use crate::*;

#[cfg(not(target_family = "wasm"))]
impl EditClient {
    pub fn read_status_labels(&self, board: Uuid, column: Uuid) -> Result<StatusLabels, EditError> {
        let (labels, _): (StatusLabels, _) = self.gql_as(
            "GET",
            &format!("/navigation/status/{board}/{column}/labels"),
            None,
        )?;
        if labels.column_id != column {
            return Err(EditError::Transport);
        }
        Ok(labels)
    }

    /// Submit a partial patch once. Read configuration after an uncertain reply.
    pub fn save_status_label(
        &self,
        board: Uuid,
        column: Uuid,
        key: &str,
        edit: &StatusLabelEdit,
    ) -> Result<SavedStatusLabel, EditError> {
        // Product-generated keys contain only path-safe ASCII.
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(EditError::InvalidDraft);
        }
        let (saved, _) = self.gql_with_decoder(
            "PUT",
            &format!("/navigation/status/{board}/{column}/labels/{key}"),
            Some(serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_status_label_save,
        )?;
        saved.checked_choice(key, edit)
    }

    pub fn read_status(&self, board: Uuid) -> Result<StatusTable, EditError> {
        let (table, _): (StatusTable, _) =
            self.gql_as("GET", &format!("/navigation/status/{board}"), None)?;
        if table.cells.iter().any(|cell| cell.revision < 1) {
            return Err(EditError::Transport);
        }
        Ok(table)
    }

    pub fn read_status_defaults(&self) -> Result<StatusDefaults, EditError> {
        let (defaults, _): (StatusDefaults, _) =
            self.gql_as("GET", "/navigation/status-defaults", None)?;
        checked_status_defaults(defaults)
    }

    pub fn save_status_defaults(
        &self,
        input: SaveStatusDefaults,
    ) -> Result<StatusDefaults, EditError> {
        let (saved, _): (StatusDefaults, _) = self.gql_as(
            "PUT",
            "/navigation/status-defaults",
            Some(serde_json::to_value(&input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        input.checked(&checked_status_defaults(saved)?)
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
        let (saved, _): (StatusCell, _) = self.gql_as(
            "PUT",
            &format!("/navigation/status/{board}/{column}/{item}"),
            Some(serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?),
        )?;
        if saved.item_id != item || saved.revision < 1 || saved.revision < edit.revision {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }
}
