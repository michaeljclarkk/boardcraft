//! Item updates and direct replies. All operations share the item's write lock.
pub mod activity;
pub mod content;
pub mod receipts;
use crate::{BoardId, ItemId};
use boardcraft_core::{MAX_POST_ATTACHMENTS, MAXIMUM_FILE_BYTES};
pub use boardcraft_core::{
    POST_PAGE_SIZE as PAGE_SIZE, REACTIONS, can_add_reaction, can_remove_reaction,
};
use postgres::Transaction;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug)]
pub enum ConversationError {
    Missing,
    Invalid,
    Forbidden,
    Conflict,
    Content(content::RenderError),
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
    pub mention_ids: Vec<String>,
    pub html: Option<String>,
    pub files: Vec<super::files::FileEntry>,
    pub created_at: String,
    pub edited: bool,
    pub pinned: bool,
    pub historical: bool,
    pub sent_via_email: bool,
    pub reactions: Vec<Reaction>,
    pub reply_count: u32,
}
#[derive(Clone, Debug)]
pub struct Reaction {
    pub people: Vec<String>,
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
    pub mention_targets: Vec<MentionTarget>,
}
pub struct Linked {
    pub item_revision: i64,
    pub posts: Vec<Post>,
}
#[derive(Debug)]
pub struct ReplyPage {
    pub item_revision: i64,
    pub reply_count: u32,
    pub offset: u32,
    pub has_more: bool,
    pub posts: Vec<Post>,
}
#[derive(Clone, Debug)]
pub struct MentionTarget {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub can_mention: bool,
}
pub struct SavePost {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub item_revision: i64,
    pub body: String,
    pub body_format: String,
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

fn mention_targets(db: &mut Transaction<'_>) -> Result<Vec<MentionTarget>, ConversationError> {
    let mut targets: Vec<_> = db
        .query(
            "SELECT id::text,username FROM accounts WHERE active ORDER BY username,id",
            &[],
        )?
        .into_iter()
        .map(|row| MentionTarget {
            id: row.get(0),
            label: row.get(1),
            kind: "person".into(),
            can_mention: true,
        })
        .collect();
    if db
        .query_one("SELECT to_regclass('teams') IS NOT NULL", &[])?
        .get::<_, bool>(0)
    {
        targets.extend(
            db.query(
                "SELECT 'team:'||id::text,name FROM teams WHERE NOT deleted ORDER BY name,id LIMIT 1000",
                &[],
            )?
            .into_iter()
            .map(|row| MentionTarget {
                id: row.get(0),
                label: row.get(1),
                kind: "team".into(),
                can_mention: true,
            }),
        );
    }
    Ok(targets)
}

fn direct_recipients(
    db: &mut Transaction<'_>,
    principals: &[String],
    actor: Uuid,
) -> Result<Vec<Uuid>, ConversationError> {
    let team_ids: Vec<Uuid> = principals
        .iter()
        .filter_map(|id| id.strip_prefix("team:").and_then(|id| id.parse().ok()))
        .collect();
    let direct: Vec<Uuid> = principals.iter().filter_map(|id| id.parse().ok()).collect();
    let mut recipients: Vec<Uuid> = db
        .query(
            "SELECT id FROM accounts WHERE active AND id=ANY($1)",
            &[&direct],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    if !team_ids.is_empty() {
        recipients.extend(db.query("SELECT DISTINCT m.account_id FROM team_members m JOIN teams t ON t.id=m.team_id AND NOT t.deleted JOIN accounts a ON a.id=m.account_id AND a.active WHERE m.team_id=ANY($1)", &[&team_ids])?.into_iter().map(|row| row.get::<_,Uuid>(0)));
    }
    recipients.retain(|id| *id != actor);
    recipients.sort_unstable();
    recipients.dedup();
    Ok(recipients)
}

pub fn read(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    actor: Uuid,
    offset: u32,
) -> Result<Page, ConversationError> {
    read_inner(db, board, item, actor, offset, None)
}

/// Read just one linked update and its root, without walking ordinary feed pages.
pub fn read_linked(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    actor: Uuid,
    post: Uuid,
) -> Result<Linked, ConversationError> {
    if post.is_nil() {
        return Err(ConversationError::Invalid);
    }
    let page = read_inner(db, board, item, actor, 0, Some(post))?;
    Ok(Linked {
        item_revision: page.item_revision,
        posts: page.posts,
    })
}

fn read_inner(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    actor: Uuid,
    offset: u32,
    linked: Option<Uuid>,
) -> Result<Page, ConversationError> {
    if offset > 100_000 || !offset.is_multiple_of(PAGE_SIZE) {
        return Err(ConversationError::Invalid);
    }
    let revision = context(db, board, item)?;
    let (total, roots): (i64, Vec<Uuid>) = if let Some(target) = linked {
        // Navigation links must also reject an inactive parent of a subitem.
        db.query_opt(
            "SELECT i.id FROM board_items i WHERE i.board_id=$1 AND i.id=$2
            AND (i.parent_item_id IS NULL OR EXISTS(SELECT 1 FROM board_items p
                JOIN board_groups g ON (g.board_id,g.id)=(p.board_id,p.group_id)
                WHERE p.board_id=i.board_id AND p.id=i.parent_item_id AND p.state=0 AND g.active))",
            &[&board.as_uuid(), &item.as_uuid()],
        )?
        .ok_or(ConversationError::Missing)?;
        let target_row = db.query_opt("SELECT parent_id FROM item_updates WHERE board_id=$1 AND item_id=$2 AND id=$3 AND NOT deleted",
            &[&board.as_uuid(), &item.as_uuid(), &target])?.ok_or(ConversationError::Missing)?;
        let root = target_row.get::<_, Option<Uuid>>(0).unwrap_or(target);
        db.query_opt("SELECT id FROM item_updates WHERE board_id=$1 AND item_id=$2 AND id=$3 AND parent_id IS NULL AND NOT deleted",
            &[&board.as_uuid(), &item.as_uuid(), &root])?.ok_or(ConversationError::Missing)?;
        (1, vec![root])
    } else {
        let total: i64 = db.query_one("SELECT count(*) FROM item_updates WHERE board_id=$1 AND item_id=$2 AND parent_id IS NULL AND NOT deleted",
        &[&board.as_uuid(),&item.as_uuid()])?.get(0);
        let roots: Vec<Uuid> = db.query("SELECT id FROM item_updates WHERE board_id=$1 AND item_id=$2 AND parent_id IS NULL AND NOT deleted
        ORDER BY pinned DESC,created_at DESC,id LIMIT 100 OFFSET $3", &[&board.as_uuid(),&item.as_uuid(),&i64::from(offset)])?
        .iter().map(|row| row.get(0)).collect();
        (total, roots)
    };
    let rows = db.query(
        &format!(
            "SELECT {POST_COLUMNS} FROM (
                SELECT u.id,u.parent_id,u.author_id,u.body,u.created_at,u.edited,u.pinned,u.source_id,u.body_format,u.mention_ids,u.rendered_html,
                       CASE WHEN u.parent_id IS NULL THEN 0 ELSE row_number() OVER (PARTITION BY u.parent_id ORDER BY u.created_at,u.id) END AS reply_rank
                FROM item_updates u
                WHERE u.board_id=$1 AND u.item_id=$2 AND NOT u.deleted
                  AND (u.id=ANY($3) OR u.parent_id=ANY($3) OR ($4::uuid IS NOT NULL AND u.id=$4))
             ) ranked
             WHERE id=ANY($3) OR ($4::uuid IS NOT NULL AND id=$4)
                OR ($4::uuid IS NULL AND parent_id=ANY($3) AND reply_rank <= {PAGE_SIZE})
             ORDER BY created_at,id"
        ),
        &[&board.as_uuid(), &item.as_uuid(), &roots, &linked],
    )?;
    let reply_counts = db.query(
        "SELECT parent_id,count(*)::int FROM item_updates
         WHERE board_id=$1 AND item_id=$2 AND parent_id=ANY($3) AND NOT deleted
         GROUP BY parent_id",
        &[&board.as_uuid(), &item.as_uuid(), &roots],
    )?;
    let reply_counts: HashMap<Uuid, u32> = reply_counts
        .into_iter()
        .map(|row| {
            (
                row.get::<_, Uuid>(0),
                u32::try_from(row.get::<_, i32>(1)).unwrap_or(0),
            )
        })
        .collect();
    // Root order is independent of UUID order; replies retain their oldest-first order.
    let targets = mention_targets(db)?;
    let names: HashMap<_, _> = targets
        .iter()
        .map(|target| (target.id.clone(), target.label.clone()))
        .collect();
    let file_limit = if linked.is_some() { 200_i64 } else { i64::MAX };
    let mut posts = hydrate_posts(db, board, Some(item), actor, &rows, file_limit, &names)?;
    for post in &mut posts {
        post.reply_count = if post.parent_id.is_none() {
            reply_counts.get(&post.id).copied().unwrap_or(0)
        } else {
            0
        };
    }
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
        mention_targets: targets,
    })
}

const POST_COLUMNS: &str = "id,parent_id,author_id,body,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),edited,pinned,source_id,body_format,mention_ids,rendered_html";

fn historical(source: &str) -> bool {
    source != "inbound-email" && !source.starts_with("scheduled:")
}

/// Hydrate one board log page in bulk, including attachment and reaction metadata.
pub fn board_updates(
    db: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    ids: &[Uuid],
) -> Result<(Vec<Post>, Vec<MentionTarget>), ConversationError> {
    if ids.len() > 50 {
        return Err(ConversationError::Invalid);
    }
    let rows=db.query(&format!("SELECT {POST_COLUMNS},(SELECT count(*) FROM item_updates r WHERE r.parent_id=p.id AND NOT r.deleted) FROM item_updates p WHERE board_id=$1 AND id=ANY($2) AND NOT deleted AND parent_id IS NULL"),&[&board.as_uuid(),&ids])?;
    let targets = mention_targets(db)?;
    let names = targets
        .iter()
        .map(|t| (t.id.clone(), t.label.clone()))
        .collect();
    let mut posts = hydrate_posts(db, board, None, actor, &rows, i64::MAX, &names)?;
    for (post, row) in posts.iter_mut().zip(rows) {
        post.reply_count = row.get::<_, i64>(11) as u32;
    }
    Ok((posts, targets))
}

fn hydrate_posts(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: Option<ItemId>,
    actor: Uuid,
    rows: &[postgres::Row],
    file_limit: i64,
    names: &HashMap<String, String>,
) -> Result<Vec<Post>, ConversationError> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.get(0)).collect();
    let reactions = db.query(
        "SELECT post_id,kind,count(*)::bigint,bool_or(account_id=$2),
        array_agg(coalesce(a.username,'Unknown user') ORDER BY a.username,account_id)
        FROM item_update_reactions r LEFT JOIN accounts a ON a.id=r.account_id
        WHERE post_id=ANY($1) GROUP BY post_id,kind ORDER BY kind",
        &[&ids, &actor],
    )?;
    let files = db.query("SELECT id,name,size,content_type,owner_id,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),post_id FROM column_files WHERE board_id=$1 AND ($2::uuid IS NULL OR item_id=$2) AND post_id=ANY($3) AND NOT deleted ORDER BY created_at,id LIMIT $4", &[&board.as_uuid(),&item.map(|i|i.as_uuid()),&ids,&file_limit])?;
    let mut posts: Vec<Post> = rows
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
                html: row.get(10),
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
                historical: row.get::<_, Option<&str>>(7).is_some_and(historical),
                sent_via_email: row.get::<_, Option<&str>>(7) == Some("inbound-email"),
                reactions: reactions
                    .iter()
                    .filter(|reaction| reaction.get::<_, Uuid>(0) == id)
                    .map(|reaction| Reaction {
                        kind: reaction.get(1),
                        count: reaction.get::<_, i64>(2) as u32,
                        selected: reaction.get(3),
                        people: reaction.get(4),
                    })
                    .collect(),
                reply_count: 0,
            }
        })
        .collect();
    for post in &mut posts {
        if post.html.is_none() {
            let files = post
                .files
                .iter()
                .map(|file| {
                    (
                        file.id,
                        content::LocalFile {
                            name: file.name.clone(),
                            content_type: file.content_type.clone(),
                        },
                    )
                })
                .collect();
            match content::render_legacy(&post.body, &post.body_format, names, &files) {
                Ok(rendered) => post.html = Some(rendered.html),
                Err(content::RenderError::Empty) if !post.files.is_empty() => {
                    post.html = Some(String::new())
                }
                Err(error) => return Err(ConversationError::Content(error)),
            }
        }
    }
    Ok(posts)
}

/// Read one bounded, oldest-first page of direct replies for a root update.
pub fn read_replies(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    actor: Uuid,
    root: Uuid,
    offset: u32,
) -> Result<ReplyPage, ConversationError> {
    if root.is_nil() || offset > 100_000 || !offset.is_multiple_of(PAGE_SIZE) {
        return Err(ConversationError::Invalid);
    }
    let revision = context(db, board, item)?;
    db.query_opt(
        "SELECT id FROM item_updates WHERE board_id=$1 AND item_id=$2 AND id=$3 AND parent_id IS NULL AND NOT deleted",
        &[&board.as_uuid(), &item.as_uuid(), &root],
    )?
    .ok_or(ConversationError::Missing)?;
    let total: i64 = db
        .query_one(
            "SELECT count(*) FROM item_updates WHERE board_id=$1 AND item_id=$2 AND parent_id=$3 AND NOT deleted",
            &[&board.as_uuid(), &item.as_uuid(), &root],
        )?
        .get(0);
    let rows = db.query(
        &format!(
            "SELECT {POST_COLUMNS} FROM item_updates
             WHERE board_id=$1 AND item_id=$2 AND parent_id=$3 AND NOT deleted
             ORDER BY created_at,id LIMIT $4 OFFSET $5"
        ),
        &[
            &board.as_uuid(),
            &item.as_uuid(),
            &root,
            &i64::from(PAGE_SIZE + 1),
            &i64::from(offset),
        ],
    )?;
    let has_more = rows.len() > PAGE_SIZE as usize;
    let rows = &rows[..rows.len().min(PAGE_SIZE as usize)];
    let targets = mention_targets(db)?;
    let names: HashMap<_, _> = targets
        .iter()
        .map(|target| (target.id.clone(), target.label.clone()))
        .collect();
    let posts = hydrate_posts(db, board, Some(item), actor, rows, i64::MAX, &names)?;
    Ok(ReplyPage {
        item_revision: revision,
        reply_count: u32::try_from(total).unwrap_or(u32::MAX),
        offset,
        has_more,
        posts,
    })
}

/// Identify an already accepted update as originating from the item's inbound email address.
pub fn mark_inbound_email_source(
    tx: &mut Transaction<'_>,
    post: Uuid,
) -> Result<(), postgres::Error> {
    tx.execute(
        "UPDATE item_updates SET source_id='inbound-email' WHERE id=$1",
        &[&post],
    )?;
    Ok(())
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
        || input.attachments.len() > MAX_POST_ATTACHMENTS
        || input
            .attachments
            .iter()
            .map(|file| file.content.len() as u64)
            .sum::<u64>()
            > MAXIMUM_FILE_BYTES
    {
        return Err(ConversationError::Invalid);
    }
    let revision = context(db, board, item)?;
    db.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&input.id.to_string()],
    )?;
    let existing=db.query_opt("SELECT board_id,item_id,parent_id,author_id,body,deleted,source_id,body_format,mention_ids,rendered_html FROM item_updates WHERE id=$1 FOR UPDATE", &[&input.id])?;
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
            .is_some_and(|source| historical(&source))
        {
            return Err(ConversationError::Forbidden);
        }
    }
    if let Some(parent) = input.parent_id
        && db.query_opt("SELECT id FROM item_updates WHERE id=$1 AND board_id=$2 AND item_id=$3 AND parent_id IS NULL AND NOT deleted", &[&parent,&board.as_uuid(),&item.as_uuid()])?.is_none() { return Err(ConversationError::Invalid); }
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
    let names = mention_targets(db)?
        .into_iter()
        .filter(|target| target.can_mention)
        .map(|target| (target.id, target.label))
        .collect();
    let mut files: std::collections::HashMap<Uuid, content::LocalFile> = db
        .query(
            "SELECT id,name,content_type FROM column_files WHERE post_id=$1 AND NOT deleted",
            &[&input.id],
        )?
        .into_iter()
        .map(|row| {
            (
                row.get(0),
                content::LocalFile {
                    name: row.get(1),
                    content_type: row.get(2),
                },
            )
        })
        .collect();
    let previous_html = if let Some(row) = &existing {
        if let Some(html) = row.get::<_, Option<String>>(9) {
            Some(html)
        } else {
            match content::render_legacy(
                &row.get::<_, String>(4),
                &row.get::<_, String>(7),
                &names,
                &files,
            ) {
                Ok(rendered) => Some(rendered.html),
                Err(content::RenderError::Empty) if !files.is_empty() => Some(String::new()),
                Err(error) => return Err(ConversationError::Content(error)),
            }
        }
    } else {
        None
    };
    for (file, name) in &prepared {
        files.insert(
            file.id,
            content::LocalFile {
                name: name.clone(),
                content_type: super::files::content_type(&file.content).into(),
            },
        );
    }
    let mut source = input.body.clone();
    for file in &input.attachments {
        if let Some(info) = files.get(&file.id) {
            source = content::append_file(&source, file.id, info, 480);
        }
    }
    let rendered = match content::render(
        &source,
        &input.body_format,
        &names,
        &files,
        previous_html.as_deref(),
    ) {
        Ok(rendered) => rendered,
        Err(content::RenderError::Empty) if !files.is_empty() => content::Rendered {
            source: content::normalize_source(&input.body).map_err(ConversationError::Content)?,
            html: String::new(),
            mention_ids: Vec::new(),
        },
        Err(error) => return Err(ConversationError::Content(error)),
    };
    let mut mentions = rendered.mention_ids;
    mentions.sort_unstable();
    if accepted_assets.get::<_, i64>(0) as usize + prepared.len() > MAX_POST_ATTACHMENTS
        || accepted_assets.get::<_, i64>(1) as u64
            + prepared
                .iter()
                .map(|(file, _)| file.content.len() as u64)
                .sum::<u64>()
            > MAXIMUM_FILE_BYTES
    {
        return Err(ConversationError::Invalid);
    }
    let same_content = existing.as_ref().is_some_and(|row| {
        row.get::<_, String>(4) == rendered.source
            && row.get::<_, String>(7) == input.body_format
            && row.get::<_, Vec<String>>(8) == mentions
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
            "UPDATE item_updates SET body=$2,body_format=$3,mention_ids=$4,rendered_html=$5,edited=true,updated_at=clock_timestamp() WHERE id=$1",
            &[&input.id, &rendered.source, &input.body_format, &mentions, &rendered.html],
        )?;
    } else {
        db.execute("INSERT INTO item_updates(id,board_id,item_id,parent_id,author_id,body,body_format,mention_ids,rendered_html) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)", &[&input.id,&board.as_uuid(),&item.as_uuid(),&input.parent_id,&actor,&rendered.source,&input.body_format,&mentions,&rendered.html])?;
    }
    for (file, name) in prepared {
        db.execute("INSERT INTO column_files(id,board_id,item_id,owner_id,name,size,content_type,content,post_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)", &[&file.id,&board.as_uuid(),&item.as_uuid(),&actor,&name,&(file.content.len() as i64),&super::files::content_type(&file.content),&file.content,&input.id])?;
    }
    let previous_mentions = existing
        .as_ref()
        .map(|row| row.get::<_, Vec<String>>(8))
        .unwrap_or_default();
    let new_principals: Vec<String> = mentions
        .iter()
        .filter(|id| !previous_mentions.contains(id))
        .cloned()
        .collect();
    let new_mentions = direct_recipients(db, &new_principals, actor)?;
    advance(db, board, item)?;
    crate::history::record_item_event(
        db,
        board,
        item,
        actor,
        if existing.is_some() {
            "Changed post"
        } else {
            "Created post"
        },
        Some(input.id),
    )?;
    let transition = format!("post:{}:{}", input.id.simple(), revision + 1);
    let mut events = Vec::new();
    if !new_mentions.is_empty() {
        events.push(crate::automation::Event::conversation(
            crate::automation::TriggerKind::PersonMentioned,
            actor,
            new_mentions.iter().map(ToString::to_string).collect(),
            transition.clone(),
            input.id,
            None,
        ));
    }
    if existing.is_none() {
        events.push(crate::automation::Event::conversation(
            if input.parent_id.is_none() {
                crate::automation::TriggerKind::UpdatePosted
            } else {
                crate::automation::TriggerKind::ReplyPosted
            },
            actor,
            vec![actor.to_string()],
            transition,
            input.id,
            None,
        ));
    }
    crate::automation::apply_conversation_post(db, board, item, events)
        .map_err(automation_error)?;
    for recipient in &new_mentions {
        let canonical_prefix = format!(
            "notify:{}:post:{}:{}:%",
            item.as_uuid().simple(),
            input.id.simple(),
            revision + 1
        );
        if db.query_opt("SELECT 1 FROM notification_deliveries WHERE board_id=$1 AND item_id=$2 AND recipient_id=$3 AND actor_id=$4 AND kind='mention' AND title='You were mentioned' AND message='You were mentioned in a local item update or reply.' AND idempotency_key LIKE $5 LIMIT 1", &[&board.as_uuid(), &item.as_uuid(), recipient, &actor, &canonical_prefix])?.is_some() { continue; }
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
    if existing.is_none()
        && let Some(parent) = input.parent_id
    {
        let participants = db.query("SELECT DISTINCT u.author_id FROM item_updates u JOIN accounts a ON a.id=u.author_id AND a.active WHERE u.board_id=$1 AND u.item_id=$2 AND NOT u.deleted AND u.source_id IS NULL AND (u.id=$3 OR u.parent_id=$3) AND u.author_id<>$4", &[&board.as_uuid(), &item.as_uuid(), &parent, &actor])?;
        let item_name: String = db
            .query_one(
                "SELECT title FROM board_items WHERE board_id=$1 AND id=$2",
                &[&board.as_uuid(), &item.as_uuid()],
            )?
            .get(0);
        let author: String = db
            .query_opt("SELECT username FROM accounts WHERE id=$1", &[&actor])?
            .map(|row| row.get(0))
            .unwrap_or_else(|| "Someone".into());
        for row in participants {
            let recipient: Uuid = row.get(0);
            crate::notifications::enqueue_delivery(
                db,
                &crate::notifications::DeliveryIntent {
                    board_id: board.as_uuid(),
                    item_id: item.as_uuid(),
                    automation_id: None,
                    recipient_id: recipient,
                    actor_id: Some(actor),
                    kind: "reply",
                    title: "New reply".into(),
                    message: format!("{author} replied in {item_name}."),
                    idempotency_key: format!("post:{}:reply:{}", input.id.simple(), recipient),
                },
            )?;
        }
    }
    if existing.is_none() && input.parent_id.is_none() {
        let principals: Vec<String> = db.query("SELECT p.id FROM item_cells c JOIN board_columns col ON col.board_id=c.board_id AND col.id=c.column_id CROSS JOIN LATERAL unnest(c.people) p(id) WHERE c.board_id=$1 AND c.item_id=$2 AND col.state=0 AND col.kind='people' AND col.legacy_field='assigned'", &[&board.as_uuid(), &item.as_uuid()])?.into_iter().map(|row| row.get(0)).collect();
        let recipients = direct_recipients(db, &principals, actor)?;
        if !recipients.is_empty() {
            let item_name: String = db
                .query_one(
                    "SELECT title FROM board_items WHERE board_id=$1 AND id=$2",
                    &[&board.as_uuid(), &item.as_uuid()],
                )?
                .get(0);
            let author: String = db
                .query_opt("SELECT username FROM accounts WHERE id=$1", &[&actor])?
                .map(|row| row.get(0))
                .unwrap_or_else(|| "Someone".into());
            for recipient in recipients {
                crate::notifications::enqueue_delivery(
                    db,
                    &crate::notifications::DeliveryIntent {
                        board_id: board.as_uuid(),
                        item_id: item.as_uuid(),
                        automation_id: None,
                        recipient_id: recipient,
                        actor_id: Some(actor),
                        kind: "owned_item_update",
                        title: "New update".into(),
                        message: format!("{author} wrote an update on {item_name}."),
                        idempotency_key: format!("post:{}:owner:{}", input.id.simple(), recipient),
                    },
                )?;
            }
        }
    }
    Ok(())
}

fn file_error(error: super::files::FileError) -> ConversationError {
    match error {
        super::files::FileError::Database(error) => ConversationError::Database(error),
        _ => ConversationError::Invalid,
    }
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
        .is_some_and(|source| historical(&source))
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
    let mut reaction = None;
    let post_event = match &change {
        Change::Delete => Some("Removed post"),
        Change::Pin(_) => Some("Changed post"),
        _ => None,
    };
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
            let allowed = if value {
                can_add_reaction(&kind)
            } else {
                can_remove_reaction(&kind)
            };
            if !allowed {
                return Err(ConversationError::Invalid);
            }
            let changed = if value {
                // The item and post are locked. Switching a vote must also clear
                // any extra votes retained from older multi-reaction clients.
                let removed=db.execute("DELETE FROM item_update_reactions WHERE post_id=$1 AND account_id=$2 AND kind<>$3",&[&id,&actor,&kind])?;
                let inserted = db.execute("INSERT INTO item_update_reactions(post_id,account_id,kind) VALUES($1,$2,$3) ON CONFLICT DO NOTHING", &[&id,&actor,&kind])?;
                if inserted != 0 {
                    reaction = Some(kind);
                }
                removed + inserted
            } else {
                db.execute("DELETE FROM item_update_reactions WHERE post_id=$1 AND account_id=$2 AND kind=$3", &[&id,&actor,&kind])?
            };
            if changed == 0 {
                return Ok(vec![]);
            }
        }
    }
    advance(db, board, item)?;
    if let Some(event) = post_event {
        crate::history::record_item_event(db, board, item, actor, event, Some(id))?;
    }
    if let Some(kind) = reaction {
        let recipient = row.get::<_, Uuid>(0);
        if recipient != actor && row.get::<_, Option<String>>(2).is_none() {
            let author: String = db
                .query_one("SELECT username FROM accounts WHERE id=$1", &[&actor])?
                .get(0);
            crate::notifications::enqueue_delivery(
                db,
                &crate::notifications::DeliveryIntent {
                    board_id: board.as_uuid(),
                    item_id: item.as_uuid(),
                    automation_id: None,
                    recipient_id: recipient,
                    actor_id: Some(actor),
                    kind: "reaction",
                    title: "New reaction".into(),
                    message: format!("{author} reacted to your update."),
                    idempotency_key: format!("reaction:{id}:{}:{recipient}", accepted + 1),
                },
            )?;
        }
        let event = crate::automation::Event::conversation(
            crate::automation::TriggerKind::ReactionAdded,
            actor,
            vec![actor.to_string()],
            format!("reaction:{}:{}", id.simple(), accepted + 1),
            id,
            Some(kind),
        );
        crate::automation::apply(db, board, item, event).map_err(automation_error)?;
    }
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

fn automation_error(error: crate::automation::EngineError) -> ConversationError {
    match error {
        crate::automation::EngineError::Database(error) => ConversationError::Database(error),
        crate::automation::EngineError::Rejected(_) => ConversationError::Invalid,
    }
}
