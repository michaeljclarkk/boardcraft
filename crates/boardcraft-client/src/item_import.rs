use crate::EditError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAXIMUM_ITEM_IMPORT_BYTES: u64 = 50 * 1024 * 1024;
pub const MAXIMUM_ITEM_IMPORT_RESPONSE: usize = 8 * 1024 * 1024;
pub const ITEM_IMPORT_SIZE_MESSAGE: &str = "Choose a non-empty spreadsheet up to 50 MB.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemImportRecord {
    pub id: Uuid,
    pub file_name: String,
    pub revision: i64,
    pub state: ItemImportState,
    pub preview: Option<ItemImportPreview>,
    pub configuration: Option<ItemImportConfig>,
    pub issues: Vec<ItemImportIssue>,
    pub error: Option<String>,
    pub receipt: Option<ItemImportReceipt>,
}

impl ItemImportRecord {
    pub fn checked(self, expected_id: Uuid) -> Result<Self, ItemImportError> {
        if expected_id.is_nil() || self.id != expected_id || self.revision < 1 {
            return Err(EditError::Transport.into());
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemImportState {
    #[serde(alias = "UPLOADED")]
    Uploaded,
    #[serde(alias = "INVALID")]
    Invalid,
    #[serde(alias = "READY")]
    Ready,
    #[serde(alias = "QUEUED")]
    Queued,
    #[serde(alias = "RUNNING")]
    Running,
    #[serde(alias = "COMPLETED")]
    Completed,
    #[serde(alias = "CANCELLED")]
    Cancelled,
    #[serde(alias = "FAILED")]
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemImportPreview {
    #[serde(default)]
    pub sheets: Vec<String>,
    #[serde(default)]
    pub sheet: Option<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub distinct_values: Vec<Vec<String>>,
    pub total_rows: u32,
    pub header_row: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemImportIssue {
    pub row: u32,
    pub column: String,
    pub value: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemImportReceipt {
    pub added: u32,
    pub updated: u32,
    pub skipped: u32,
    #[serde(default)]
    pub updated_item: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemImportConfig {
    #[serde(default)]
    pub sheet: Option<String>,
    pub board_revision: i64,
    pub group_id: Option<String>,
    pub header_row: u32,
    pub item_name_index: u32,
    pub duplicates: ItemImportDuplicates,
    pub match_column_id: String,
    pub columns: Vec<ItemImportColumn>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemImportDuplicates {
    #[serde(alias = "ADD")]
    Add,
    #[serde(alias = "SKIP")]
    Skip,
    #[serde(alias = "UPDATE")]
    Update,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemImportColumn {
    pub source_index: u32,
    pub column_id: Option<Uuid>,
    pub create_column: bool,
    pub date_format: String,
    pub number_format: String,
    pub people: Vec<ItemImportPerson>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemImportPerson {
    pub source: String,
    pub person_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemImportError {
    Request(EditError),
    Conflict(String),
    Rejected(String),
}

impl From<EditError> for ItemImportError {
    fn from(error: EditError) -> Self {
        Self::Request(error)
    }
}

impl ItemImportError {
    pub fn from_http(status: u16, body: &[u8]) -> Self {
        #[derive(Deserialize)]
        struct Rejection {
            code: String,
            message: String,
        }
        if matches!(status, 409 | 422)
            && let Ok(err) = serde_json::from_slice::<Rejection>(body)
            && err.code == "item_import_rejected"
            && !err.message.trim().is_empty()
        {
            return if status == 409 {
                Self::Conflict(err.message)
            } else {
                Self::Rejected(err.message)
            };
        }
        Self::Request(match status {
            400 | 413 | 415 | 422 => EditError::InvalidDraft,
            401 => EditError::SessionRejected,
            403 => EditError::PermissionDenied,
            404 => EditError::Missing,
            409 => EditError::Conflict,
            503 => EditError::AccessUnavailable,
            _ => EditError::HostFault,
        })
    }
}

pub fn item_import_upload_path(
    board: Uuid,
    id: Uuid,
    file_name: &str,
    size: usize,
) -> Result<String, ItemImportError> {
    if board.is_nil() || id.is_nil() {
        return Err(EditError::InvalidDraft.into());
    }
    if size == 0 || size as u64 > MAXIMUM_ITEM_IMPORT_BYTES {
        return Err(ItemImportError::Rejected(ITEM_IMPORT_SIZE_MESSAGE.into()));
    }
    Ok(format!(
        "/navigation/item-imports/{board}/{id}/upload?name={}",
        crate::encode_query(file_name)
    ))
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AccountImportCatalog {
    pub files: Vec<String>,
    pub imports: Vec<AccountImportRun>,
}
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AccountImportRun {
    pub id: String,
    pub file_name: String,
    pub subdomain: String,
    pub state: String,
    pub message: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AccountImportDetails {
    pub rows: Vec<AccountImportDetail>,
    pub more: bool,
}
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AccountImportDetail {
    pub title: String,
    pub subtitle: String,
    pub fields: Vec<String>,
}

pub fn decode_account_file(encoded: &str) -> Result<Vec<u8>, ItemImportError> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| ItemImportError::Request(crate::EditError::Transport))
}

pub fn account_chunk_body(
    upload_id: Uuid,
    file_name: String,
    offset: u64,
    total: u64,
    bytes: Vec<u8>,
    cancel: bool,
) -> Result<serde_json::Value, ItemImportError> {
    use base64::Engine;
    if bytes.len() > 1024 * 1024 {
        return Err(ItemImportError::Rejected(
            "Upload chunk exceeds 1 MiB.".into(),
        ));
    }
    Ok(
        serde_json::json!({"uploadId":upload_id.to_string(),"fileName":file_name,"offset":offset.to_string(),"total":total.to_string(),"contentBase64":base64::engine::general_purpose::STANDARD.encode(bytes),"cancel":cancel}),
    )
}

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
