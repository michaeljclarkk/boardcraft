//! Files-cell wire metadata and bounded binary transport; bytes never enter JSON.
use crate::EditError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAXIMUM_FILE_BYTES: u64 = 500 * 1024 * 1024;
pub const MAXIMUM_STORED_FILE_BYTES: u64 = MAXIMUM_FILE_BYTES;
pub const FILE_PAGE_SIZE: u32 = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FileEntry {
    pub id: Uuid,
    pub name: String,
    pub size: u64,
    pub content_type: String,
    pub owner_id: Uuid,
    pub created_at: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub post_id: Option<Uuid>,
    pub can_remove: bool,
}
impl FileEntry {
    #[expect(
        clippy::too_many_arguments,
        reason = "Constructs the explicit wire metadata record, including projected remove permission"
    )]
    pub fn new(
        id: Uuid,
        name: String,
        size: u64,
        content_type: String,
        owner_id: Uuid,
        created_at: String,
        post_id: Option<Uuid>,
        can_remove: bool,
    ) -> Self {
        Self {
            id,
            name,
            size,
            content_type,
            owner_id,
            created_at,
            post_id,
            can_remove,
        }
    }
    pub fn checked(self) -> Result<Self, EditError> {
        if self.id.is_nil()
            || self.owner_id.is_nil()
            || self.size > MAXIMUM_STORED_FILE_BYTES
            || self.name.trim().is_empty()
            || self.name.encode_utf16().count() > 240
            || self.name.contains(['\r', '\n', '\0', '/', '\\'])
            || self.created_at.is_empty()
            || !valid_content_type(&self.content_type)
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}

fn valid_content_type(value: &str) -> bool {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
    };
    value.len() <= 255
        && value.bytes().all(|byte| (32..127).contains(&byte))
        && value
            .split(';')
            .next()
            .and_then(|mime| mime.trim().split_once('/'))
            .is_some_and(|(kind, subtype)| token(kind) && token(subtype))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FilePage {
    pub board_id: Uuid,
    pub column_id: Option<Uuid>,
    pub item_id: Uuid,
    pub item_revision: i64,
    pub column_revision: Option<i64>,
    pub total_count: u64,
    pub files: Vec<FileEntry>,
    pub has_more: bool,
    pub offset: u32,
}
impl FilePage {
    #[expect(
        clippy::too_many_arguments,
        reason = "Constructs the explicit wire snapshot record without a second context type"
    )]
    pub fn new(
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
        item_revision: i64,
        column_revision: i64,
        total_count: u64,
        files: Vec<FileEntry>,
        has_more: bool,
        offset: u32,
    ) -> Self {
        Self {
            board_id,
            column_id: Some(column_id),
            item_id,
            item_revision,
            column_revision: Some(column_revision),
            total_count,
            files,
            has_more,
            offset,
        }
    }
    pub fn checked(
        self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<Self, EditError> {
        self.checked_context(board, Some(column), item, offset)
    }
    pub fn new_item(
        board_id: Uuid,
        item_id: Uuid,
        item_revision: i64,
        total_count: u64,
        files: Vec<FileEntry>,
        has_more: bool,
        offset: u32,
    ) -> Self {
        Self {
            board_id,
            column_id: None,
            item_id,
            item_revision,
            column_revision: None,
            total_count,
            files,
            has_more,
            offset,
        }
    }
    pub fn checked_item(self, board: Uuid, item: Uuid, offset: u32) -> Result<Self, EditError> {
        self.checked_context(board, None, item, offset)
    }
    fn checked_context(
        self,
        board: Uuid,
        column: Option<Uuid>,
        item: Uuid,
        offset: u32,
    ) -> Result<Self, EditError> {
        let expected_len = self
            .total_count
            .saturating_sub(u64::from(offset))
            .min(u64::from(FILE_PAGE_SIZE));
        let mut ids = std::collections::HashSet::new();
        if self.board_id != board
            || self.column_id != column
            || self.item_id != item
            || board.is_nil()
            || column.is_some_and(|column| column.is_nil())
            || item.is_nil()
            || self.item_revision < 1
            || match (column, self.column_revision) {
                (Some(_), Some(revision)) => revision < 1,
                (None, None) => false,
                _ => true,
            }
            || self.offset != offset
            || offset > 100_000
            || !offset.is_multiple_of(FILE_PAGE_SIZE)
            || self.files.len() as u64 != expected_len
            || self.has_more != (self.total_count > u64::from(offset) + self.files.len() as u64)
            || self
                .files
                .iter()
                .any(|file| file.clone().checked().is_err() || !ids.insert(file.id))
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct UploadColumnFile {
    pub id: Uuid,
    pub name: String,
    pub content: Vec<u8>,
    pub item_revision: i64,
    pub column_revision: i64,
}
impl UploadColumnFile {
    pub fn new(
        id: Uuid,
        name: String,
        content: Vec<u8>,
        item_revision: i64,
        column_revision: i64,
    ) -> Self {
        Self {
            id,
            name,
            content,
            item_revision,
            column_revision,
        }
    }
    pub fn validate(&self) -> Result<(), EditError> {
        if self.id.is_nil()
            || self.content.is_empty()
            || self.content.len() as u64 > MAXIMUM_FILE_BYTES
            || self.item_revision < 1
            || self.column_revision < 1
        {
            Err(EditError::InvalidDraft)
        } else {
            Ok(())
        }
    }
    pub fn path(&self, board: Uuid, column: Uuid, item: Uuid) -> String {
        format!(
            "/navigation/files/{board}/{column}/{item}/{}?item_revision={}&column_revision={}&name={}",
            self.id,
            self.item_revision,
            self.column_revision,
            crate::encode_query(&self.name)
        )
    }
}

/// An item-gallery upload has no column association.
#[derive(Clone, Debug)]
pub struct UploadItemFile {
    pub id: Uuid,
    pub name: String,
    pub content: Vec<u8>,
    pub item_revision: i64,
}
impl UploadItemFile {
    pub fn new(id: Uuid, name: String, content: Vec<u8>, item_revision: i64) -> Self {
        Self {
            id,
            name,
            content,
            item_revision,
        }
    }
    pub fn validate(&self) -> Result<(), EditError> {
        if self.id.is_nil()
            || self.content.is_empty()
            || self.content.len() as u64 > MAXIMUM_FILE_BYTES
            || self.item_revision < 1
            || self.name.trim().is_empty()
            || self.name.encode_utf16().count() > 240
            || self.name.contains(['\r', '\n', '\0', '/', '\\'])
        {
            Err(EditError::InvalidDraft)
        } else {
            Ok(())
        }
    }
    pub fn path(&self, board: Uuid, item: Uuid) -> String {
        format!(
            "/navigation/item-files/{board}/{item}/{}?item_revision={}&name={}",
            self.id,
            self.item_revision,
            crate::encode_query(&self.name)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct RemoveColumnFile {
    pub item_revision: i64,
    pub column_revision: i64,
}
impl RemoveColumnFile {
    pub fn new(item_revision: i64, column_revision: i64) -> Self {
        Self {
            item_revision,
            column_revision,
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn existing_file_metadata_accepts_the_full_file_limit_and_source_media_types() {
        let mut file = FileEntry::new(
            Uuid::from_u128(4),
            "recording.mp4".into(),
            MAXIMUM_FILE_BYTES,
            "video/mp4".into(),
            Uuid::from_u128(5),
            "2026-12-14T00:00:00Z".into(),
            None,
            true,
        );
        assert!(file.clone().checked().is_ok());
        file.size = 0;
        assert!(file.clone().checked().is_ok());
        file.size = MAXIMUM_FILE_BYTES;
        file.size += 1;
        assert!(file.clone().checked().is_err());
        file.size = 1;
        file.content_type = "text/plain; charset=utf-8".into();
        assert!(file.clone().checked().is_ok());
        file.content_type = "text/plain\r\nInjected: value".into();
        assert!(file.checked().is_err());
    }

    #[test]
    fn uploads_above_the_previous_ten_mebibyte_limit_are_admitted() {
        let content = vec![0; 11 * 1024 * 1024];
        assert!(
            UploadColumnFile::new(Uuid::from_u128(9), "large.bin".into(), content, 1, 1)
                .validate()
                .is_ok()
        );
    }
    #[test]
    fn item_files_require_real_optional_context_and_cannot_be_a_cell_page() {
        let board = Uuid::from_u128(91);
        let item = Uuid::from_u128(92);
        let column = Uuid::from_u128(93);
        let page = FilePage::new_item(board, item, 3, 0, Vec::new(), false, 0);
        assert!(page.clone().checked_item(board, item, 0).is_ok());
        assert!(page.clone().checked(board, column, item, 0).is_err());
        let mut mixed = page;
        mixed.column_revision = Some(3);
        assert!(mixed.checked_item(board, item, 0).is_err());
        assert!(
            FilePage::new(board, column, item, 3, 2, 0, Vec::new(), false, 0)
                .checked_item(board, item, 0)
                .is_err()
        );
    }
    #[test]
    fn files_count_round_trips_and_rejects_scalar_or_null_payloads() {
        let value = crate::CellValue::Files(3);
        let json = serde_json::to_value(&value).unwrap();
        assert_eq!(json, serde_json::json!({"kind":"files","value":3}));
        assert_eq!(
            serde_json::from_value::<crate::CellValue>(json).unwrap(),
            value
        );
        for value in [
            serde_json::json!(null),
            serde_json::json!(-1),
            serde_json::json!("3"),
        ] {
            assert!(
                serde_json::from_value::<crate::CellValue>(
                    serde_json::json!({"kind":"files","value":value})
                )
                .is_err()
            );
        }
    }
    #[test]
    fn page_checks_identity_paging_and_metadata_without_binary_json() {
        let board = Uuid::from_u128(1);
        let column = Uuid::from_u128(2);
        let item = Uuid::from_u128(3);
        let file = FileEntry::new(
            Uuid::from_u128(4),
            "test.bin".into(),
            3,
            "application/octet-stream".into(),
            Uuid::from_u128(5),
            "2026-11-30T00:00:00Z".into(),
            None,
            true,
        );
        let page = FilePage::new(board, column, item, 2, 1, 1, vec![file], false, 0);
        let wire = serde_json::to_vec(&page).unwrap();
        let restored: FilePage = serde_json::from_slice(&wire).unwrap();
        assert_eq!(restored.checked(board, column, item, 0).unwrap(), page);
        assert!(page.clone().checked(board, column, item, 50).is_err());
        let upload = UploadColumnFile::new(Uuid::from_u128(6), "a+b &😀".into(), vec![1], 1, 1);
        assert!(
            upload
                .path(board, column, item)
                .ends_with("name=a%2Bb%20%26%F0%9F%98%80")
        );
    }
}
