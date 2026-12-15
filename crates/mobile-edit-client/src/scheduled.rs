//! Durable scheduled item updates: pending/failed management and rich authoring.
use crate::{FileEntry, PostAttachment};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const SCHEDULED_PAGE_SIZE: usize = 50;
pub const SCHEDULED_POST_FORMAT: &str = "html";

fn default_format() -> String {
    SCHEDULED_POST_FORMAT.into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduledPostState {
    Pending,
    Published,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledPost {
    pub id: Uuid,
    pub item_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub author_id: Uuid,
    pub html: String,
    pub body_source: String,
    pub body_format: String,
    pub scheduled_at: String,
    pub state: ScheduledPostState,
    pub revision: u32,
    pub created_at: String,
    pub published_at: Option<String>,
    pub next_attempt_at: Option<String>,
    pub attempts: u32,
    pub automatic_attempts: u32,
    pub error: Option<String>,
    #[serde(default)]
    pub files: Vec<FileEntry>,
}

impl ScheduledPost {
    pub fn checked(self, item: Uuid, id: Uuid) -> Result<Self, crate::EditError> {
        if self.id.is_nil()
            || self.id != id
            || self.item_id != item
            || self.author_id.is_nil()
            || self.revision == 0
            || self.scheduled_at.is_empty()
            || self.created_at.is_empty()
            || self.files.len() > 1
            || self
                .files
                .iter()
                .any(|file| file.clone().checked().is_err() || file.post_id != Some(self.id))
        {
            Err(crate::EditError::Transport)
        } else {
            Ok(self)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledPostPage {
    pub posts: Vec<ScheduledPost>,
    pub has_more: bool,
}

impl ScheduledPostPage {
    pub fn checked(self, item: Uuid) -> Result<Self, crate::EditError> {
        if self.posts.len() > SCHEDULED_PAGE_SIZE
            || (self.has_more && self.posts.len() != SCHEDULED_PAGE_SIZE)
            || self.posts.iter().any(|post| {
                post.id.is_nil()
                    || post.item_id != item
                    || post.revision == 0
                    || post.scheduled_at.is_empty()
                    || post.created_at.is_empty()
                    || !matches!(
                        post.state,
                        ScheduledPostState::Pending | ScheduledPostState::Failed
                    )
            })
        {
            Err(crate::EditError::Transport)
        } else {
            Ok(self)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulePostInput {
    pub id: Uuid,
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    pub expected_revision: i64,
    pub html: String,
    #[serde(default = "default_format")]
    pub format: String,
    pub scheduled_at: String,
    #[serde(default)]
    pub attachments: Vec<PostAttachment>,
}

impl SchedulePostInput {
    pub fn validate(&self) -> Result<(), crate::EditError> {
        if self.id.is_nil()
            || self
                .parent_id
                .is_some_and(|parent| parent.is_nil() || parent == self.id)
            || self.expected_revision < 1
            || self.scheduled_at.trim().is_empty()
            || self.attachments.len() > 1
            || self.attachments.iter().any(|file| {
                file.id.is_nil()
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

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn read_scheduled_updates(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<ScheduledPostPage, crate::EditError> {
        if board.is_nil() || item.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        let (page, _): (ScheduledPostPage, _) = self.gql_as(
            "GET",
            &format!("/navigation/conversations/{board}/{item}/scheduled?offset={offset}"),
            None,
        )?;
        page.checked(item)
    }

    pub fn cancel_scheduled_post(
        &self,
        board: Uuid,
        item: Uuid,
        id: Uuid,
        revision: u32,
    ) -> Result<ScheduledPost, crate::EditError> {
        if board.is_nil() || item.is_nil() || id.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        let (post, _): (ScheduledPost, _) = self.gql_as(
            "POST",
            &format!("/navigation/conversations/{board}/{item}/scheduled/cancel"),
            Some(serde_json::json!({"id": id, "revision": revision})),
        )?;
        post.checked(item, id)
    }

    pub fn retry_scheduled_post(
        &self,
        board: Uuid,
        item: Uuid,
        id: Uuid,
        revision: u32,
        scheduled_at: String,
    ) -> Result<ScheduledPost, crate::EditError> {
        if board.is_nil() || item.is_nil() || id.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        let (post, _): (ScheduledPost, _) = self.gql_as(
            "POST",
            &format!("/navigation/conversations/{board}/{item}/scheduled/retry"),
            Some(serde_json::json!({
                "id": id, "revision": revision, "scheduled_at": scheduled_at
            })),
        )?;
        post.checked(item, id)
    }

    pub fn publish_scheduled_post(
        &self,
        board: Uuid,
        item: Uuid,
        id: Uuid,
        revision: u32,
    ) -> Result<ScheduledPost, crate::EditError> {
        if board.is_nil() || item.is_nil() || id.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        let (post, _): (ScheduledPost, _) = self.gql_as(
            "POST",
            &format!("/navigation/conversations/{board}/{item}/scheduled/publish"),
            Some(serde_json::json!({"id": id, "revision": revision})),
        )?;
        post.checked(item, id)
    }

    pub fn edit_scheduled_post(
        &self,
        board: Uuid,
        item: Uuid,
        id: Uuid,
        expected_revision: u32,
        html: String,
        format: String,
    ) -> Result<ScheduledPost, crate::EditError> {
        if board.is_nil() || item.is_nil() || id.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        let (post, _): (ScheduledPost, _) = self.gql_as(
            "POST",
            &format!("/navigation/conversations/{board}/{item}/scheduled/edit"),
            Some(serde_json::json!({
                "id": id, "expected_revision": expected_revision, "html": html, "format": format
            })),
        )?;
        post.checked(item, id)
    }

    pub fn schedule_post(
        &self,
        board: Uuid,
        item: Uuid,
        input: SchedulePostInput,
    ) -> Result<ScheduledPost, crate::EditError> {
        if board.is_nil() || item.is_nil() {
            return Err(crate::EditError::InvalidDraft);
        }
        input.validate()?;
        let (post, _): (ScheduledPost, _) = self.gql_as(
            "POST",
            &format!("/navigation/conversations/{board}/{item}/scheduled"),
            Some(serde_json::to_value(&input).map_err(|_| crate::EditError::InvalidDraft)?),
        )?;
        post.checked(item, input.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(item: Uuid, state: ScheduledPostState) -> ScheduledPost {
        ScheduledPost {
            id: Uuid::from_u128(3),
            item_id: item,
            parent_id: None,
            author_id: Uuid::from_u128(4),
            html: "<p>Hi</p>".into(),
            body_source: "<p>Hi</p>".into(),
            body_format: "html".into(),
            scheduled_at: "2026-12-17T00:00:00.000000Z".into(),
            state,
            revision: 1,
            created_at: "2026-12-16T00:00:00.000000Z".into(),
            published_at: None,
            next_attempt_at: Some("2026-12-17T00:00:00.000000Z".into()),
            attempts: 0,
            automatic_attempts: 0,
            error: None,
            files: Vec::new(),
        }
    }

    #[test]
    fn scheduled_pages_and_inputs_validate_and_states_are_lowercase() {
        let item = Uuid::from_u128(2);
        let pending = post(item, ScheduledPostState::Pending);
        let page = ScheduledPostPage {
            posts: vec![pending.clone()],
            has_more: false,
        };
        assert!(page.clone().checked(item).is_ok());
        assert_eq!(
            page.clone().checked(Uuid::from_u128(9)),
            Err(crate::EditError::Transport)
        );
        assert_eq!(
            ScheduledPostPage {
                posts: vec![post(item, ScheduledPostState::Published)],
                has_more: false,
            }
            .checked(item),
            Err(crate::EditError::Transport)
        );
        assert_eq!(
            ScheduledPostPage {
                posts: vec![pending],
                has_more: true,
            }
            .checked(item),
            Err(crate::EditError::Transport)
        );
        for (name, state) in [
            ("pending", ScheduledPostState::Pending),
            ("published", ScheduledPostState::Published),
            ("cancelled", ScheduledPostState::Cancelled),
            ("failed", ScheduledPostState::Failed),
        ] {
            let value: ScheduledPostState =
                serde_json::from_value(serde_json::json!(name)).unwrap();
            assert_eq!(value, state);
        }
        let input: SchedulePostInput = serde_json::from_value(serde_json::json!({
            "id": Uuid::from_u128(5),
            "parent_id": null,
            "expected_revision": 1,
            "html": "<p>Hi</p>",
            "scheduled_at": "2026-12-17T00:00:00Z"
            ,"attachments": []
        }))
        .unwrap();
        assert_eq!(input.format, SCHEDULED_POST_FORMAT);
        assert!(input.validate().is_ok());
        assert_eq!(
            SchedulePostInput {
                expected_revision: 0,
                ..input
            }
            .validate(),
            Err(crate::EditError::InvalidDraft)
        );
    }
}
