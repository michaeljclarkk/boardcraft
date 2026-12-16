//! Item update, reply and workspace chat contracts shared by every client.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[cfg(not(target_family = "wasm"))]
struct PostUpload<'a> {
    bytes: &'a [u8],
    sent: usize,
    progress: &'a std::sync::atomic::AtomicUsize,
}

#[cfg(not(target_family = "wasm"))]
impl std::io::Read for PostUpload<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::sync::atomic::Ordering;
        let remaining = &self.bytes[self.sent..];
        let count = remaining.len().min(buf.len()).min(32 * 1024);
        if count == 0 {
            return Ok(0);
        }
        let next = self.sent + count;
        let percent = ((next as u64 * 100) / self.bytes.len() as u64) as usize;
        // An accepted cancel must prevent delivery of the last chunk. A
        // short body cannot be parsed as a complete mutation by the host.
        if self.progress.fetch_max(percent, Ordering::AcqRel) == usize::MAX {
            return Err(std::io::ErrorKind::ConnectionAborted.into());
        }
        buf[..count].copy_from_slice(&remaining[..count]);
        self.sent = next;
        Ok(count)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostSeenRequest {
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub post_id: Uuid,
    pub offset: i32,
    pub mark: bool,
}
#[derive(Clone, Debug, Deserialize)]
pub struct PostReader {
    pub person_id: Uuid,
    pub display_name: String,
    pub seen_at: String,
}
#[derive(Clone, Debug, Deserialize)]
pub struct PostSeenPage {
    pub count: i32,
    pub readers: Vec<PostReader>,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceChatChannel {
    pub workspace_id: Uuid,
    pub name: String,
    pub can_send: bool,
    pub latest_message_text: Option<String>,
    pub latest_message_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceChatMessage {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub sequence: i32,
    pub author_id: String,
    pub author_name: String,
    pub text: String,
    pub created_at: String,
    pub deleted_at: Option<String>,
    pub can_delete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceChatPage {
    pub channels: Vec<WorkspaceChatChannel>,
    pub has_more: bool,
    pub next_skip: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceChatDetail {
    pub channel: WorkspaceChatChannel,
    pub messages: Vec<WorkspaceChatMessage>,
    pub has_more: bool,
    pub next_before_sequence: Option<i32>,
}

pub const POST_PAGE_SIZE: u32 = 100;
pub const POST_BODY_LIMIT: usize = 100_000;
pub const POST_ATTACHMENTS_LIMIT: usize = crate::MAXIMUM_FILE_BYTES as usize;
pub const MAX_POST_ATTACHMENTS: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PostContentError {
    SourceLimit,
    RenderLimit,
    Format,
    Depth,
    MentionUnavailable,
    InlineFileMissing,
    InlineFileElement,
    InlineImageType,
    Empty,
}
impl PostContentError {
    pub fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "POST_CONTENT_SOURCE_LIMIT" => Self::SourceLimit,
            "POST_CONTENT_RENDER_LIMIT" => Self::RenderLimit,
            "POST_CONTENT_FORMAT" => Self::Format,
            "POST_CONTENT_DEPTH" => Self::Depth,
            "POST_CONTENT_MENTION_UNAVAILABLE" => Self::MentionUnavailable,
            "POST_CONTENT_INLINE_FILE_MISSING" => Self::InlineFileMissing,
            "POST_CONTENT_INLINE_FILE_ELEMENT" => Self::InlineFileElement,
            "POST_CONTENT_INLINE_IMAGE_TYPE" => Self::InlineImageType,
            "POST_CONTENT_EMPTY" => Self::Empty,
            _ => return None,
        })
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::SourceLimit => "Updates are limited to 100,000 characters of source.",
            Self::RenderLimit => "The rendered update is too large. Shorten the source.",
            Self::Format => "Choose editor, Markdown or HTML content.",
            Self::Depth => "The editor document is nested too deeply.",
            Self::MentionUnavailable => {
                "Mention must refer to an available person or team. Remove the unavailable mention or choose a current target."
            }
            Self::InlineFileMissing => {
                "Inline files must belong to this update. Attach the file before referencing it."
            }
            Self::InlineFileElement => "Use an image or link for an inline file.",
            Self::InlineImageType => "This file is not an image. Use a file link.",
            Self::Empty => "Write some text or attach a file before saving.",
        }
    }
}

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
    #[serde(default)]
    pub people: Vec<String>,
    pub kind: String,
    pub count: u32,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationPost {
    #[serde(default)]
    pub historical: bool,
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub author_id: Uuid,
    pub author_name: String,
    /// Authoring source, interpreted according to `body_format` by the shared Rust UI.
    pub body: String,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default = "default_post_format")]
    pub body_format: String,
    #[serde(default)]
    pub mention_ids: Vec<String>,
    #[serde(default)]
    pub files: Vec<crate::FileEntry>,
    pub created_at: String,
    pub edited: bool,
    pub pinned: bool,
    /// Total non-deleted direct replies for a root; zero for replies.
    #[serde(default)]
    pub reply_count: u32,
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
    #[serde(default)]
    pub mention_targets: Vec<PostMentionTarget>,
    /// One hundred top-level updates, pinned first/newest first, and their replies oldest first.
    pub posts: Vec<ConversationPost>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationReplies {
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub item_revision: i64,
    pub root_id: Uuid,
    pub reply_count: u32,
    pub offset: u32,
    pub has_more: bool,
    pub posts: Vec<ConversationPost>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostMentionTarget {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub can_mention: bool,
}

/// The linked update and, for a reply, its root. Ordinary feed paging stays separate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedUpdate {
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub item_revision: i64,
    pub target_post_id: Uuid,
    pub posts: Vec<ConversationPost>,
}

impl LinkedUpdate {
    pub fn checked(self, board: Uuid, item: Uuid, target: Uuid) -> Result<Self, crate::EditError> {
        use std::collections::HashSet;
        let roots = self
            .posts
            .iter()
            .filter(|post| post.parent_id.is_none())
            .map(|post| post.id)
            .collect::<HashSet<_>>();
        let target_post = self.posts.iter().find(|post| post.id == target);
        let shape = target_post.is_some_and(|post| match post.parent_id {
            None => self.posts.len() == 1,
            Some(root) => {
                self.posts.len() == 2
                    && self.posts[0].id == root
                    && self.posts[0].parent_id.is_none()
                    && self.posts[1].id == target
            }
        });
        if board.is_nil()
            || item.is_nil()
            || target.is_nil()
            || self.board_id != board
            || self.item_id != item
            || self.target_post_id != target
            || self.item_revision < 1
            || roots.len() != 1
            || !shape
            || self
                .posts
                .iter()
                .map(|post| post.files.len())
                .sum::<usize>()
                > 200
            || invalid_posts(&self.posts, &roots)
        {
            Err(crate::EditError::Transport)
        } else {
            Ok(self)
        }
    }
}

fn invalid_posts(posts: &[ConversationPost], roots: &std::collections::HashSet<Uuid>) -> bool {
    use std::collections::{HashMap, HashSet};
    let mut ids = HashSet::new();
    let mut included_replies = HashMap::<Uuid, usize>::new();
    for post in posts {
        if let Some(parent) = post.parent_id {
            *included_replies.entry(parent).or_default() += 1;
        }
    }
    posts.iter().any(|p| {
        p.id.is_nil()
            || p.author_id.is_nil()
            || !matches!(p.body_format.as_str(), "markdown" | "html" | "editor")
            || {
                let mut mentions = HashSet::new();
                p.mention_ids
                    .iter()
                    .any(|id| id.is_empty() || !mentions.insert(id))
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
            || match p.parent_id {
                None => included_replies.get(&p.id).copied().unwrap_or(0) > p.reply_count as usize,
                Some(_) => p.reply_count != 0,
            }
            || {
                let mut kinds = HashSet::new();
                p.reactions
                    .iter()
                    .any(|r| r.kind.is_empty() || r.count == 0 || !kinds.insert(&r.kind))
            }
    })
}

impl ConversationPage {
    /// Reject a response for another record or an inconsistent page before it reaches the UI.
    pub fn checked(self, board: Uuid, item: Uuid, offset: u32) -> Result<Self, crate::EditError> {
        use std::collections::{HashMap, HashSet};
        let roots: HashSet<_> = self
            .posts
            .iter()
            .filter(|p| p.parent_id.is_none())
            .map(|p| p.id)
            .collect();
        let mut included_replies = HashMap::<Uuid, usize>::new();
        for post in &self.posts {
            if let Some(parent) = post.parent_id {
                *included_replies.entry(parent).or_default() += 1;
            }
        }
        let expected = self.total_count.saturating_sub(offset).min(POST_PAGE_SIZE) as usize;
        let invalid = self.board_id != board
            || self.item_id != item
            || self.offset != offset
            || board.is_nil()
            || item.is_nil()
            || self.item_revision < 1
            || {
                let mut targets = HashSet::new();
                self.mention_targets.iter().any(|target| {
                    target.id.is_empty()
                        || target.label.is_empty()
                        || !matches!(
                            target.kind.as_str(),
                            "person" | "team" | "imported" | "imported_team" | "pal"
                        )
                        || !targets.insert(&target.id)
                })
            }
            || roots.len() != expected
            || included_replies
                .values()
                .any(|count| *count > POST_PAGE_SIZE as usize)
            || self.has_more
                != (u64::from(offset) + u64::from(POST_PAGE_SIZE) < u64::from(self.total_count))
            || invalid_posts(&self.posts, &roots);
        if invalid {
            Err(crate::EditError::Transport)
        } else {
            Ok(self)
        }
    }
}

impl ConversationReplies {
    /// Reject a reply page for another root or one that is not the complete bounded slice.
    pub fn checked(
        self,
        board: Uuid,
        item: Uuid,
        root: Uuid,
        offset: u32,
    ) -> Result<Self, crate::EditError> {
        use std::collections::HashSet;
        let roots = HashSet::from([root]);
        let expected = if offset >= self.reply_count {
            0
        } else {
            (self.reply_count - offset).min(POST_PAGE_SIZE) as usize
        };
        let invalid = board.is_nil()
            || item.is_nil()
            || root.is_nil()
            || self.board_id != board
            || self.item_id != item
            || self.root_id != root
            || self.item_revision < 1
            || self.offset != offset
            || offset > 100_000
            || !offset.is_multiple_of(POST_PAGE_SIZE)
            || self.posts.len() != expected
            || self.posts.iter().any(|post| post.parent_id != Some(root))
            || self.has_more
                != (u64::from(offset) + (self.posts.len() as u64) < u64::from(self.reply_count))
            || invalid_posts(&self.posts, &roots);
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
    pub attachments: Vec<PostAttachment>,
}

impl SavePost {
    pub fn validate(&self) -> Result<(), crate::EditError> {
        use std::collections::HashSet;
        if self.body.encode_utf16().count() > POST_BODY_LIMIT {
            return Err(crate::EditError::PostContent(PostContentError::SourceLimit));
        }
        if !matches!(self.body_format.as_str(), "markdown" | "html" | "editor") {
            return Err(crate::EditError::PostContent(PostContentError::Format));
        }
        let mut files = HashSet::new();
        if self.id.is_nil()
            || self.item_revision < 1
            || self
                .parent_id
                .is_some_and(|id| id.is_nil() || id == self.id)
            || self.body.contains('\0')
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
    pub fn post_seen(&self, request: PostSeenRequest) -> Result<PostSeenPage, crate::EditError> {
        self.gql_as(
            "POST",
            "/navigation/conversations/seen",
            Some(serde_json::json!(request)),
        )
        .map(|(page, _)| page)
    }
    pub fn workspace_chats(
        &self,
        skip: i32,
        take: i32,
        search: String,
    ) -> Result<WorkspaceChatPage, crate::EditError> {
        let variables = serde_json::json!({"skip": skip, "take": take, "search": search});
        self.gql_as("POST", "/navigation/chats/list", Some(variables))
            .map(|(page, _)| page)
    }

    pub fn workspace_chat(
        &self,
        workspace: Uuid,
        before: Option<i32>,
        take: i32,
    ) -> Result<WorkspaceChatDetail, crate::EditError> {
        let variables =
            serde_json::json!({"workspaceId": workspace, "beforeSequence": before, "take": take});
        self.gql_as("POST", "/navigation/chats/read", Some(variables))
            .map(|(page, _)| page)
    }

    pub fn send_workspace_chat_message(
        &self,
        workspace: Uuid,
        client_id: Uuid,
        text: String,
    ) -> Result<WorkspaceChatMessage, crate::EditError> {
        let variables = serde_json::json!({"workspaceId": workspace, "clientMessageId": client_id, "text": text});
        self.gql_as("POST", "/navigation/chats/send", Some(variables))
            .map(|(page, _)| page)
    }

    pub fn delete_workspace_chat_message(
        &self,
        workspace: Uuid,
        message: Uuid,
    ) -> Result<WorkspaceChatMessage, crate::EditError> {
        let variables = serde_json::json!({"workspaceId": workspace, "messageId": message});
        self.gql_as("POST", "/navigation/chats/delete", Some(variables))
            .map(|(page, _)| page)
    }

    pub fn read_linked_update(
        &self,
        board: Uuid,
        item: Uuid,
        post: Uuid,
    ) -> Result<LinkedUpdate, crate::EditError> {
        if board.is_nil() || item.is_nil() || post.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        let (linked, _): (LinkedUpdate, _) = self.gql_as(
            "GET",
            &format!("/navigation/conversations/{board}/{item}/linked?post_id={post}"),
            None,
        )?;
        linked.checked(board, item, post)
    }
    pub fn item_update_email(&self, board: Uuid, item: Uuid) -> Result<String, crate::EditError> {
        let (address, _): (String, _) = self.gql_as(
            "POST",
            &format!("/navigation/conversations/{board}/{item}/email"),
            None,
        )?;
        Ok(address)
    }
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
    pub fn read_conversation_replies(
        &self,
        board: Uuid,
        item: Uuid,
        root: Uuid,
        offset: u32,
    ) -> Result<ConversationReplies, crate::EditError> {
        if board.is_nil() || item.is_nil() || root.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        let (replies, _): (ConversationReplies, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/conversations/{board}/{item}/replies?root_id={root}&offset={offset}"
            ),
            None,
        )?;
        replies.checked(board, item, root, offset)
    }
    fn upload_post<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        input: &impl Serialize,
        progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Result<T, crate::EditError> {
        let (call, body) = crate::gql::post_upload(path, input)?;
        let mut upload = PostUpload {
            bytes: body.as_bytes(),
            sent: 0,
            progress: &progress,
        };
        let reply = crate::decode(
            self.authorize(self.http.post(format!("{}/graphql", self.origin())))
                .header("Content-Type", "application/json")
                .header("Content-Length", body.len().to_string())
                .send(ureq::SendBody::from_reader(&mut upload)),
        )?;
        crate::gql::decode(&call, &reply).map(|(result, _)| result)
    }

    pub fn schedule_post_with_progress(
        &self,
        board: Uuid,
        item: Uuid,
        input: crate::SchedulePostInput,
        progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Result<crate::ScheduledPost, crate::EditError> {
        if board.is_nil() || item.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        input.validate()?;
        let post: crate::ScheduledPost = self.upload_post(
            &format!("/navigation/conversations/{board}/{item}/scheduled"),
            &input,
            progress,
        )?;
        post.checked(item, input.id)
    }

    pub fn save_post_with_progress(
        &self,
        board: Uuid,
        item: Uuid,
        input: &SavePost,
        progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Result<ConversationPage, crate::EditError> {
        input.validate()?;
        let page: ConversationPage = self.upload_post(
            &format!("/navigation/conversations/{board}/{item}"),
            input,
            progress,
        )?;
        page.checked(board, item, 0)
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

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn post_upload_cancellation_prevents_the_last_chunk() {
        use std::io::{ErrorKind, Read};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let progress = AtomicUsize::new(0);
        let mut upload = PostUpload {
            bytes: b"abcdef",
            sent: 0,
            progress: &progress,
        };
        let mut chunk = [0; 3];
        upload.read_exact(&mut chunk).unwrap();
        assert_eq!(&chunk, b"abc");
        assert_eq!(progress.swap(usize::MAX, Ordering::AcqRel), 50);
        assert_eq!(
            upload.read(&mut chunk).unwrap_err().kind(),
            ErrorKind::ConnectionAborted
        );
        assert_eq!(upload.sent, 3);
        assert_eq!(progress.load(Ordering::Acquire), usize::MAX);
    }

    #[test]
    fn linked_update_rejects_wrong_context_and_unbounded_or_orphan_reply_results() {
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let root = ConversationPost {
            id: Uuid::from_u128(3),
            parent_id: None,
            author_id: Uuid::from_u128(4),
            author_name: "Author".into(),
            body: "Root".into(),
            html: None,
            body_format: "markdown".into(),
            mention_ids: vec![],
            files: vec![],
            created_at: "2026-12-13T00:00:00Z".into(),
            edited: false,
            pinned: false,
            reply_count: 1,
            can_edit: true,
            historical: false,
            reactions: vec![],
        };
        let mut reply = root.clone();
        reply.id = Uuid::from_u128(5);
        reply.parent_id = Some(root.id);
        reply.body = "Linked reply".into();
        reply.reply_count = 0;
        let linked = LinkedUpdate {
            board_id: board,
            item_id: item,
            item_revision: 1,
            target_post_id: reply.id,
            posts: vec![root.clone(), reply.clone()],
        };
        assert!(linked.clone().checked(board, item, reply.id).is_ok());
        assert_eq!(
            linked.clone().checked(board, Uuid::from_u128(6), reply.id),
            Err(crate::EditError::Transport)
        );
        let mut invalid = linked.clone();
        invalid.posts.remove(0);
        assert_eq!(
            invalid.checked(board, item, reply.id),
            Err(crate::EditError::Transport)
        );
        let mut invalid = linked;
        let mut sibling = reply.clone();
        sibling.id = Uuid::from_u128(7);
        invalid.posts.push(sibling);
        assert_eq!(
            invalid.checked(board, item, reply.id),
            Err(crate::EditError::Transport)
        );
        let root_link = LinkedUpdate {
            board_id: board,
            item_id: item,
            item_revision: 1,
            target_post_id: root.id,
            posts: vec![root.clone()],
        };
        assert!(root_link.checked(board, item, root.id).is_ok());
    }

    #[test]
    fn reply_pages_accept_bounded_slices_and_reject_inconsistent_results() {
        let board = Uuid::from_u128(11);
        let item = Uuid::from_u128(12);
        let root = Uuid::from_u128(13);
        let make = |id, parent_id, reply_count| ConversationPost {
            id,
            parent_id,
            author_id: Uuid::from_u128(14),
            author_name: "Author".into(),
            body: "Post".into(),
            html: Some("<p>Post</p>".into()),
            body_format: "markdown".into(),
            mention_ids: vec![],
            files: vec![],
            created_at: "2026-12-13T00:00:00Z".into(),
            edited: false,
            pinned: false,
            reply_count,
            can_edit: true,
            historical: false,
            reactions: vec![],
        };
        let replies = || {
            (0..100)
                .map(|n| make(Uuid::from_u128(1_000 + n), Some(root), 0))
                .collect::<Vec<_>>()
        };
        let full = ConversationPage {
            board_id: board,
            item_id: item,
            item_revision: 5,
            total_count: 1,
            offset: 0,
            has_more: false,
            can_write: true,
            mention_targets: vec![],
            posts: std::iter::once(make(root, None, 205))
                .chain(replies())
                .collect(),
        };
        assert!(full.clone().checked(board, item, 0).is_ok());
        let mut short = full.clone();
        short.posts[0].reply_count = 99;
        assert_eq!(
            short.checked(board, item, 0),
            Err(crate::EditError::Transport)
        );
        let mut reply_count = full.clone();
        reply_count.posts[1].reply_count = 1;
        assert_eq!(
            reply_count.checked(board, item, 0),
            Err(crate::EditError::Transport)
        );
        let mut over_page = full;
        over_page
            .posts
            .push(make(Uuid::from_u128(2_000), Some(root), 0));
        assert_eq!(
            over_page.checked(board, item, 0),
            Err(crate::EditError::Transport)
        );

        let first = ConversationReplies {
            board_id: board,
            item_id: item,
            item_revision: 5,
            root_id: root,
            reply_count: 205,
            offset: 0,
            has_more: true,
            posts: replies(),
        };
        assert!(first.clone().checked(board, item, root, 0).is_ok());
        let last = ConversationReplies {
            posts: (0..5)
                .map(|n| make(Uuid::from_u128(3_000 + n), Some(root), 0))
                .collect(),
            offset: 200,
            has_more: false,
            ..first.clone()
        };
        assert!(last.clone().checked(board, item, root, 200).is_ok());
        for invalid in [
            ConversationReplies {
                item_revision: 0,
                ..first.clone()
            },
            ConversationReplies {
                root_id: Uuid::from_u128(99),
                ..first.clone()
            },
            ConversationReplies {
                has_more: false,
                ..first.clone()
            },
            ConversationReplies {
                posts: {
                    let mut posts = first.posts.clone();
                    posts.pop();
                    posts
                },
                ..first.clone()
            },
            ConversationReplies {
                posts: {
                    let mut posts = first.posts.clone();
                    posts[0].parent_id = Some(Uuid::from_u128(99));
                    posts
                },
                ..first.clone()
            },
        ] {
            assert_eq!(
                invalid.checked(board, item, root, 0),
                Err(crate::EditError::Transport)
            );
        }
        assert_eq!(
            first.clone().checked(board, item, root, 50),
            Err(crate::EditError::Transport)
        );
        assert_eq!(
            first.checked(Uuid::nil(), item, root, 0),
            Err(crate::EditError::Transport)
        );
    }

    #[test]
    fn composer_validation_keeps_reference_file_limits_and_rejects_ambiguous_mentions() {
        let mut post = SavePost {
            id: Uuid::from_u128(1),
            parent_id: None,
            item_revision: 1,
            body: "<p></p>".into(),
            body_format: "editor".into(),
            attachments: Vec::new(),
        };
        for id in 2..7 {
            post.attachments.push(PostAttachment {
                id: Uuid::from_u128(id),
                name: "file.bin".into(),
                content: vec![255; 11 * 1024 * 1024],
            });
        }
        assert!(
            post.validate().is_ok(),
            "attachments above the former per-file and total limits are supported"
        );
        for id in 7..23 {
            post.attachments.push(PostAttachment {
                id: Uuid::from_u128(id),
                name: "overflow.bin".into(),
                content: vec![1],
            });
        }
        assert_eq!(post.validate(), Err(crate::EditError::InvalidDraft));
        post.attachments.clear();
        post.attachments.push(PostAttachment {
            id: Uuid::from_u128(2),
            name: "empty.bin".into(),
            content: Vec::new(),
        });
        assert_eq!(post.validate(), Err(crate::EditError::InvalidDraft));
        post.attachments.clear();
        post.body_format = "unknown".into();
        assert_eq!(
            post.validate(),
            Err(crate::EditError::PostContent(PostContentError::Format))
        );
    }
}
