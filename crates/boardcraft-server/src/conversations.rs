//! Authorized item update operations; HTTP and GraphQL call this same boundary.
use crate::{ApiError, ApiResult, access};
use boardcraft_board::{BoardId, ItemId, store::conversations as posts};
use boardcraft_client::{
    ChangePost, ConversationPage, ConversationPost, ConversationReplies, LinkedUpdate, PostAction,
    PostMentionTarget, PostReaction, SavePost, SchedulePostInput,
};
use postgres::Client;
use tiny_http::Method;
pub(crate) mod mail;

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &crate::realtime::Hub,
) -> ApiResult<ApiError> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<_> = path
        .strip_prefix("/navigation/conversations/")
        .ok_or(404u16)?
        .split('/')
        .collect();
    if !(2..=4).contains(&parts.len()) {
        return Err(404.into());
    }
    let board = parts[0].parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let item = parts[1].parse().ok().and_then(ItemId::new).ok_or(404u16)?;
    let write = req.method() == &Method::Post;
    let linked_read = req.method() == &Method::Get && parts.get(2) == Some(&"linked");
    let replies_read = req.method() == &Method::Get && parts.get(2) == Some(&"replies");
    let scheduled = parts.get(2) == Some(&"scheduled");
    if parts.len() == 4 && !scheduled {
        return Err(404.into());
    }
    let mut tx = db
        .build_transaction()
        .isolation_level(if linked_read || replies_read || (scheduled && !write) {
            postgres::IsolationLevel::RepeatableRead
        } else {
            postgres::IsolationLevel::ReadCommitted
        })
        .start()
        .map_err(|_| 503u16)?;
    let account = actor?.resolve(&mut tx)?;
    let can_write = access::authorize(
        &mut tx,
        &account,
        board,
        if write {
            access::Operation::SelectedWrite
        } else {
            access::Operation::SelectedRead
        },
    )?;
    let owner = account.role == boardcraft_account::Role::Owner;
    if scheduled {
        let action = parts.get(3).copied();
        let body = match (req.method(), action) {
            (Method::Get, None) => {
                let offset = match query_parameter(query, "offset") {
                    Some(value) => value.parse::<u32>().map_err(|_| 400u16)?,
                    None => 0,
                };
                let page = crate::scheduled_updates::list(
                    &mut tx,
                    board.as_uuid(),
                    item.as_uuid(),
                    account.id,
                    owner,
                    offset,
                )
                .map_err(error)?;
                serde_json::to_vec(&page).map_err(|_| 503u16)?
            }
            (Method::Post, None) => {
                let input: SchedulePostInput = crate::read_json_limit(req, 512 * 1024)?;
                let post = crate::scheduled_updates::schedule_rich(
                    &mut tx,
                    board.as_uuid(),
                    item.as_uuid(),
                    account.id,
                    &input,
                )
                .map_err(error)?;
                serde_json::to_vec(&post).map_err(|_| 503u16)?
            }
            (Method::Post, Some("cancel")) => {
                let input: ScheduledRevision = crate::read_json(req)?;
                let post = crate::scheduled_updates::cancel(
                    &mut tx,
                    board.as_uuid(),
                    item.as_uuid(),
                    input.id,
                    input.revision,
                    account.id,
                    owner,
                )
                .map_err(error)?;
                serde_json::to_vec(&post).map_err(|_| 503u16)?
            }
            (Method::Post, Some("retry")) => {
                let input: ScheduledRetry = crate::read_json(req)?;
                let post = crate::scheduled_updates::retry(
                    &mut tx,
                    board.as_uuid(),
                    item.as_uuid(),
                    input.id,
                    input.revision,
                    &input.scheduled_at,
                    account.id,
                    owner,
                )
                .map_err(error)?;
                serde_json::to_vec(&post).map_err(|_| 503u16)?
            }
            (Method::Post, Some("edit")) => {
                let input: ScheduledEdit = crate::read_json_limit(req, 512 * 1024)?;
                let post = crate::scheduled_updates::edit(
                    &mut tx,
                    board.as_uuid(),
                    item.as_uuid(),
                    input.id,
                    input.expected_revision,
                    &input.html,
                    &input.format,
                    account.id,
                    owner,
                )
                .map_err(error)?;
                serde_json::to_vec(&post).map_err(|_| 503u16)?
            }
            (Method::Post, Some("publish")) => {
                let input: ScheduledRevision = crate::read_json(req)?;
                let (post, due) = crate::scheduled_updates::prepare_publish_now(
                    &mut tx,
                    board.as_uuid(),
                    item.as_uuid(),
                    input.id,
                    input.revision,
                    account.id,
                    owner,
                )
                .map_err(error)?;
                tx.commit().map_err(|_| 503u16)?;
                let post = if due {
                    crate::scheduled_updates::publish_one(db, input.id).map_err(|_| 503u16)?;
                    crate::scheduled_updates::read_one(db, input.id).map_err(|_| 503u16)?
                } else {
                    post
                };
                return Ok((serde_json::to_vec(&post).map_err(|_| 503u16)?, None));
            }
            _ => return Err(404.into()),
        };
        tx.commit().map_err(|_| 503u16)?;
        return Ok((body, None));
    }
    if linked_read {
        let target = query
            .strip_prefix("post_id=")
            .filter(|value| !value.contains('&'))
            .and_then(|value| value.parse::<uuid::Uuid>().ok())
            .filter(|id| !id.is_nil())
            .ok_or(400u16)?;
        let linked = posts::read_linked(&mut tx, board, item, account.id, target).map_err(error)?;
        let body = serde_json::to_vec(&LinkedUpdate {
            board_id: board.as_uuid(),
            item_id: item.as_uuid(),
            target_post_id: target,
            item_revision: linked.item_revision,
            posts: present_posts(&mut tx, linked.posts, &account, can_write)?,
        })
        .map_err(|_| 503u16)?;
        tx.commit().map_err(|_| 503u16)?;
        return Ok((body, None));
    }
    if replies_read {
        let root = query_parameter(query, "root_id")
            .and_then(|value| value.parse::<uuid::Uuid>().ok())
            .filter(|id| !id.is_nil())
            .ok_or(400u16)?;
        let offset = query_parameter(query, "offset")
            .map(|value| value.parse::<u32>())
            .transpose()
            .map_err(|_| 400u16)?
            .unwrap_or(0);
        let replies =
            posts::read_replies(&mut tx, board, item, account.id, root, offset).map_err(error)?;
        let body = serde_json::to_vec(&ConversationReplies {
            board_id: board.as_uuid(),
            item_id: item.as_uuid(),
            item_revision: replies.item_revision,
            root_id: root,
            reply_count: replies.reply_count,
            offset: replies.offset,
            has_more: replies.has_more,
            posts: present_posts(&mut tx, replies.posts, &account, can_write)?,
        })
        .map_err(|_| 503u16)?;
        tx.commit().map_err(|_| 503u16)?;
        return Ok((body, None));
    }
    if req.method() == &Method::Post && parts.get(2) == Some(&"email") && query.is_empty() {
        let mail = hub
            .mail
            .as_ref()
            .ok_or(ApiError::IncomingItemEmailNotConfigured)?;
        let (actual, _, _) = mail::destination(&mut tx, item.as_uuid()).map_err(error)?;
        if actual != board {
            return Err(404.into());
        }
        let address = mail.address(item.as_uuid());
        tx.commit().map_err(|_| 503u16)?;
        return Ok((serde_json::to_vec(&address).map_err(|_| 503u16)?, None));
    }
    let offset = match (req.method(), parts.get(2).copied()) {
        (Method::Get, None) => {
            if query.is_empty() {
                0
            } else {
                query
                    .strip_prefix("offset=")
                    .filter(|s| !s.contains('&'))
                    .ok_or(400u16)?
                    .parse::<u32>()
                    .map_err(|_| 400u16)?
            }
        }
        (Method::Post, None) if query.is_empty() => {
            let input: SavePost = crate::read_json_limit(
                req,
                boardcraft_client::POST_ATTACHMENTS_LIMIT as u64 * 4 + 24 * 1024 * 1024,
            )?;
            input.validate().map_err(|error| match error {
                boardcraft_client::EditError::PostContent(reason) => {
                    use boardcraft_client::PostContentError as P;
                    use posts::content::RenderError as R;
                    ApiError::PostContent(match reason {
                        P::SourceLimit => R::SourceLimit,
                        P::RenderLimit => R::RenderLimit,
                        P::Format => R::Format,
                        P::Depth => R::Depth,
                        P::MentionUnavailable => R::MentionUnavailable,
                        P::InlineFileMissing => R::InlineFileMissing,
                        P::InlineFileElement => R::InlineFileElement,
                        P::InlineImageType => R::InlineImageType,
                        P::Empty => R::Empty,
                    })
                }
                _ => 422.into(),
            })?;
            posts::save(
                &mut tx,
                board,
                item,
                account.id,
                owner,
                &posts::SavePost {
                    id: input.id,
                    parent_id: input.parent_id,
                    item_revision: input.item_revision,
                    body: input.body,
                    body_format: input.body_format,
                    attachments: input
                        .attachments
                        .into_iter()
                        .map(|file| posts::PostAttachment {
                            id: file.id,
                            name: file.name,
                            content: file.content,
                        })
                        .collect(),
                },
            )
            .map_err(error)?;
            0
        }
        (Method::Post, Some("change")) if query.is_empty() => {
            let input: ChangePost = crate::read_json(req)?;
            let change = match (input.action, input.reaction) {
                (PostAction::Delete, None) => posts::Change::Delete,
                (PostAction::Pin, None) => posts::Change::Pin(input.value),
                (PostAction::React, Some(kind)) => posts::Change::React {
                    kind,
                    value: input.value,
                },
                _ => return Err(422.into()),
            };
            for file in posts::change(
                &mut tx,
                board,
                item,
                account.id,
                owner,
                input.id,
                input.item_revision,
                change,
            )
            .map_err(error)?
            {
                crate::job_workers::queue_file_purge(&mut tx, file).map_err(|_| 503u16)?;
            }
            0
        }
        _ => return Err(404.into()),
    };
    let page = posts::read(&mut tx, board, item, account.id, offset).map_err(error)?;
    let page = ConversationPage {
        board_id: board.as_uuid(),
        item_id: item.as_uuid(),
        item_revision: page.item_revision,
        total_count: page.total_count,
        offset: page.offset,
        has_more: page.has_more,
        can_write,
        mention_targets: page
            .mention_targets
            .into_iter()
            .map(|target| PostMentionTarget {
                id: target.id,
                label: target.label,
                kind: target.kind,
                can_mention: target.can_mention,
            })
            .collect(),
        posts: present_posts(&mut tx, page.posts, &account, can_write)?,
    };
    let body = serde_json::to_vec(&page).map_err(|_| 503u16)?;
    tx.commit().map_err(|_| 503u16)?;
    if write {
        hub.publish_board(
            db,
            boardcraft_client::ChangeKind::CellChanged,
            board.as_uuid(),
            item.as_uuid(),
        );
    }
    Ok((body, None))
}

pub(super) fn present_posts(
    tx: &mut postgres::Transaction<'_>,
    posts: Vec<posts::Post>,
    account: &boardcraft_account::Account,
    can_write: bool,
) -> Result<Vec<ConversationPost>, ApiError> {
    let authors: Vec<_> = posts.iter().map(|post| post.author_id).collect();
    let historical: Vec<_> = posts
        .iter()
        .filter(|post| post.historical)
        .map(|post| post.id)
        .collect();
    let source_names = if historical.is_empty() {
        Vec::new()
    } else {
        tx.query("SELECT update_id,author_name FROM account_import_posts WHERE update_id=ANY($1) AND author_name<>''", &[&historical]).map_err(|_|503u16)?
    };
    let names = tx
        .query(
            "SELECT id,username FROM accounts WHERE id=ANY($1)",
            &[&authors],
        )
        .map_err(|_| 503u16)?;
    let owner = account.role == boardcraft_account::Role::Owner;
    Ok(posts
        .into_iter()
        .map(|post| ConversationPost {
            historical: post.historical,
            id: post.id,
            parent_id: post.parent_id,
            author_id: post.author_id,
            author_name: if post.sent_via_email {
                "Sent via email".into()
            } else if let Some(row) = source_names
                .iter()
                .find(|row| row.get::<_, uuid::Uuid>(0) == post.id)
            {
                row.get(1)
            } else {
                names
                    .iter()
                    .find(|row| row.get::<_, uuid::Uuid>(0) == post.author_id)
                    .map(|row| row.get::<_, String>(1))
                    .unwrap_or_else(|| "Unknown user".into())
            },
            body: post.body,
            html: post.html,
            body_format: post.body_format,
            mention_ids: post.mention_ids,
            files: post
                .files
                .into_iter()
                .map(|file| crate::files::item_entry(file, account.id, owner, can_write))
                .collect(),
            created_at: post.created_at,
            edited: post.edited,
            pinned: post.pinned,
            reply_count: post.reply_count,
            can_edit: can_write && !post.historical && (owner || post.author_id == account.id),
            reactions: post
                .reactions
                .into_iter()
                .map(|reaction| PostReaction {
                    people: reaction.people,
                    kind: reaction.kind,
                    count: reaction.count,
                    selected: reaction.selected,
                })
                .collect(),
        })
        .collect())
}

fn query_parameter<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduledRevision {
    id: uuid::Uuid,
    revision: i32,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduledRetry {
    id: uuid::Uuid,
    revision: i32,
    scheduled_at: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduledEdit {
    id: uuid::Uuid,
    expected_revision: i32,
    html: String,
    format: String,
}

fn error(error: posts::ConversationError) -> ApiError {
    match error {
        posts::ConversationError::Missing => 404.into(),
        posts::ConversationError::Invalid => 422.into(),
        posts::ConversationError::Forbidden => 403.into(),
        posts::ConversationError::Conflict => 409.into(),
        posts::ConversationError::Content(error) => ApiError::PostContent(error),
        posts::ConversationError::Database(error) => {
            log::error!("conversation storage sqlstate={:?}", error.code());
            503.into()
        }
    }
}
