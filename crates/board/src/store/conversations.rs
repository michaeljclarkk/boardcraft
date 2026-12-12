//! Item updates and direct replies. All operations share the item's write lock.
use crate::{BoardId, ItemId};
use postgres::Transaction;
use uuid::Uuid;

pub const PAGE_SIZE: u32 = 100;

#[derive(Debug)]
pub enum ConversationError {
    Missing,
    Invalid,
    Forbidden,
    Conflict,
    Database(postgres::Error),
}
impl From<postgres::Error> for ConversationError {
    fn from(value: postgres::Error) -> Self {
        Self::Database(value)
    }
}

#[derive(Clone, Debug)]
pub struct Post {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub author_id: Uuid,
    pub body: String,
    pub body_format: String,
    pub mention_ids: Vec<Uuid>,
    pub files: Vec<super::files::FileEntry>,
    pub created_at: String,
    pub edited: bool,
    pub pinned: bool,
    pub historical: bool,
    pub reactions: Vec<Reaction>,
}
#[derive(Clone, Debug)]
pub struct Reaction {
    pub kind: String,
    pub count: u32,
    pub selected: bool,
}
#[derive(Debug)]
pub struct Page {
    pub item_revision: i64,
    pub total_count: u32,
    pub offset: u32,
    pub has_more: bool,
    pub posts: Vec<Post>,
}
pub struct SavePost {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub item_revision: i64,
    pub body: String,
    pub body_format: String,
    pub mention_ids: Vec<Uuid>,
    pub attachments: Vec<PostAttachment>,
}
pub struct PostAttachment {
    pub id: Uuid,
    pub name: String,
    pub content: Vec<u8>,
}
pub enum Change {
    Delete,
    Pin(bool),
    React { kind: String, value: bool },
}

fn context(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
) -> Result<i64, ConversationError> {
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR SHARE",
        &[&board.as_uuid()],
    )?
    .ok_or(ConversationError::Missing)?;
    Ok(db.query_opt("SELECT i.revision FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
        WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 AND g.active FOR UPDATE OF i FOR SHARE OF g",
        &[&board.as_uuid(),&item.as_uuid()])?.ok_or(ConversationError::Missing)?.get(0))
}

pub fn read(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    actor: Uuid,
    offset: u32,
) -> Result<Page, ConversationError> {
    if offset > 100_000 || !offset.is_multiple_of(PAGE_SIZE) {
        return Err(ConversationError::Invalid);
    }
    let revision = context(db, board, item)?;
    let total: i64 = db.query_one("SELECT count(*) FROM item_updates WHERE board_id=$1 AND item_id=$2 AND parent_id IS NULL AND NOT deleted",
        &[&board.as_uuid(),&item.as_uuid()])?.get(0);
    let roots: Vec<Uuid> = db.query("SELECT id FROM item_updates WHERE board_id=$1 AND item_id=$2 AND parent_id IS NULL AND NOT deleted
        ORDER BY pinned DESC,created_at DESC,id LIMIT 100 OFFSET $3", &[&board.as_uuid(),&item.as_uuid(),&i64::from(offset)])?
        .iter().map(|row| row.get(0)).collect();
    let rows = db.query("SELECT id,parent_id,author_id,body,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),edited,pinned,
        source_id IS NOT NULL AND source_id NOT LIKE 'scheduled:%',body_format,mention_ids FROM item_updates
        WHERE board_id=$1 AND item_id=$2 AND NOT deleted AND (id=ANY($3) OR parent_id=ANY($3))
        ORDER BY COALESCE(parent_id,id),parent_id NULLS FIRST,created_at,id", &[&board.as_uuid(),&item.as_uuid(),&roots])?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.get(0)).collect();
    let reactions = db.query("SELECT post_id,kind,count(*)::bigint,bool_or(account_id=$2) FROM item_update_reactions WHERE post_id=ANY($1) GROUP BY post_id,kind ORDER BY kind", &[&ids,&actor])?;
    let files = db.query("SELECT id,name,size,content_type,owner_id,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),post_id FROM column_files WHERE board_id=$1 AND item_id=$2 AND post_id=ANY($3) AND NOT deleted ORDER BY created_at,id", &[&board.as_uuid(),&item.as_uuid(),&ids])?;
    let posts = rows
        .iter()
        .map(|row| {
            let id: Uuid = row.get(0);
            Post {
                id,
                parent_id: row.get(1),
                author_id: row.get(2),
                body: row.get(3),
                body_format: row.get(8),
                mention_ids: row.get(9),
                files: files
                    .iter()
                    .filter(|file| file.get::<_, Option<Uuid>>(6) == Some(id))
                    .map(|file| {
                        super::files::FileEntry::new(
                            file.get(0),
                            file.get(1),
                            file.get::<_, i64>(2) as u64,
                            file.get(3),
                            file.get(4),
                            file.get(5),
                            file.get(6),
                        )
                    })
                    .collect(),
                created_at: row.get(4),
                edited: row.get(5),
                pinned: row.get(6),
                historical: row.get(7),
                reactions: reactions
                    .iter()
                    .filter(|reaction| reaction.get::<_, Uuid>(0) == id)
                    .map(|reaction| Reaction {
                        kind: reaction.get(1),
                        count: reaction.get::<_, i64>(2) as u32,
                        selected: reaction.get(3),
                    })
                    .collect(),
            }
        })
        .collect::<Vec<_>>();
    // Root order is independent of UUID order; replies retain their oldest-first order.
    let mut ordered = Vec::with_capacity(posts.len());
    for root in roots {
        ordered.extend(posts.iter().filter(|post| post.id == root).cloned());
        ordered.extend(
            posts
                .iter()
                .filter(|post| post.parent_id == Some(root))
                .cloned(),
        );
    }
    Ok(Page {
        item_revision: revision,
        total_count: total as u32,
        offset,
        has_more: u64::from(offset) + u64::from(PAGE_SIZE) < total as u64,
        posts: ordered,
    })
}

pub fn save(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    actor: Uuid,
    owner: bool,
    input: &SavePost,
) -> Result<(), ConversationError> {
    if input.id.is_nil()
        || input.body.contains('\0')
        || input.body.encode_utf16().count() > 100_000
        || !matches!(input.body_format.as_str(), "markdown" | "html" | "editor")
        || input.attachments.len() > 20
        || input
            .attachments
            .iter()
            .map(|file| file.content.len() as u64)
            .sum::<u64>()
            > 50 * 1024 * 1024
        || input.mention_ids.len() > 200
    {
        return Err(ConversationError::Invalid);
    }
    let revision = context(db, board, item)?;
    db.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&input.id.to_string()],
    )?;
    let existing=db.query_opt("SELECT board_id,item_id,parent_id,author_id,body,deleted,source_id,body_format,mention_ids FROM item_updates WHERE id=$1 FOR UPDATE", &[&input.id])?;
    if let Some(row) = &existing {
        if row.get::<_, Uuid>(0) != board.as_uuid()
            || row.get::<_, Uuid>(1) != item.as_uuid()
            || row.get::<_, Option<Uuid>>(2) != input.parent_id
            || row.get::<_, bool>(5)
        {
            return Err(ConversationError::Conflict);
        }
        if row.get::<_, Uuid>(3) != actor && !owner {
            return Err(ConversationError::Forbidden);
        }
        if row
            .get::<_, Option<String>>(6)
            .is_some_and(|source| !source.starts_with("scheduled:"))
        {
            return Err(ConversationError::Forbidden);
        }
    }
    if let Some(parent) = input.parent_id {
        if db.query_opt("SELECT id FROM item_updates WHERE id=$1 AND board_id=$2 AND item_id=$3 AND parent_id IS NULL AND NOT deleted", &[&parent,&board.as_uuid(),&item.as_uuid()])?.is_none() { return Err(ConversationError::Invalid); }
    }
    let mut mentions = input.mention_ids.clone();
    mentions.sort_unstable();
    if mentions.iter().any(Uuid::is_nil) || mentions.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(ConversationError::Invalid);
    }
    if !mentions.is_empty() {
        let accepted: i64 = db
            .query_one(
                "SELECT count(*) FROM accounts WHERE id=ANY($1) AND active",
                &[&mentions],
            )?
            .get(0);
        if accepted as usize != mentions.len() {
            return Err(ConversationError::Invalid);
        }
    }
    let mut file_ids = std::collections::HashSet::new();
    let mut prepared = Vec::new();
    // Acquire upload identity locks in total order, including concurrent writes to other items.
    let mut attachments: Vec<_> = input.attachments.iter().collect();
    attachments.sort_unstable_by_key(|file| file.id);
    for file in attachments {
        if !file_ids.insert(file.id) {
            return Err(ConversationError::Invalid);
        }
        let name = super::files::prepare_form_file(file.id, &file.name, &file.content)
            .map_err(file_error)?;
        db.query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
            &[&file.id.to_string()],
        )?;
        let uploaded = db.query_opt("SELECT board_id,item_id,column_id,post_id,owner_id,name,content,deleted FROM column_files WHERE id=$1 FOR UPDATE", &[&file.id])?;
        if let Some(row) = uploaded {
            if row.get::<_, Uuid>(0) != board.as_uuid()
                || row.get::<_, Uuid>(1) != item.as_uuid()
                || row.get::<_, Option<Uuid>>(2).is_some()
                || row.get::<_, Option<Uuid>>(3) != Some(input.id)
                || row.get::<_, Uuid>(4) != actor
                || row.get::<_, String>(5) != name
                || row.get::<_, Vec<u8>>(6) != file.content
                || row.get::<_, bool>(7)
            {
                return Err(ConversationError::Conflict);
            }
        } else {
            prepared.push((file, name));
        }
    }
    let accepted_assets = db.query_one("SELECT count(*),COALESCE(sum(size),0)::bigint FROM column_files WHERE post_id=$1 AND NOT deleted", &[&input.id])?;
    if !has_body_content(&input.body, &input.body_format)
        && accepted_assets.get::<_, i64>(0) == 0
        && prepared.is_empty()
    {
        return Err(ConversationError::Invalid);
    }
    if accepted_assets.get::<_, i64>(0) as usize + prepared.len() > 20
        || accepted_assets.get::<_, i64>(1) as u64
            + prepared
                .iter()
                .map(|(file, _)| file.content.len() as u64)
                .sum::<u64>()
            > 50 * 1024 * 1024
    {
        return Err(ConversationError::Invalid);
    }
    let same_content = existing.as_ref().is_some_and(|row| {
        row.get::<_, String>(4) == input.body
            && row.get::<_, String>(7) == input.body_format
            && row.get::<_, Vec<Uuid>>(8) == mentions
    });
    if same_content && prepared.is_empty() {
        return Ok(());
    }
    if if existing.is_some() {
        input.item_revision != revision
    } else {
        input.item_revision < 1 || input.item_revision > revision
    } {
        return Err(ConversationError::Conflict);
    }
    if existing.is_some() {
        db.execute(
            "UPDATE item_updates SET body=$2,body_format=$3,mention_ids=$4,edited=true,updated_at=clock_timestamp() WHERE id=$1",
            &[&input.id, &input.body, &input.body_format, &mentions],
        )?;
    } else {
        db.execute("INSERT INTO item_updates(id,board_id,item_id,parent_id,author_id,body,body_format,mention_ids) VALUES($1,$2,$3,$4,$5,$6,$7,$8)", &[&input.id,&board.as_uuid(),&item.as_uuid(),&input.parent_id,&actor,&input.body,&input.body_format,&mentions])?;
    }
    for (file, name) in prepared {
        db.execute("INSERT INTO column_files(id,board_id,item_id,owner_id,name,size,content_type,content,post_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)", &[&file.id,&board.as_uuid(),&item.as_uuid(),&actor,&name,&(file.content.len() as i64),&super::files::content_type(&file.content),&file.content,&input.id])?;
    }
    let previous_mentions = existing
        .as_ref()
        .map(|row| row.get::<_, Vec<Uuid>>(8))
        .unwrap_or_default();
    for recipient in mentions
        .iter()
        .filter(|id| **id != actor && !previous_mentions.contains(id))
    {
        crate::notifications::enqueue_delivery(
            db,
            &crate::notifications::DeliveryIntent {
                board_id: board.as_uuid(),
                item_id: item.as_uuid(),
                automation_id: None,
                recipient_id: *recipient,
                actor_id: Some(actor),
                kind: "mention",
                title: "You were mentioned".into(),
                message: "You were mentioned in a local item update or reply.".into(),
                idempotency_key: format!(
                    "post:{}:{}:mention:{}",
                    input.id,
                    revision + 1,
                    recipient
                ),
            },
        )?;
    }
    advance(db, board, item)?;
    Ok(())
}

fn file_error(error: super::files::FileError) -> ConversationError {
    match error {
        super::files::FileError::Database(error) => ConversationError::Database(error),
        _ => ConversationError::Invalid,
    }
}

fn has_body_content(body: &str, format: &str) -> bool {
    if format == "markdown" {
        return !body.trim().is_empty();
    }
    // The visual editor's empty paragraph and break nodes are not authored content.
    let mut inside_tag = false;
    let text: String = body
        .chars()
        .filter(|ch| {
            if *ch == '<' {
                inside_tag = true;
                return false;
            }
            if *ch == '>' && inside_tag {
                inside_tag = false;
                return false;
            }
            !inside_tag
        })
        .collect();
    !text
        .replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .trim()
        .is_empty()
}

#[expect(
    clippy::too_many_arguments,
    reason = "Explicit authorized actor and selected item revision"
)]
pub fn change(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    actor: Uuid,
    owner: bool,
    id: Uuid,
    revision: i64,
    change: Change,
) -> Result<Vec<Uuid>, ConversationError> {
    let accepted = context(db, board, item)?;
    let row=db.query_opt("SELECT author_id,parent_id,source_id,deleted,pinned FROM item_updates WHERE id=$1 AND board_id=$2 AND item_id=$3 FOR UPDATE", &[&id,&board.as_uuid(),&item.as_uuid()])?.ok_or(ConversationError::Missing)?;
    if !matches!(change, Change::React { .. }) && row.get::<_, Uuid>(0) != actor && !owner {
        return Err(ConversationError::Forbidden);
    }
    if row
        .get::<_, Option<String>>(2)
        .is_some_and(|source| !source.starts_with("scheduled:"))
    {
        return Err(ConversationError::Forbidden);
    }
    if row.get::<_, bool>(3) {
        return if matches!(change, Change::Delete) {
            Ok(vec![])
        } else {
            Err(ConversationError::Missing)
        };
    }
    if accepted != revision {
        return Err(ConversationError::Conflict);
    }
    let mut files = vec![];
    match change {
        Change::Delete => {
            let ids:Vec<Uuid>=db.query("UPDATE item_updates SET deleted=true,updated_at=clock_timestamp() WHERE (id=$1 OR parent_id=$1) AND NOT deleted RETURNING id", &[&id])?.iter().map(|row| row.get(0)).collect();
            db.execute(
                "DELETE FROM item_update_reactions WHERE post_id=ANY($1)",
                &[&ids],
            )?;
            files=db.query("UPDATE column_files SET deleted=true WHERE post_id=ANY($1) AND NOT deleted RETURNING id", &[&ids])?.iter().map(|row| row.get(0)).collect();
        }
        Change::Pin(value) => {
            if row.get::<_, Option<Uuid>>(1).is_some() {
                return Err(ConversationError::Invalid);
            }
            if row.get::<_, bool>(4) == value {
                return Ok(vec![]);
            }
            db.execute(
                "UPDATE item_updates SET pinned=$2 WHERE id=$1",
                &[&id, &value],
            )?;
        }
        Change::React { kind, value } => {
            if !matches!(
                kind.as_str(),
                "like"
                    | "love"
                    | "laugh"
                    | "wow"
                    | "sad"
                    | "angry"
                    | "celebrate"
                    | "thumbsup"
                    | "heart"
                    | "tada"
            ) {
                return Err(ConversationError::Invalid);
            }
            let changed = if value {
                db.execute("INSERT INTO item_update_reactions(post_id,account_id,kind) VALUES($1,$2,$3) ON CONFLICT DO NOTHING", &[&id,&actor,&kind])?
            } else {
                db.execute("DELETE FROM item_update_reactions WHERE post_id=$1 AND account_id=$2 AND kind=$3", &[&id,&actor,&kind])?
            };
            if changed == 0 {
                return Ok(vec![]);
            }
        }
    }
    advance(db, board, item)?;
    Ok(files)
}

fn advance(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
) -> Result<(), ConversationError> {
    db.execute(
        "UPDATE board_items SET revision=revision+1 WHERE board_id=$1 AND id=$2",
        &[&board.as_uuid(), &item.as_uuid()],
    )?;
    Ok(())
}
