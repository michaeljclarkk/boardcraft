//! Item update and reply contracts shared by every client.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const POST_PAGE_SIZE: u32 = 100;
pub const POST_BODY_LIMIT: usize = 100_000;
pub const POST_ATTACHMENTS_LIMIT: usize = 50 * 1024 * 1024;
pub const MAX_POST_ATTACHMENTS: usize = 20;

pub fn default_post_format() -> String {
    "markdown".into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostAttachment {
    pub id: Uuid,
    pub name: String,
    pub content: Vec<u8>,
}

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
    /// Authoring source, interpreted according to `body_format` by the shared Rust UI.
    pub body: String,
    #[serde(default = "default_post_format")]
    pub body_format: String,
    #[serde(default)]
    pub mention_ids: Vec<Uuid>,
    #[serde(default)]
    pub files: Vec<crate::FileEntry>,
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
                    || !matches!(p.body_format.as_str(), "markdown" | "html" | "editor")
                    || {
                        let mut mentions = HashSet::new();
                        p.mention_ids
                            .iter()
                            .any(|id| id.is_nil() || !mentions.insert(id))
                    }
                    || {
                        let mut files = HashSet::new();
                        p.files.iter().any(|file| {
                            file.post_id != Some(p.id)
                                || !files.insert(file.id)
                                || file.clone().checked().is_err()
                        })
                    }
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
    #[serde(default = "default_post_format")]
    pub body_format: String,
    #[serde(default)]
    pub mention_ids: Vec<Uuid>,
    #[serde(default)]
    pub attachments: Vec<PostAttachment>,
}

impl SavePost {
    pub fn validate(&self) -> Result<(), crate::EditError> {
        use std::collections::HashSet;
        let mut files = HashSet::new();
        let mut mentions = HashSet::new();
        if self.id.is_nil()
            || self.item_revision < 1
            || self
                .parent_id
                .is_some_and(|id| id.is_nil() || id == self.id)
            || self.body.contains('\0')
            || self.body.encode_utf16().count() > POST_BODY_LIMIT
            || !matches!(self.body_format.as_str(), "markdown" | "html" | "editor")
            || self.attachments.len() > MAX_POST_ATTACHMENTS
            || self
                .attachments
                .iter()
                .map(|file| file.content.len() as u64)
                .sum::<u64>()
                > POST_ATTACHMENTS_LIMIT as u64
            || self.attachments.iter().any(|file| {
                file.id.is_nil()
                    || !files.insert(file.id)
                    || file.content.is_empty()
                    || file.content.len() as u64 > crate::MAXIMUM_FILE_BYTES
                    || file.name.trim().is_empty()
                    || file.name.contains('\0')
                    || file.name.encode_utf16().count() > 240
            })
            || self.mention_ids.len() > 200
            || self
                .mention_ids
                .iter()
                .any(|id| id.is_nil() || !mentions.insert(id))
        {
            Err(crate::EditError::InvalidDraft)
        } else {
            Ok(())
        }
    }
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
        input.validate()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composer_validation_keeps_reference_file_limits_and_rejects_ambiguous_mentions() {
        let mut post = SavePost {
            id: Uuid::from_u128(1),
            parent_id: None,
            item_revision: 1,
            body: "<p></p>".into(),
            body_format: "editor".into(),
            mention_ids: Vec::new(),
            attachments: Vec::new(),
        };
        for id in 2..7 {
            post.attachments.push(PostAttachment {
                id: Uuid::from_u128(id),
                name: "file.bin".into(),
                content: vec![255; crate::MAXIMUM_FILE_BYTES as usize],
            });
        }
        assert!(
            post.validate().is_ok(),
            "five10MiB files equal the reference50MiB total"
        );
        post.attachments.push(PostAttachment {
            id: Uuid::from_u128(7),
            name: "overflow.bin".into(),
            content: vec![1],
        });
        assert_eq!(post.validate(), Err(crate::EditError::InvalidDraft));
        post.attachments.clear();
        post.attachments.push(PostAttachment {
            id: Uuid::from_u128(2),
            name: "too-large.bin".into(),
            content: vec![1; crate::MAXIMUM_FILE_BYTES as usize + 1],
        });
        assert_eq!(post.validate(), Err(crate::EditError::InvalidDraft));
        post.attachments.clear();
        post.mention_ids = vec![Uuid::from_u128(8), Uuid::from_u128(8)];
        assert_eq!(post.validate(), Err(crate::EditError::InvalidDraft));
        post.mention_ids.clear();
        post.body_format = "unknown".into();
        assert_eq!(post.validate(), Err(crate::EditError::InvalidDraft));
    }
}
