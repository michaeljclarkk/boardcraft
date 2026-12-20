use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn extraction_availability(&self) -> Result<ExtractionAvailability, EditError> {
        self.send_op_value(ops::columns::extraction_availability()?)
    }

    pub fn run_column_extraction(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &ExtractionRequest,
    ) -> Result<ExtractionResult, ExtractionError> {
        let (result, _) = self.send_op_with_decoder(
            ops::columns::run_column_extraction(board, item, column, input)?,
            crate::gql::decode_extraction::<ExtractionResult>,
        )?;
        ops::columns::checked_extraction(result, input)
    }

    pub fn save_extracted_value(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &SaveExtractedValue,
    ) -> Result<TypedCell, ExtractionError> {
        let (cell, _) = self.send_op_with_decoder(
            ops::columns::save_extracted_value(board, item, column, input)?,
            crate::gql::decode_extraction::<TypedCell>,
        )?;
        ops::columns::checked_extracted_cell(input, item, column, cell)
    }

    pub fn time_tracking_history(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        offset: u32,
    ) -> Result<TrackedHistory, EditError> {
        let (history, _): (TrackedHistory, _) = self.send_op(
            ops::columns::time_tracking_history(board, item, column, offset)?,
        )?;
        ops::columns::checked_time_tracking_history(history)
    }

    pub fn change_time_session(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: &ChangeTimeSession,
    ) -> Result<TimeSessionOutcome, EditError> {
        let (outcome, _) = self.send_op_with_decoder(
            ops::columns::change_time_session(board, item, column, input)?,
            crate::gql::decode_time_session,
        )?;
        ops::columns::checked_time_session(outcome, item, column)
    }

    pub fn mirror_choices(
        &self,
        board: Uuid,
        connection_column: Uuid,
    ) -> Result<Vec<MirrorBoardChoice>, EditError> {
        let (choices, _) = self.send_op(ops::columns::mirror_choices(board, connection_column)?)?;
        checked_mirror_choices(choices)
    }
    pub fn read_columns(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) = self.send_op(ops::columns::read_columns(board)?)?;
        table.checked()
    }
    pub fn read_column_structure(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) =
            self.send_op(ops::columns::column_structure(board, false)?)?;
        table.checked_structure()
    }
    pub fn read_selection_columns(&self, board: Uuid) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) =
            self.send_op(ops::columns::column_structure(board, true)?)?;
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
        let (table, _) = self.send_op_with_decoder(
            ops::columns::create_column(board, input)?,
            crate::gql::decode_column_save::<ColumnTable>,
        )?;
        ops::columns::checked_created_column(table, input).map_err(ColumnSaveError::from)
    }
    /// Replace a Dropdown column's options at the accepted revisions.
    pub fn save_dropdown_options(
        &self,
        board: Uuid,
        column: Uuid,
        input: &SaveDropdownOptions,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) =
            self.send_op(ops::columns::save_dropdown_options(board, column, input)?)?;
        ops::columns::checked_dropdown_options(table, column)
    }
    /// Run a button column's automations for one item with a stable click identity.
    pub fn run_button(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        click_id: Uuid,
    ) -> Result<ButtonOutcome, EditError> {
        let (outcome, _): (ButtonOutcome, _) =
            self.send_op(ops::columns::run_button(board, column, item, click_id)?)?;
        Ok(outcome)
    }
    /// Reorder the whole visible column list at the accepted board revision.
    pub fn reorder_columns(
        &self,
        board: Uuid,
        input: &ReorderColumns,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) =
            self.send_op(ops::columns::reorder_columns(board, input)?)?;
        ops::columns::checked_reordered_columns(table, input)
    }
    /// Hide or restore one column; its values stay in place for recovery.
    pub fn set_column_state(
        &self,
        board: Uuid,
        column: Uuid,
        input: &SetColumnState,
    ) -> Result<ColumnTable, EditError> {
        let (table, _): (ColumnTable, _) =
            self.send_op(ops::columns::set_column_state(board, column, input)?)?;
        ops::columns::checked_column_state(table, column, input)
    }
    /// The accepted value includes automatic effects; uncertain replies require a read.
    pub fn save_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: &CellEdit,
    ) -> Result<TypedCell, EditError> {
        let (cell, _): (TypedCell, _) =
            self.send_op(ops::columns::save_cell(board, column, item, edit)?)?;
        ops::columns::checked_saved_cell(cell, column, item, edit)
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
