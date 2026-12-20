//! Scheduled update wire adapter. Durable persistence and its rules live in
//! `boardcraft_board::scheduled_updates`; this module only maps the board
//! records to the API's wire types and delegates each operation.
use boardcraft_api::{
    FileEntry, SchedulePostInput, ScheduledPost, ScheduledPostPage, ScheduledPostState,
};
use boardcraft_board::scheduled_updates::{
    self as scheduled, NewScheduledUpdate, ScheduledState, ScheduledUpdate, ScheduledUpdatePage,
};
use boardcraft_board::store::conversations::ConversationError;
use postgres::{Client, Transaction};
use uuid::Uuid;

fn present(post: ScheduledUpdate) -> ScheduledPost {
    let files = match (
        post.file_id,
        post.file_name,
        post.file_size,
        post.file_content_type,
    ) {
        (Some(file_id), Some(name), Some(size), Some(content_type)) if size > 0 => {
            vec![FileEntry::new(
                file_id,
                name,
                size as u64,
                content_type,
                post.author_id,
                post.created_at.clone(),
                Some(post.id),
                false,
            )]
        }
        _ => Vec::new(),
    };
    ScheduledPost {
        id: post.id,
        item_id: post.item_id,
        parent_id: post.parent_id,
        author_id: post.author_id,
        html: post.html,
        body_source: post.body_source,
        body_format: post.body_format,
        scheduled_at: post.scheduled_at,
        state: match post.state {
            ScheduledState::Pending => ScheduledPostState::Pending,
            ScheduledState::Published => ScheduledPostState::Published,
            ScheduledState::Cancelled => ScheduledPostState::Cancelled,
            ScheduledState::Failed => ScheduledPostState::Failed,
        },
        revision: post.revision,
        created_at: post.created_at,
        published_at: post.published_at,
        next_attempt_at: post.next_attempt_at,
        attempts: post.attempts,
        automatic_attempts: post.automatic_attempts,
        error: post.error,
        files,
    }
}

fn page(page: ScheduledUpdatePage) -> ScheduledPostPage {
    ScheduledPostPage {
        posts: page.posts.into_iter().map(present).collect(),
        has_more: page.has_more,
    }
}

pub fn read_one(db: &mut Client, id: Uuid) -> Result<ScheduledPost, postgres::Error> {
    scheduled::read_one(db, id).map(present)
}

pub fn list(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    actor: Uuid,
    owner: bool,
    offset: u32,
) -> Result<ScheduledPostPage, ConversationError> {
    scheduled::list(tx, board, item, actor, owner, offset).map(page)
}

pub fn schedule_rich(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    author: Uuid,
    input: &SchedulePostInput,
) -> Result<ScheduledPost, ConversationError> {
    let input = NewScheduledUpdate {
        id: input.id,
        parent_id: input.parent_id,
        expected_revision: input.expected_revision,
        html: input.html.clone(),
        format: input.format.clone(),
        scheduled_at: input.scheduled_at.clone(),
        attachments: input
            .attachments
            .iter()
            .map(
                |file| boardcraft_board::store::conversations::PostAttachment {
                    id: file.id,
                    name: file.name.clone(),
                    content: file.content.clone(),
                },
            )
            .collect(),
    };
    scheduled::schedule_rich(tx, board, item, author, &input).map(present)
}

pub fn cancel(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: i32,
    actor: Uuid,
    owner: bool,
) -> Result<ScheduledPost, ConversationError> {
    scheduled::cancel(tx, board, item, id, revision, actor, owner).map(present)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Retry carries the explicit transaction, schedule target, author and access scope"
)]
pub fn retry(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: i32,
    scheduled_at: &str,
    actor: Uuid,
    owner: bool,
) -> Result<ScheduledPost, ConversationError> {
    scheduled::retry(tx, board, item, id, revision, scheduled_at, actor, owner).map(present)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Edit carries the explicit transaction, schedule target, content and access scope"
)]
pub fn edit(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    expected_revision: i32,
    html: &str,
    format: &str,
    actor: Uuid,
    owner: bool,
) -> Result<ScheduledPost, ConversationError> {
    scheduled::edit(
        tx,
        board,
        item,
        id,
        expected_revision,
        html,
        format,
        actor,
        owner,
    )
    .map(present)
}

/// Make a pending/failed row due without publishing it inside the caller's transaction.
pub fn prepare_publish_now(
    tx: &mut Transaction<'_>,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: i32,
    actor: Uuid,
    owner: bool,
) -> Result<(ScheduledPost, bool), ConversationError> {
    scheduled::prepare_publish_now(tx, board, item, id, revision, actor, owner)
        .map(|(post, due)| (present(post), due))
}

pub fn publish_due(db: &mut Client) -> Result<usize, postgres::Error> {
    scheduled::publish_due(db)
}

/// One lock, one post identity and one receipt commit together. The item must
/// still be active on the same board; a removed item fails permanently.
pub fn publish_one(db: &mut Client, id: Uuid) -> Result<bool, postgres::Error> {
    scheduled::publish_one(db, id)
}

/// Product entry point for "Post now" (delay 0) and a scheduled post. The job
/// claims the row at `next_attempt_at`; the intent is durable immediately.
pub fn schedule(
    tx: &mut Transaction<'_>,
    id: Uuid,
    board: Uuid,
    item: Uuid,
    author: Uuid,
    body: &str,
    delay_seconds: i32,
) -> Result<(), postgres::Error> {
    scheduled::schedule(tx, id, board, item, author, body, delay_seconds)
}
