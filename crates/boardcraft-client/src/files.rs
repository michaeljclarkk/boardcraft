use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn upload_item_file(
        &self,
        board: Uuid,
        item: Uuid,
        input: &UploadItemFile,
    ) -> Result<FileEntry, EditError> {
        input.validate()?;
        let entry: FileEntry = crate::decode(
            self.authorize(
                self.http
                    .post(format!("{}{}", self.origin(), input.path(board, item))),
            )
            .header("Content-Type", "application/octet-stream")
            .send(input.content.as_slice()),
        )?;
        let entry = entry.checked()?;
        if entry.id != input.id
            || entry.size != input.content.len() as u64
            || entry.post_id.is_some()
        {
            return Err(EditError::Transport);
        }
        Ok(entry)
    }
    pub fn read_item_files(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<FilePage, EditError> {
        let (page, _): (FilePage, _) = self.gql_as(
            "GET",
            &format!("/navigation/item-files/{board}/{item}?offset={offset}"),
            None,
        )?;
        page.checked_item(board, item, offset)
    }
    pub fn remove_item_file(
        &self,
        board: Uuid,
        item: Uuid,
        file: Uuid,
        item_revision: i64,
    ) -> Result<(), EditError> {
        let (accepted, _): (bool, _) = self.gql_as(
            "DELETE",
            &format!("/navigation/item-files/{board}/{item}/{file}"),
            Some(serde_json::json!({"item_revision":item_revision})),
        )?;
        if accepted {
            Ok(())
        } else {
            Err(EditError::Transport)
        }
    }
    pub fn read_item_file(
        &self,
        board: Uuid,
        item: Uuid,
        file: Uuid,
    ) -> Result<Vec<u8>, EditError> {
        self.read_file_path(&format!("/navigation/item-files/{board}/{item}/{file}"))
    }
    pub fn read_files(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<FilePage, EditError> {
        let (page, _): (FilePage, _) = self.gql_as(
            "GET",
            &format!("/navigation/files/{board}/{column}/{item}?offset={offset}"),
            None,
        )?;
        page.checked(board, column, item, offset)
    }
    pub fn upload_file(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: &UploadColumnFile,
    ) -> Result<FileEntry, EditError> {
        input.validate()?;
        let entry: FileEntry = crate::decode(
            self.authorize(self.http.post(format!(
                "{}{}",
                self.origin(),
                input.path(board, column, item)
            )))
            .header("Content-Type", "application/octet-stream")
            .send(input.content.as_slice()),
        )?;
        let entry = entry.checked()?;
        if entry.id != input.id || entry.size != input.content.len() as u64 {
            return Err(EditError::Transport);
        }
        Ok(entry)
    }
    pub fn remove_file(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        file: Uuid,
        input: &RemoveColumnFile,
    ) -> Result<(), EditError> {
        let (accepted, _): (bool, _) = self.gql_as(
            "DELETE",
            &format!("/navigation/files/{board}/{column}/{item}/{file}"),
            Some(serde_json::to_value(input).map_err(|_| EditError::InvalidDraft)?),
        )?;
        if accepted {
            Ok(())
        } else {
            Err(EditError::Transport)
        }
    }
    pub fn read_file(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        file: Uuid,
    ) -> Result<Vec<u8>, EditError> {
        self.read_file_path(&format!("/navigation/files/{board}/{column}/{item}/{file}"))
    }
    fn read_file_path(&self, path: &str) -> Result<Vec<u8>, EditError> {
        let mut response = self
            .authorize(self.http.get(format!("{}{path}", self.origin())))
            .call()
            .map_err(crate::request_error)?;
        if response.status().as_u16() != 200
            || response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok())
                != Some("application/octet-stream")
        {
            return Err(EditError::Transport);
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAXIMUM_STORED_FILE_BYTES)
            .read_to_vec()
            .map_err(|_| EditError::Transport)?;
        Ok(bytes)
    }
}
