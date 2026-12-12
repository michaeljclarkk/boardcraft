//! Authorized item update operations; HTTP and GraphQL call this same boundary.
use crate::{ApiError, ApiResult, access};
use boardcraft_board::{BoardId, ItemId, store::conversations as posts};
use boardcraft_mobile_edit_client::{
    ChangePost, ConversationPage, ConversationPost, PostAction, PostReaction, SavePost,
};
use postgres::Client;
use tiny_http::Method;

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
    if !(2..=3).contains(&parts.len()) {
        return Err(404.into());
    }
    let board = parts[0].parse().ok().and_then(BoardId::new).ok_or(404u16)?;
    let item = parts[1].parse().ok().and_then(ItemId::new).ok_or(404u16)?;
    let write = req.method() == &Method::Post;
    let mut tx = db.transaction().map_err(|_| 503u16)?;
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
            let input: SavePost = crate::read_json_limit(req, 700_000)?;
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
    let authors: Vec<_> = page.posts.iter().map(|post| post.author_id).collect();
    let names = tx
        .query(
            "SELECT id,username FROM accounts WHERE id=ANY($1)",
            &[&authors],
        )
        .map_err(|_| 503u16)?;
    let page = ConversationPage {
        board_id: board.as_uuid(),
        item_id: item.as_uuid(),
        item_revision: page.item_revision,
        total_count: page.total_count,
        offset: page.offset,
        has_more: page.has_more,
        can_write,
        posts: page
            .posts
            .into_iter()
            .map(|post| {
                let author_name = names
                    .iter()
                    .find(|row| row.get::<_, uuid::Uuid>(0) == post.author_id)
                    .map(|row| row.get::<_, String>(1))
                    .unwrap_or_else(|| "Unknown user".into());
                ConversationPost {
                    id: post.id,
                    parent_id: post.parent_id,
                    author_id: post.author_id,
                    author_name,
                    body: post.body,
                    created_at: post.created_at,
                    edited: post.edited,
                    pinned: post.pinned,
                    can_edit: can_write
                        && !post.historical
                        && (owner || post.author_id == account.id),
                    reactions: post
                        .reactions
                        .into_iter()
                        .map(|reaction| PostReaction {
                            kind: reaction.kind,
                            count: reaction.count,
                            selected: reaction.selected,
                        })
                        .collect(),
                }
            })
            .collect(),
    };
    let body = serde_json::to_vec(&page).map_err(|_| 503u16)?;
    tx.commit().map_err(|_| 503u16)?;
    if write {
        hub.publish_board(
            db,
            boardcraft_mobile_edit_client::ChangeKind::CellChanged,
            board.as_uuid(),
            item.as_uuid(),
        );
    }
    Ok((body, None))
}

fn error(error: posts::ConversationError) -> ApiError {
    match error {
        posts::ConversationError::Missing => 404.into(),
        posts::ConversationError::Invalid => 422.into(),
        posts::ConversationError::Forbidden => 403.into(),
        posts::ConversationError::Conflict => 409.into(),
        posts::ConversationError::Database(error) => {
            log::error!("conversation storage sqlstate={:?}", error.code());
            503.into()
        }
    }
}
