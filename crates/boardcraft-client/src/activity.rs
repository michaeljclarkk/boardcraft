use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CapturedActivityEntry {
    pub id: String,
    pub actor_name: String,
    pub occurred_at: Option<String>,
    pub local_date: Option<String>,
    pub local_time: Option<String>,
    pub description: String,
    pub column_name: String,
    pub previous_value: String,
    pub current_value: String,
}

impl CapturedActivityEntry {
    pub fn new(
        id: String,
        actor_name: String,
        occurred_at: Option<String>,
        description: String,
        column_name: String,
        previous_value: String,
        current_value: String,
    ) -> Self {
        Self {
            id,
            actor_name,
            occurred_at,
            local_date: None,
            local_time: None,
            description,
            column_name,
            previous_value,
            current_value,
        }
    }
    pub fn with_local_timestamp(mut self, date: Option<String>, time: Option<String>) -> Self {
        self.local_date = date;
        self.local_time = time;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CapturedActivityPage {
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub offset: u32,
    pub search: String,
    pub entries: Vec<CapturedActivityEntry>,
    pub has_more: bool,
    pub total_count: u32,
    pub captured_at: Option<String>,
    pub notice: String,
}

impl CapturedActivityPage {
    pub fn new(
        board_id: Uuid,
        item_id: Uuid,
        offset: u32,
        search: String,
        entries: Vec<CapturedActivityEntry>,
        total_count: u32,
        has_more: bool,
    ) -> Self {
        Self {
            board_id,
            item_id,
            offset,
            search,
            entries,
            total_count,
            has_more,
            captured_at: None,
            notice: String::new(),
        }
    }
    pub fn with_capture(mut self, captured_at: Option<String>, notice: String) -> Self {
        self.captured_at = captured_at;
        self.notice = notice;
        self
    }
    pub fn checked(
        self,
        board: Uuid,
        item: Uuid,
        offset: u32,
        search: &str,
    ) -> Result<Self, super::EditError> {
        let mut ids = std::collections::HashSet::new();
        if self.board_id != board
            || self.item_id != item
            || self.offset != offset
            || self.search != search.trim()
            || self.entries.len() != self.total_count.saturating_sub(offset).min(50) as usize
            || self.has_more != (u64::from(offset) + 50 < u64::from(self.total_count))
            || self
                .entries
                .iter()
                .any(|entry| entry.id.is_empty() || !ids.insert(&entry.id))
        {
            return Err(super::EditError::HostFault);
        }
        Ok(self)
    }
}

pub fn captured_activity_path(board: Uuid, item: Uuid, offset: u32, search: &str) -> String {
    format!(
        "/navigation/captured-activity/{board}/{item}?offset={offset}&search={}",
        super::encode_query(search.trim())
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardLogQuery {
    pub tab: String,
    pub search: String,
    pub actor: String,
    pub since: String,
    pub group: String,
    pub column: String,
    pub ai_only: bool,
    pub offset: u32,
}

impl BoardLogQuery {
    pub fn path(&self, board: Uuid, export: bool) -> String {
        let filters =
            super::encode_query(&serde_json::to_string(self).expect("serializable filters"));
        format!("/navigation/board-log/{board}?filters={filters}&export={export}")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardLogEntry {
    pub id: String,
    pub item_id: Option<Uuid>,
    pub item_name: String,
    pub post: Option<crate::ConversationPost>,
    pub group_name: String,
    pub undo_id: Option<Uuid>,
    pub undo_status: String,
    pub before_color: String,
    pub after_color: String,
    pub actor_name: String,
    pub occurred_at: String,
    pub local_date: String,
    pub local_time: String,
    pub description: String,
    pub field: String,
    #[serde(default)]
    pub field_kind: String,
    pub before: String,
    pub after: String,
    pub revision: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardLogPage {
    /// UTC milliseconds at read time, independent of the viewer's system clock.
    #[serde(default)]
    pub server_time_ms: Option<i64>,
    pub entries: Vec<BoardLogEntry>,
    pub has_more: bool,
    pub actors: Vec<String>,
    pub groups: Vec<String>,
    pub columns: Vec<String>,
    pub today: String,
    pub actor_id: Uuid,
    pub can_write: bool,
    pub mention_targets: Vec<crate::PostMentionTarget>,
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn undo_board_log(&self, board: Uuid, id: Uuid) -> Result<(), super::EditError> {
        let _: (bool, _) = self.gql_as(
            "POST",
            &format!("/navigation/board-log/{board}/{id}/undo"),
            None,
        )?;
        Ok(())
    }
    pub fn board_log(
        &self,
        board: Uuid,
        query: &BoardLogQuery,
    ) -> Result<BoardLogPage, super::EditError> {
        self.gql_as("GET", &query.path(board, false), None)
            .map(|(page, _)| page)
    }
    pub fn export_board_log(
        &self,
        board: Uuid,
        query: &BoardLogQuery,
    ) -> Result<Vec<u8>, super::EditError> {
        self.gql_as("GET", &query.path(board, true), None)
            .map(|(bytes, _)| bytes)
    }
}

/// One captured item change. `occurred_at` is an ISO timestamp in UTC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityEntry {
    pub id: Uuid,
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub actor_id: Uuid,
    pub actor_name: String,
    pub occurred_at: String,
    pub field: String,
    pub before: String,
    pub after: String,
    pub revision: i64,
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn captured_item_activity(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
        search: &str,
    ) -> Result<CapturedActivityPage, super::EditError> {
        let (page, _): (CapturedActivityPage, _) = self.gql_as(
            "GET",
            &captured_activity_path(board, item, offset, search),
            None,
        )?;
        page.checked(board, item, offset, search)
    }
    /// Fetch this item's changes using the current session, newest first.
    pub fn item_activity(
        &self,
        board: Uuid,
        item: Uuid,
    ) -> Result<Vec<ActivityEntry>, super::EditError> {
        let (entries, _): (Vec<ActivityEntry>, _) =
            self.gql_as("GET", &format!("/navigation/activity/{board}/{item}"), None)?;
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board || entry.item_id != item)
        {
            return Err(super::EditError::HostFault);
        }
        Ok(entries)
    }

    /// Fetch board-wide changes using the current session, newest first.
    pub fn board_activity(
        &self,
        board: Uuid,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<ActivityEntry>, super::EditError> {
        let (entries, _): (Vec<ActivityEntry>, _) = self.gql_as(
            "GET",
            &format!("/navigation/activity/{board}?offset={offset}&limit={limit}"),
            None,
        )?;
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board || entry.item_id.is_nil())
        {
            return Err(super::EditError::HostFault);
        }
        Ok(entries)
    }
}
