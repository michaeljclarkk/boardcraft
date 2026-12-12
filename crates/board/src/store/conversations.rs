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
        source_id IS NOT NULL AND source_id NOT LIKE 'scheduled:%' FROM item_updates
        WHERE board_id=$1 AND item_id=$2 AND NOT deleted AND (id=ANY($3) OR parent_id=ANY($3))
        ORDER BY COALESCE(parent_id,id),parent_id NULLS FIRST,created_at,id", &[&board.as_uuid(),&item.as_uuid(),&roots])?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.get(0)).collect();
    let reactions = db.query("SELECT post_id,kind,count(*)::bigint,bool_or(account_id=$2) FROM item_update_reactions WHERE post_id=ANY($1) GROUP BY post_id,kind ORDER BY kind", &[&ids,&actor])?;
    let posts = rows
        .iter()
        .map(|row| {
            let id: Uuid = row.get(0);
            Post {
                id,
                parent_id: row.get(1),
                author_id: row.get(2),
                body: row.get(3),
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
        || input.body.trim().is_empty()
        || input.body.contains('\0')
        || input.body.encode_utf16().count() > 100_000
    {
        return Err(ConversationError::Invalid);
    }
    let revision = context(db, board, item)?;
    db.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&input.id.to_string()],
    )?;
    let existing=db.query_opt("SELECT board_id,item_id,parent_id,author_id,body,deleted,source_id FROM item_updates WHERE id=$1 FOR UPDATE", &[&input.id])?;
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
    if existing
        .as_ref()
        .is_some_and(|row| row.get::<_, String>(4) == input.body)
    {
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
            "UPDATE item_updates SET body=$2,edited=true,updated_at=clock_timestamp() WHERE id=$1",
            &[&input.id, &input.body],
        )?;
    } else {
        db.execute("INSERT INTO item_updates(id,board_id,item_id,parent_id,author_id,body) VALUES($1,$2,$3,$4,$5,$6)", &[&input.id,&board.as_uuid(),&item.as_uuid(),&input.parent_id,&actor,&input.body])?;
    }
    advance(db, board, item)?;
    Ok(())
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
