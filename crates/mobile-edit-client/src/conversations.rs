//! Item update and reply contracts shared by every client.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const POST_PAGE_SIZE: u32 = 100;
pub const POST_BODY_LIMIT: usize = 100_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostReaction {
    pub kind: String,
    pub count: u32,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationPost {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub author_id: Uuid,
    pub author_name: String,
    /// Markdown source. Render with the shared Rust rich text component.
    pub body: String,
    pub created_at: String,
    pub edited: bool,
    pub pinned: bool,
    pub can_edit: bool,
    pub reactions: Vec<PostReaction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationPage {
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub item_revision: i64,
    pub total_count: u32,
    pub offset: u32,
    pub has_more: bool,
    pub can_write: bool,
    /// One hundred top-level updates, pinned first/newest first, and their replies oldest first.
    pub posts: Vec<ConversationPost>,
}

impl ConversationPage {
    /// Reject a response for another record or an inconsistent page before it reaches the UI.
    pub fn checked(self, board: Uuid, item: Uuid, offset: u32) -> Result<Self, crate::EditError> {
        use std::collections::HashSet;
        let mut ids = HashSet::new();
        let roots: HashSet<_> = self
            .posts
            .iter()
            .filter(|p| p.parent_id.is_none())
            .map(|p| p.id)
            .collect();
        let expected = self.total_count.saturating_sub(offset).min(POST_PAGE_SIZE) as usize;
        let invalid = self.board_id != board
            || self.item_id != item
            || self.offset != offset
            || board.is_nil()
            || item.is_nil()
            || self.item_revision < 1
            || roots.len() != expected
            || self.has_more
                != (u64::from(offset) + u64::from(POST_PAGE_SIZE) < u64::from(self.total_count))
            || self.posts.iter().any(|p| {
                p.id.is_nil()
                    || p.author_id.is_nil()
                    || !ids.insert(p.id)
                    || p.parent_id
                        .is_some_and(|parent| !roots.contains(&parent) || parent == p.id)
                    || {
                        let mut kinds = HashSet::new();
                        p.reactions
                            .iter()
                            .any(|r| r.kind.is_empty() || r.count == 0 || !kinds.insert(&r.kind))
                    }
            });
        if invalid {
            Err(crate::EditError::Transport)
        } else {
            Ok(self)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavePost {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub item_revision: i64,
    pub body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostAction {
    Delete,
    Pin,
    React,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangePost {
    pub id: Uuid,
    pub item_revision: i64,
    pub action: PostAction,
    pub value: bool,
    pub reaction: Option<String>,
}

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn read_conversation(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<ConversationPage, crate::EditError> {
        let (page, _): (ConversationPage, _) = self.gql_as(
            "GET",
            &format!("/navigation/conversations/{board}/{item}?offset={offset}"),
            None,
        )?;
        page.checked(board, item, offset)
    }
    pub fn save_post(
        &self,
        board: Uuid,
        item: Uuid,
        input: &SavePost,
    ) -> Result<ConversationPage, crate::EditError> {
        let (page, _): (ConversationPage, _) = self.gql_as(
            "POST",
            &format!("/navigation/conversations/{board}/{item}"),
            Some(serde_json::to_value(input).map_err(|_| crate::EditError::InvalidDraft)?),
        )?;
        page.checked(board, item, 0)
    }
    pub fn change_post(
        &self,
        board: Uuid,
        item: Uuid,
        input: &ChangePost,
    ) -> Result<ConversationPage, crate::EditError> {
        let (page, _): (ConversationPage, _) = self.gql_as(
            "POST",
            &format!("/navigation/conversations/{board}/{item}/change"),
            Some(serde_json::to_value(input).map_err(|_| crate::EditError::InvalidDraft)?),
        )?;
        page.checked(board, item, 0)
    }
}
