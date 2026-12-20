use crate::*;

/// Encode the source multipart contract once for native and browser transports.
pub fn form_submission_multipart(
    input: &SubmitBoardForm,
    uploads: &[BoardFormUpload],
) -> Result<(String, Vec<u8>), crate::EditError> {
    let referenced: std::collections::HashSet<_> = input
        .answers
        .iter()
        .flat_map(|answer| answer.attachment_ids.iter().flatten().copied())
        .collect();
    let files: Vec<_> = uploads
        .iter()
        .filter(|upload| referenced.contains(&upload.id))
        .collect();
    let mut ids = std::collections::HashSet::new();
    let mut total = 0usize;
    for file in &files {
        total = total
            .checked_add(file.content.len())
            .ok_or(crate::EditError::InvalidDraft)?;
        if file.id.is_nil()
            || !ids.insert(file.id)
            || file.name.trim().is_empty()
            || file.name.contains(['\r', '\n', '\0'])
            || file.content.is_empty()
            || file.content.len() as u64 > crate::MAXIMUM_FILE_BYTES
        {
            return Err(crate::EditError::InvalidDraft);
        }
    }
    if files.len() > MAXIMUM_FORM_FILES || total > MAXIMUM_FORM_UPLOAD_BYTES {
        return Err(crate::EditError::InvalidDraft);
    }
    let mut candidate = 0u64;
    let boundary = loop {
        let boundary = format!("boardcraft-form-{}-{candidate:x}", input.submission_id);
        let delimiter = format!("\r\n--{boundary}");
        if !files.iter().any(|file| {
            file.content
                .windows(delimiter.len())
                .any(|part| part == delimiter.as_bytes())
        }) {
            break boundary;
        }
        candidate = candidate
            .checked_add(1)
            .ok_or(crate::EditError::InvalidDraft)?;
    };
    let mut bytes = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"input\"\r\nContent-Type: application/json\r\n\r\n").into_bytes();
    serde_json::to_writer(&mut bytes, input).map_err(|_| crate::EditError::InvalidDraft)?;
    for file in files {
        let name = file.name.replace('\\', "\\\\").replace('"', "\\\"");
        bytes.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n", file.id).as_bytes());
        bytes.extend_from_slice(&file.content);
    }
    bytes.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok((format!("multipart/form-data; boundary={boundary}"), bytes))
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn read_view_catalog(&self, board: Uuid) -> Result<ViewCatalog, crate::EditError> {
        let (catalog, _): (ViewCatalog, _) = self.send_op(ops::views::read_view_catalog(board)?)?;
        catalog.checked(board)
    }
    pub fn save_board_view(
        &self,
        board: Uuid,
        input: &SaveBoardView,
    ) -> Result<SavedView, crate::EditError> {
        let (saved, _): (SavedView, _) =
            self.send_op(ops::views::save_board_view(board, input)?)?;
        ops::views::checked_saved_board_view(saved, board, input)
    }
    pub fn duplicate_board_view(
        &self,
        board: Uuid,
        view: Uuid,
        input: &DuplicateView,
    ) -> Result<SavedView, crate::EditError> {
        let (saved, _): (SavedView, _) =
            self.send_op(ops::views::duplicate_board_view(board, view, input)?)?;
        ops::views::checked_duplicate_board_view(saved, board, view, input)
    }
    pub fn delete_board_view(
        &self,
        board: Uuid,
        view: Uuid,
        input: &DeleteView,
    ) -> Result<bool, crate::EditError> {
        let (removed, _): (bool, _) =
            self.send_op(ops::views::delete_board_view(board, view, input)?)?;
        Ok(removed)
    }
    pub fn select_board_view(
        &self,
        board: Uuid,
        view: Uuid,
    ) -> Result<ViewCatalog, crate::EditError> {
        let (catalog, _): (ViewCatalog, _) =
            self.send_op(ops::views::select_board_view(board, view)?)?;
        ops::views::checked_selected_board_view(catalog, board, view)
    }
    pub fn reorder_board_views(
        &self,
        board: Uuid,
        input: &ReorderViews,
    ) -> Result<ViewCatalog, crate::EditError> {
        let (catalog, _): (ViewCatalog, _) =
            self.send_op(ops::views::reorder_board_views(board, input)?)?;
        ops::views::checked_reordered_board_views(catalog, board, input)
    }
    pub fn save_board_form(
        &self,
        board: Uuid,
        input: &SaveVisualView,
    ) -> Result<SavedView, BoardFormError> {
        let (saved, _): (SavedView, _) = self.send_op_with_decoder(
            ops::views::save_board_form(board, input)?,
            crate::gql::decode_board_form,
        )?;
        ops::views::checked_saved_board_form(saved, input).map_err(BoardFormError::from)
    }

    pub fn submit_board_form(
        &self,
        board: Uuid,
        view: Uuid,
        input: &SubmitBoardForm,
        uploads: &[BoardFormUpload],
    ) -> Result<BoardFormResult, BoardFormError> {
        ops::views::validate_submit_board_form(input)?;
        let path = ops::views::submit_board_form_path(board, view);
        let result = if uploads.is_empty() {
            let (result, _): (BoardFormResult, _) = self.send_op_with_decoder(
                ops::views::submit_board_form(board, view, input)?,
                crate::gql::decode_board_form,
            )?;
            result
        } else {
            let (content_type, bytes) = form_submission_multipart(input, uploads)?;
            let request = self
                .http
                .post(format!("{}{path}", self.origin()))
                .config()
                .http_status_as_error(false)
                .build();
            let mut response = self
                .authorize(request)
                .header("Content-Type", content_type)
                .send(bytes.as_slice())
                .map_err(|_| crate::EditError::Transport)?;
            let status = response.status().as_u16();
            if status != 200 {
                let body = response
                    .body_mut()
                    .with_config()
                    .limit(4096)
                    .read_to_vec()
                    .unwrap_or_default();
                return Err(BoardFormError::from_http(status, &body));
            }
            let bytes = response
                .body_mut()
                .with_config()
                .limit(64 * 1024)
                .read_to_vec()
                .map_err(|_| crate::EditError::Transport)?;
            serde_json::from_slice(&bytes).map_err(|_| crate::EditError::Transport)?
        };
        ops::views::checked_submitted_board_form(result, board, view, input)
    }
    pub fn read_view_facets(
        &self,
        board: Uuid,
        query: &ViewFacetsQuery,
    ) -> Result<ViewFacets, super::EditError> {
        self.send_op_value(ops::views::read_view_facets(board, query)?)
    }

    pub fn read_view_principals(
        &self,
        board: Uuid,
        retained: &[String],
    ) -> Result<Vec<ViewPrincipal>, super::EditError> {
        self.send_op_value(ops::views::read_view_principals(board, retained)?)
    }

    pub fn read_map_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: &MapQuery,
    ) -> Result<MapReport, super::EditError> {
        let (report, _): (MapReport, _) =
            self.send_op(ops::views::read_map_report(board, view, query)?)?;
        ops::views::checked_map_report(report, board, view)
    }

    pub fn save_map_view(
        &self,
        board: Uuid,
        input: &SaveMapView,
    ) -> Result<SavedView, super::EditError> {
        let (saved, _): (SavedView, _) = self.send_op(ops::views::save_map_view(board, input)?)?;
        ops::views::checked_saved_map_view(saved, input)
    }

    pub fn read_chart_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: &VisualQuery,
    ) -> Result<ChartReport, super::EditError> {
        let (report, _): (ChartReport, _) =
            self.send_op(ops::views::read_chart_report(board, view, query)?)?;
        ops::views::checked_chart_report(report, board, view)
    }

    pub fn read_visual_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: &VisualQuery,
    ) -> Result<VisualReport, super::EditError> {
        let (report, _): (VisualReport, _) =
            self.send_op(ops::views::read_visual_report(board, view, query)?)?;
        ops::views::checked_visual_report(report, board, view)
    }

    pub fn save_visual_view(
        &self,
        board: Uuid,
        input: &SaveVisualView,
    ) -> Result<SavedView, super::EditError> {
        let (saved, _): (SavedView, _) =
            self.send_op(ops::views::save_visual_view(board, input)?)?;
        ops::views::checked_saved_visual_view(saved, input)
    }

    pub fn create_kanban_item(
        &self,
        board: Uuid,
        view: Uuid,
        input: &CreateKanbanItem,
    ) -> Result<super::SavedItem, super::EditError> {
        let (saved, _): (super::SavedItem, _) =
            self.send_op(ops::views::create_kanban_item(board, view, input)?)?;
        ops::views::checked_created_kanban_item(saved, input)
    }
}

#[cfg(test)]
mod form_transport_tests {
    use super::*;
    #[test]
    fn multipart_keeps_binary_bytes_and_only_referenced_file_identities() {
        let file = Uuid::from_u128(501);
        let mut answer = FormAnswerInput::new("$files".into());
        answer.attachment_ids = Some(vec![file]);
        let input = SubmitBoardForm::new(2, Uuid::from_u128(502), vec![answer]);
        let upload = BoardFormUpload::new(file, "signature.png".into(), vec![0, 255, 13, 10, 0]);
        let (kind, body) = form_submission_multipart(
            &input,
            &[
                upload.clone(),
                BoardFormUpload::new(Uuid::from_u128(503), "unused".into(), vec![9]),
            ],
        )
        .unwrap();
        assert!(kind.starts_with("multipart/form-data; boundary="));
        let header = String::from_utf8_lossy(&body);
        assert!(header.contains(&format!("name=\"{file}\"; filename=\"signature.png\"")));
        assert!(header.contains("name=\"input\""));
        assert!(!header.contains("unused"));
        assert!(
            body.windows(upload.content.len())
                .any(|bytes| bytes == upload.content)
        );
        let collision = BoardFormUpload::new(
            file,
            "boundary.txt".into(),
            format!("\r\n--boardcraft-form-{}-0", input.submission_id).into_bytes(),
        );
        let (collision_type, _) = form_submission_multipart(&input, &[collision]).unwrap();
        assert!(collision_type.ends_with("-1"));
        assert!(
            collision_type
                .strip_prefix("multipart/form-data; boundary=")
                .unwrap()
                .len()
                <= 70
        );
        let mut unsafe_file = upload.clone();
        unsafe_file.name = "bad\r\nInjected: x".into();
        assert!(form_submission_multipart(&input, &[unsafe_file]).is_err());
        assert!(form_submission_multipart(&input, &[upload.clone(), upload]).is_err());
        let known = BoardFormError::from_http(
            409,
            br#"{"code":"CONFLICT","message":"Your response changed."}"#,
        );
        assert_eq!(known.message(), "Your response changed.");
        assert!(!known.uncertain());
        assert!(BoardFormError::from_http(500, b"partial").uncertain());
        assert!(BoardFormError::from_http(422, b"partial").uncertain());
        let call = crate::gql::translate(
            "POST",
            &format!("/navigation/boards/{file}/views/{file}/form-submissions"),
            Some(&serde_json::to_value(&input).unwrap()),
        )
        .unwrap();
        for (status, expected) in [
            (401, crate::EditError::SessionRejected),
            (403, crate::EditError::PermissionDenied),
        ] {
            let response = serde_json::json!({"errors":[{"message":"Reconnect","extensions":{"http":status,"code":"session_rejected"}}]});
            let error =
                crate::gql::decode_board_form::<BoardFormResult>(&call, &response).unwrap_err();
            assert_eq!(error.edit_error(), Some(expected));
            assert!(!error.uncertain());
        }
    }
}
