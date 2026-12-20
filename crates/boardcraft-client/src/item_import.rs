use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn monday_account_details(
        &self,
        run_id: String,
        team: bool,
        search: String,
        offset: i32,
    ) -> Result<AccountImportDetails, ItemImportError> {
        self.gql_with_decoder(
            "POST",
            "/navigation/monday-account/details",
            Some(serde_json::json!({"runId":run_id,"team":team,"search":search,"offset":offset})),
            crate::gql::decode_item_import,
        )
        .map(|(v, _)| v)
    }
    pub fn monday_account_file(
        &self,
        run_id: String,
        path: String,
    ) -> Result<String, ItemImportError> {
        self.gql_with_decoder(
            "POST",
            "/navigation/monday-account/file",
            Some(serde_json::json!({"runId":run_id,"path":path})),
            crate::gql::decode_item_import,
        )
        .map(|(v, _)| v)
    }
    #[cfg(windows)]
    pub fn save_account_entry(
        &self,
        run_id: String,
        path: String,
        destination: std::path::PathBuf,
    ) -> Result<(), ItemImportError> {
        use std::io::Write;
        let err = || ItemImportError::Request(EditError::Transport);
        let request = self
            .http
            .post(format!("{}/api/imports/account-file", self.origin()))
            .config()
            .timeout_global(None)
            .http_status_as_error(false)
            .build();
        let mut response = self
            .authorize(request)
            .send_json(serde_json::json!({"runId":run_id,"path":path}))
            .map_err(|_| err())?;
        if response.status().as_u16() != 200 {
            return Err(err());
        }
        let headers = response.headers();
        let content_type = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let length = headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v <= 4 * 1024 * 1024 * 1024)
            .ok_or_else(err)?;
        if !content_type
            .split(';')
            .next()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/octet-stream"))
        {
            return Err(err());
        }
        let temporary = destination.with_file_name(format!(".boardcraft-{}.part", Uuid::new_v4()));
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| err())?;
        let result = (|| {
            let mut reader = response
                .body_mut()
                .with_config()
                .limit(4 * 1024 * 1024 * 1024 + 1)
                .reader();
            let copied = std::io::copy(&mut reader, &mut output).map_err(|_| err())?;
            if copied != length {
                return Err(err());
            }
            output.flush().map_err(|_| err())?;
            drop(output);
            std::fs::rename(&temporary, &destination).map_err(|_| err())?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result
    }
    pub fn monday_account_catalog(&self) -> Result<AccountImportCatalog, ItemImportError> {
        self.gql_with_decoder(
            "GET",
            "/navigation/monday-account/catalog",
            None,
            crate::gql::decode_item_import,
        )
        .map(|(v, _)| v)
    }
    pub fn upload_monday_account_chunk(
        &self,
        upload_id: Uuid,
        file_name: String,
        offset: u64,
        total: u64,
        bytes: Vec<u8>,
        cancel: bool,
    ) -> Result<String, ItemImportError> {
        let body = account_chunk_body(upload_id, file_name, offset, total, bytes, cancel)?;
        self.gql_with_decoder(
            "POST",
            "/navigation/monday-account/chunk",
            Some(body),
            crate::gql::decode_item_import,
        )
        .map(|(v, _)| v)
    }
    pub fn monday_account_progress(
        &self,
        cancel: bool,
        paused: Option<bool>,
    ) -> Result<String, ItemImportError> {
        self.gql_with_decoder(
            "POST",
            "/navigation/monday-account/progress",
            Some(serde_json::json!({"cancel": cancel, "paused": paused})),
            crate::gql::decode_item_import,
        )
        .map(|(progress, _)| progress)
    }

    pub fn import_monday_account(
        &self,
        file_name: &str,
        subdomain: &str,
        skip_existing: bool,
    ) -> Result<String, ItemImportError> {
        self.gql_with_decoder(
            "POST",
            "/navigation/monday-account",
            Some(serde_json::json!({
                "fileName": file_name, "subdomain": subdomain, "skipExisting": skip_existing
            })),
            crate::gql::decode_item_import,
        )
        .map(|(message, _)| message)
    }

    pub fn upload_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        name: &str,
        bytes: &[u8],
    ) -> Result<ItemImportRecord, ItemImportError> {
        let path = item_import_upload_path(board, id, name, bytes.len())?;
        let request = self
            .http
            .post(format!("{}{path}", self.origin()))
            .config()
            .http_status_as_error(false)
            .build();
        let mut response = self
            .authorize(request)
            .header("Content-Type", "application/octet-stream")
            .send(bytes)
            .map_err(crate::request_error)?;
        let status = response.status().as_u16();
        if status != 200 {
            let body = if matches!(status, 409 | 422) {
                response
                    .body_mut()
                    .with_config()
                    .limit(4096)
                    .read_to_vec()
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            return Err(ItemImportError::from_http(status, &body));
        }
        if response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            != Some("application/json")
        {
            return Err(EditError::Transport.into());
        }
        let record: ItemImportRecord = response
            .body_mut()
            .with_config()
            .limit(MAXIMUM_ITEM_IMPORT_RESPONSE as u64)
            .read_json()
            .map_err(|_| EditError::Transport)?;
        record.checked(id)
    }

    pub fn read_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        header_row: u32,
    ) -> Result<ItemImportRecord, ItemImportError> {
        self.read_item_import_sheet(board, id, header_row, None)
    }

    pub fn read_item_import_sheet(
        &self,
        board: Uuid,
        id: Uuid,
        header_row: u32,
        sheet: Option<String>,
    ) -> Result<ItemImportRecord, ItemImportError> {
        let (record, _): (ItemImportRecord, _) = self.gql_with_decoder(
            "GET",
            &crate::gql::item_import_path(board, id, header_row, sheet.as_deref()),
            None,
            crate::gql::decode_item_import,
        )?;
        record.checked(id)
    }

    pub fn recent_item_imports(
        &self,
        board: Uuid,
    ) -> Result<Vec<ItemImportRecord>, ItemImportError> {
        let (records, _) = self.gql_with_decoder(
            "GET",
            &format!("/navigation/item-imports/{board}"),
            None,
            crate::gql::decode_item_import,
        )?;
        Ok(records)
    }

    pub fn validate_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
        config: &ItemImportConfig,
    ) -> Result<ItemImportRecord, ItemImportError> {
        self.validate_item_import_target(board, id, expected_revision, config, None)
    }

    pub fn validate_item_import_target(
        &self,
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
        config: &ItemImportConfig,
        new_board_name: Option<&str>,
    ) -> Result<ItemImportRecord, ItemImportError> {
        let value = serde_json::to_value(config).map_err(|_| EditError::InvalidDraft)?;
        let (record, _): (ItemImportRecord, _) = self.gql_with_decoder(
            "POST",
            &crate::gql::item_import_validation_path(board, id, expected_revision, new_board_name),
            Some(value),
            crate::gql::decode_item_import,
        )?;
        record.checked(id)
    }

    pub fn apply_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
    ) -> Result<ItemImportRecord, ItemImportError> {
        let (record, _): (ItemImportRecord, _) = self.gql_with_decoder(
            "POST",
            &format!("/navigation/item-imports/{board}/{id}/apply?revision={expected_revision}"),
            None,
            crate::gql::decode_item_import,
        )?;
        record.checked(id)
    }
}
