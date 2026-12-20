use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn read_scheduled_updates(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<ScheduledPostPage, crate::EditError> {
        let (page, _): (ScheduledPostPage, _) =
            self.send_op(ops::scheduled::read_scheduled_updates(board, item, offset)?)?;
        page.checked(item)
    }

    pub fn cancel_scheduled_post(
        &self,
        board: Uuid,
        item: Uuid,
        id: Uuid,
        revision: u32,
    ) -> Result<ScheduledPost, crate::EditError> {
        let (post, _): (ScheduledPost, _) =
            self.send_op(ops::scheduled::cancel(board, item, id, revision)?)?;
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
        let (post, _): (ScheduledPost, _) = self.send_op(ops::scheduled::retry(
            board,
            item,
            id,
            revision,
            scheduled_at,
        )?)?;
        post.checked(item, id)
    }

    pub fn publish_scheduled_post(
        &self,
        board: Uuid,
        item: Uuid,
        id: Uuid,
        revision: u32,
    ) -> Result<ScheduledPost, crate::EditError> {
        let (post, _): (ScheduledPost, _) =
            self.send_op(ops::scheduled::publish(board, item, id, revision)?)?;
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
        let (post, _): (ScheduledPost, _) = self.send_op(ops::scheduled::edit(
            board,
            item,
            id,
            expected_revision,
            html,
            format,
        )?)?;
        post.checked(item, id)
    }

    pub fn schedule_post(
        &self,
        board: Uuid,
        item: Uuid,
        input: SchedulePostInput,
    ) -> Result<ScheduledPost, crate::EditError> {
        let (post, _): (ScheduledPost, _) =
            self.send_op(ops::scheduled::schedule_post(board, item, &input)?)?;
        post.checked(item, input.id)
    }
}
