use super::*;
use std::collections::HashSet;

/// One page of the shared recovery dialog, with an independent group cursor.
#[derive(Clone, Debug, Default)]
pub struct RecoveryRequest {
    pub trash: bool,
    pub group_cursor: Option<(i64, i64)>,
    pub item_offset: i32,
    pub search: String,
}

impl RecoveryRequest {
    pub fn path(&self, board: Uuid) -> String {
        let kind = if self.trash { "trash" } else { "archive" };
        let mut path = format!(
            "/navigation/boards/{board}/main-table/{kind}?item_offset={}&search={}",
            self.item_offset,
            encode_query(&self.search)
        );
        if let Some((revision, offset)) = self.group_cursor {
            path += &format!("&group_revision={revision}&group_offset={offset}");
        }
        path
    }
}

/// Bounded server inventory. Baselines and eligibility never come from the grid.
#[derive(Clone, Deserialize)]
pub struct ArchiveRead {
    board_revision: i64,
    can_manage: bool,
    total: i64,
    has_more: bool,
    #[serde(default)]
    item_offset: i32,
    items: Vec<ArchivedItem>,
    groups: Vec<ArchivedGroup>,
    next_group_offset: Option<i64>,
    #[serde(default)]
    columns: Vec<RecoveryColumn>,
}
#[derive(Clone, Deserialize)]
pub struct ArchivedItem {
    id: Uuid,
    title: String,
    group_name: String,
    revision: i64,
    state: i32,
    effective_state: i32,
    restorable: bool,
    group_active: bool,
    #[serde(default)]
    parent_name: Option<String>,
    #[serde(default)]
    restore_block_reason: Option<String>,
    #[serde(default)]
    source_id: Option<String>,
}
#[derive(Clone, Deserialize)]
pub struct ArchivedGroup {
    id: String,
    name: String,
    revision: i64,
    #[serde(default)]
    deleted: bool,
}
#[derive(Clone, Debug, Deserialize)]
pub struct RecoveryColumn {
    pub id: Uuid,
    pub title: String,
    pub kind: String,
    /// 1 = archived/hidden, 2 = deleted.
    #[serde(default)]
    pub state: i32,
}
impl ArchiveRead {
    /// Check the same inventory contract for native and asynchronous transports.
    pub fn checked(self, trash: bool, cursor: Option<(i64, i64)>) -> Result<Self, EditError> {
        self.checked_page(trash, cursor, 0, false)
    }

    pub fn checked_for(self, request: &RecoveryRequest) -> Result<Self, EditError> {
        self.checked_page(
            request.trash,
            request.group_cursor,
            request.item_offset,
            true,
        )
    }

    fn checked_page(
        self,
        trash: bool,
        cursor: Option<(i64, i64)>,
        offset: i32,
        dialog: bool,
    ) -> Result<Self, EditError> {
        let mut items = HashSet::new();
        let mut groups = HashSet::new();
        let mut columns = HashSet::new();
        let effective_state = if trash { 2 } else { 1 };
        let count = self.items.len() as i64;
        if self.board_revision < 1
            || self.item_offset != offset
            || !(0..=100_000).contains(&offset)
            || self.total < 0
            || count != (self.total - i64::from(offset)).clamp(0, 100)
            || self.groups.len() > 100
            || self.has_more != (self.total > i64::from(offset) + count)
            || cursor.is_some_and(|(revision, _)| revision != self.board_revision)
            || self
                .next_group_offset
                .is_some_and(|n| Some(n) != cursor.map_or(Some(100), |(_, n)| n.checked_add(100)))
            || self.items.iter().any(|r| {
                r.id.is_nil()
                    || !items.insert(r.id)
                    || r.revision < 1
                    || r.source_id
                        .as_deref()
                        .is_some_and(|id| id.is_empty() || id.encode_utf16().count() > 160)
                    || r.effective_state != effective_state
                    || !(if trash {
                        &[0, 1, 2, 3][..]
                    } else {
                        &[0, 1, 3][..]
                    })
                    .contains(&r.state)
                    || if dialog {
                        r.restorable != r.restore_block_reason.is_none()
                            || (r.restorable
                                && !(self.can_manage
                                    && r.group_active
                                    && r.state == effective_state))
                    } else {
                        (r.group_active && r.state != effective_state)
                            || r.restorable != (self.can_manage && r.group_active)
                    }
            })
            || self
                .groups
                .iter()
                .any(|g| g.id.trim().is_empty() || g.revision < 1 || !groups.insert(&g.id))
            || self.columns.iter().any(|c| {
                c.id.is_nil()
                    || c.kind.is_empty()
                    || !matches!(c.state, 1 | 2)
                    || !columns.insert(c.id)
            })
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
    pub fn revision(&self) -> i64 {
        self.board_revision
    }
    pub fn is_manageable(&self) -> bool {
        self.can_manage
    }
    pub fn total(&self) -> i64 {
        self.total
    }
    pub fn has_more(&self) -> bool {
        self.has_more
    }
    pub fn item_offset(&self) -> i32 {
        self.item_offset
    }
    pub fn items(&self) -> &[ArchivedItem] {
        &self.items
    }
    pub fn groups(&self) -> &[ArchivedGroup] {
        &self.groups
    }
    pub fn columns(&self) -> &[RecoveryColumn] {
        &self.columns
    }
    pub fn next_group_offset(&self) -> Option<i64> {
        self.next_group_offset
    }
}
impl ArchivedItem {
    pub fn id(&self) -> Uuid {
        self.id
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn group_name(&self) -> &str {
        &self.group_name
    }
    pub fn parent_name(&self) -> Option<&str> {
        self.parent_name.as_deref()
    }
    pub fn restore_block_reason(&self) -> Option<&str> {
        self.restore_block_reason.as_deref()
    }
    pub fn source_id(&self) -> Option<&str> {
        self.source_id.as_deref()
    }
    pub fn revision(&self) -> i64 {
        self.revision
    }
    pub fn is_restorable(&self) -> bool {
        self.restorable
    }
    pub fn is_group_active(&self) -> bool {
        self.group_active
    }
}
impl ArchivedGroup {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn revision(&self) -> i64 {
        self.revision
    }
    pub fn is_deleted(&self) -> bool {
        self.deleted
    }
}

#[cfg(not(target_family = "wasm"))]
impl EditClient {
    /// One explicit selected-root command; recovery reads do not call this method.
    pub fn archive_main_table_selection(
        &self,
        board: Uuid,
        operation: Uuid,
        board_revision: i64,
        items: &[(Uuid, i64)],
    ) -> Result<(), EditError> {
        self.lifecycle_selection(board, operation, board_revision, items, false)
    }
    pub fn delete_main_table_selection(
        &self,
        board: Uuid,
        operation: Uuid,
        board_revision: i64,
        items: &[(Uuid, i64)],
    ) -> Result<(), EditError> {
        self.lifecycle_selection(board, operation, board_revision, items, true)
    }
    fn lifecycle_selection(
        &self,
        board: Uuid,
        operation: Uuid,
        board_revision: i64,
        items: &[(Uuid, i64)],
        trash: bool,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Selection {
                operation,
                board_revision,
                items: items.to_vec(),
                action: if trash {
                    SelectionAction::Delete
                } else {
                    SelectionAction::Archive
                },
            },
        )
    }
    pub fn read_main_table_archive(
        &self,
        board: Uuid,
        cursor: Option<(i64, i64)>,
    ) -> Result<ArchiveRead, EditError> {
        self.read_legacy_recovery(board, cursor, false)
    }
    pub fn read_main_table_trash(&self, board: Uuid) -> Result<ArchiveRead, EditError> {
        self.read_legacy_recovery(board, None, true)
    }
    pub fn read_recovery(
        &self,
        board: Uuid,
        request: RecoveryRequest,
    ) -> Result<ArchiveRead, EditError> {
        let (read, _): (ArchiveRead, _) = self.gql_as("GET", &request.path(board), None)?;
        read.checked_for(&request)
    }

    fn read_legacy_recovery(
        &self,
        board: Uuid,
        cursor: Option<(i64, i64)>,
        trash: bool,
    ) -> Result<ArchiveRead, EditError> {
        let kind = if trash { "trash" } else { "archive" };
        let mut path = format!("/navigation/boards/{board}/main-table/{kind}");
        if let Some((revision, offset)) = cursor {
            path += &format!("/groups/{revision}/{offset}");
        }
        let (read, _): (ArchiveRead, _) = self.gql_as("GET", &path, None)?;
        read.checked(trash, cursor)
    }

    /// One explicit command. A lost acknowledgment is not permission to replay.
    pub fn archive_main_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        operation: Uuid,
        board_revision: i64,
        item_revision: i64,
        restore: bool,
    ) -> Result<(), EditError> {
        self.lifecycle_item(
            board,
            item,
            operation,
            board_revision,
            item_revision,
            if restore { "restore" } else { "archive" },
        )
    }
    pub fn restore_main_table_deleted_item(
        &self,
        board: Uuid,
        item: Uuid,
        operation: Uuid,
        board_revision: i64,
        item_revision: i64,
    ) -> Result<(), EditError> {
        self.lifecycle_item(
            board,
            item,
            operation,
            board_revision,
            item_revision,
            "restore-deleted",
        )
    }
    fn lifecycle_item(
        &self,
        board: Uuid,
        item: Uuid,
        operation: Uuid,
        board_revision: i64,
        item_revision: i64,
        action: &str,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Root {
                id: item,
                operation,
                board_revision,
                revision: item_revision,
                action: match action {
                    "archive" => RootAction::Archive,
                    "restore-deleted" => RootAction::RestoreDeleted,
                    _ => RootAction::Restore,
                },
            },
        )
    }

    /// Undo and recovery Restore share this board-baselined group operation.
    pub fn archive_main_table_group(
        &self,
        board: Uuid,
        group: &str,
        board_revision: i64,
        restore: bool,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Group {
                id: group.into(),
                board_revision,
                restore,
                delete: false,
                move_items_to_group_id: None,
            },
        )
    }
}
