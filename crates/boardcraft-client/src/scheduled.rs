use crate::*;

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
