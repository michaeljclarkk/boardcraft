use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn extraction_availability(&self) -> Result<ExtractionAvailability, EditError> {
        let (availability, _) =
            self.gql_as("GET", "/navigation/columns/extraction-availability", None)?;
        Ok(availability)
    }

    pub fn run_column_extraction(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &ExtractionRequest,
    ) -> Result<ExtractionResult, ExtractionError> {
        let (result, _) = self.gql_with_decoder(
            "POST",
            &format!("/navigation/columns/{board}/{column}/{item}/run-extraction"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_extraction::<ExtractionResult>,
        )?;
        result.checked(input)
    }

    pub fn save_extracted_value(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &SaveExtractedValue,
    ) -> Result<TypedCell, ExtractionError> {
        let (cell, _) = self.gql_with_decoder(
            "PUT",
            &format!("/navigation/columns/{board}/{column}/{item}/extracted-value"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_extraction::<TypedCell>,
        )?;
        input.checked_cell(item, column, cell)
    }

    pub fn time_tracking_history(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        offset: u32,
    ) -> Result<TrackedHistory, EditError> {
        let (history, _): (TrackedHistory, _) = self.gql_as(
            "GET",
            &format!("/navigation/columns/{board}/{column}/{item}/time-sessions?offset={offset}"),
            None,
        )?;
        history.checked()
    }

    pub fn change_time_session(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &ChangeTimeSession,
    ) -> Result<TimeSessionOutcome, EditError> {
        let (outcome, _) = self.gql_with_decoder(
            "POST",
            &format!("/navigation/columns/{board}/{column}/{item}/time-sessions"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_time_session,
        )?;
        outcome.checked(item, column)
    }

    pub fn mirror_choices(
        &self,
        board: Uuid,
        connection_column: Uuid,
    ) -> Result<Vec<MirrorBoardChoice>, EditError> {
        let (choices, _) = self.gql_as(
            "GET",
            &format!("/navigation/columns/{board}/{connection_column}/mirror-choices"),
            None,
        )?;
        checked_mirror_choices(choices)
    }
    pub fn read_columns(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) =
            self.gql_as("GET", &format!("/navigation/columns/{board}"), None)?;
        table.checked()
    }
    pub fn read_column_structure(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        self.column_structure(board, "")
    }
    pub fn read_selection_columns(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        self.column_structure(board, "/selection")
    }
    fn column_structure(&self, board: Uuid, suffix: &str) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.gql_as(
            "GET",
            &format!("/navigation/columns/{board}/structure{suffix}"),
            None,
        )?;
        table.checked_structure()
    }
    /// Submit once. The returned snapshot includes the accepted column identity.
    pub fn create_column(
        &self,
        board: Uuid,
        input: &CreateColumn,
    ) -> Result<ColumnTable, EditError> {
        self.save_column(board, input).map_err(EditError::from)
    }
    pub fn save_column(
        &self,
        board: Uuid,
        input: &CreateColumn,
    ) -> Result<ColumnTable, ColumnSaveError> {
        let (table, _) = self.gql_with_decoder(
            "POST",
            &format!("/navigation/columns/{board}"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
            crate::gql::decode_column_save::<ColumnTable>,
        )?;
        let table = table.checked()?;
        if !table.columns.iter().any(|column| column.id == input.id) {
            return Err(EditError::Transport.into());
        }
        Ok(table)
    }
    /// Replace a Dropdown column's options at the accepted revisions.
    pub fn save_dropdown_options(
        &self,
        board: Uuid,
        column: Uuid,
        input: &SaveDropdownOptions,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.gql_as(
            "PUT",
            &format!("/navigation/columns/{board}/{column}/options"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let table = table.checked()?;
        if !table.columns.iter().any(|entry| entry.id == column) {
            return Err(EditError::Transport);
        }
        Ok(table)
    }
    /// Run a button column's automations for one item with a stable click identity.
    pub fn run_button(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        click_id: Uuid,
    ) -> Result<ButtonOutcome, EditError> {
        let (outcome, _): (ButtonOutcome, _) = self.gql_as(
            "POST",
            &format!("/navigation/columns/{board}/{column}/{item}/run"),
            Some(serde_json::json!({"click_id": click_id})),
        )?;
        Ok(outcome)
    }
    /// Reorder the whole visible column list at the accepted board revision.
    pub fn reorder_columns(
        &self,
        board: Uuid,
        input: &ReorderColumns,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.gql_as(
            "POST",
            &format!("/navigation/columns/{board}/order"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let table = table.checked()?;
        let expected = &table
            .columns
            .iter()
            .map(|column| column.id)
            .collect::<Vec<_>>();
        if expected.as_slice() != input.column_ids.as_slice() {
            return Err(EditError::Transport);
        }
        Ok(table)
    }
    /// Hide or restore one column; its values stay in place for recovery.
    pub fn set_column_state(
        &self,
        board: Uuid,
        column: Uuid,
        input: &SetColumnState,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.gql_as(
            "POST",
            &format!("/navigation/columns/{board}/{column}/state"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let table = table.checked()?;
        let present = table.columns.iter().any(|entry| entry.id == column);
        let hidden = table.hidden_columns.iter().any(|entry| entry.id == column);
        let valid = match input.state {
            ColumnState::Active => present && !hidden,
            ColumnState::Hidden => !present && hidden,
            ColumnState::Deleted => !present && !hidden,
        };
        if !valid {
            return Err(EditError::Transport);
        }
        Ok(table)
    }
    /// The accepted value includes automatic effects; uncertain replies require a read.
    pub fn save_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: &CellEdit,
    ) -> Result<TypedCell, EditError> {
        let (cell, _): (TypedCell, _) = self.gql_as(
            "PUT",
            &format!("/navigation/columns/{board}/{column}/{item}"),
            Some(serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let cell = cell.checked()?;
        if cell.column_id != column
            || cell.item_id != item
            || cell.revision < 1
            || cell.revision < edit.revision
            || cell.value.kind() != edit.value.kind()
        {
            return Err(EditError::Transport);
        }
        Ok(cell)
    }
}

#[cfg(not(target_family = "wasm"))]
#[cfg(test)]
pub(crate) fn read_validation_error(body: &mut ureq::Body) -> EditError {
    let body = body
        .with_config()
        .limit(128)
        .read_to_string()
        .unwrap_or_default();
    EditError::from_validation_body(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn native_validation_read_accepts_exact_limit_and_rejects_an_extra_byte() {
        for (code, expected) in [
            ("number_inexact", EditError::NumberInexact),
            ("date_clock", EditError::DateClock),
            ("date_range", EditError::DateRange),
            ("email_format", EditError::EmailFormat),
            ("phone_format", EditError::PhoneFormat),
            ("phone_country", EditError::PhoneCountry),
            ("hour_format", EditError::HourFormat),
            ("text_limit", EditError::TextLimit),
            ("link_format", EditError::LinkFormat),
            ("tags_format", EditError::TagsFormat),
            (
                "preserve_connection_text",
                EditError::ConnectionTextConfirmation,
            ),
        ] {
            let frame = format!(r#"{{"code":"{code}"}}"#);
            let exact = format!("{frame}{}", " ".repeat(128 - frame.len()));
            assert_eq!(
                read_validation_error(&mut ureq::Body::builder().data(exact.clone())),
                expected
            );
            assert_eq!(
                read_validation_error(&mut ureq::Body::builder().data(format!("{exact} "))),
                EditError::InvalidDraft
            );
        }
    }
}
