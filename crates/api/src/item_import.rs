use crate::EditError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use boardcraft_core::MAXIMUM_ITEM_IMPORT_BYTES;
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
