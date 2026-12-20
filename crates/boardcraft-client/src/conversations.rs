//! Native upload progress and item-update transport.
use crate::*;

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

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn post_seen(&self, request: PostSeenRequest) -> Result<PostSeenPage, crate::EditError> {
        self.send_op(ops::conversations::post_seen(&request)?)
            .map(|(page, _)| page)
    }
    pub fn workspace_chats(
        &self,
        skip: i32,
        take: i32,
        search: String,
    ) -> Result<WorkspaceChatPage, crate::EditError> {
        self.send_op(ops::conversations::workspace_chats(skip, take, search)?)
            .map(|(page, _)| page)
    }

    pub fn workspace_chat(
        &self,
        workspace: Uuid,
        before: Option<i32>,
        take: i32,
    ) -> Result<WorkspaceChatDetail, crate::EditError> {
        self.send_op(ops::conversations::workspace_chat(workspace, before, take)?)
            .map(|(page, _)| page)
    }

    pub fn send_workspace_chat_message(
        &self,
        workspace: Uuid,
        client_id: Uuid,
        text: String,
    ) -> Result<WorkspaceChatMessage, crate::EditError> {
        self.send_op(ops::conversations::send_workspace_chat_message(
            workspace, client_id, text,
        )?)
        .map(|(page, _)| page)
    }

    pub fn delete_workspace_chat_message(
        &self,
        workspace: Uuid,
        message: Uuid,
    ) -> Result<WorkspaceChatMessage, crate::EditError> {
        self.send_op(ops::conversations::delete_workspace_chat_message(
            workspace, message,
        )?)
        .map(|(page, _)| page)
    }

    pub fn read_linked_update(
        &self,
        board: Uuid,
        item: Uuid,
        post: Uuid,
    ) -> Result<LinkedUpdate, crate::EditError> {
        let (linked, _): (LinkedUpdate, _) =
            self.send_op(ops::conversations::read_linked_update(board, item, post)?)?;
        linked.checked(board, item, post)
    }
    pub fn item_update_email(&self, board: Uuid, item: Uuid) -> Result<String, crate::EditError> {
        self.send_op_value(ops::conversations::item_update_email(board, item)?)
    }
    pub fn read_conversation(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
    ) -> Result<ConversationPage, crate::EditError> {
        let (page, _): (ConversationPage, _) =
            self.send_op(ops::conversations::read_conversation(board, item, offset)?)?;
        page.checked(board, item, offset)
    }
    pub fn read_conversation_replies(
        &self,
        board: Uuid,
        item: Uuid,
        root: Uuid,
        offset: u32,
    ) -> Result<ConversationReplies, crate::EditError> {
        let (replies, _): (ConversationReplies, _) = self.send_op(
            ops::conversations::read_conversation_replies(board, item, root, offset)?,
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
        let path = ops::scheduled::schedule_post_path(board, item, &input)?;
        let post: crate::ScheduledPost = self.upload_post(&path, &input, progress)?;
        post.checked(item, input.id)
    }

    pub fn save_post_with_progress(
        &self,
        board: Uuid,
        item: Uuid,
        input: &SavePost,
        progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Result<ConversationPage, crate::EditError> {
        let path = ops::conversations::save_post_upload_path(board, item, input)?;
        let page: ConversationPage = self.upload_post(&path, input, progress)?;
        page.checked(board, item, 0)
    }
    pub fn save_post(
        &self,
        board: Uuid,
        item: Uuid,
        input: &SavePost,
    ) -> Result<ConversationPage, crate::EditError> {
        let (page, _): (ConversationPage, _) =
            self.send_op(ops::conversations::save_post(board, item, input)?)?;
        page.checked(board, item, 0)
    }
    pub fn change_post(
        &self,
        board: Uuid,
        item: Uuid,
        input: &ChangePost,
    ) -> Result<ConversationPage, crate::EditError> {
        let (page, _): (ConversationPage, _) =
            self.send_op(ops::conversations::change_post(board, item, input)?)?;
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
}
