//! Typed activity projections for external GraphQL consumers.
use super::*;
use base64::Engine;
use juniper::GraphQLObject;
use notices::DateTime;

#[derive(GraphQLObject)]
pub(super) struct BoardActivityPage {
    entries: Vec<BoardActivityEntry>,
    has_more: bool,
}
#[derive(GraphQLObject)]
struct SidekickFieldChange {
    field: String,
    label: String,
    before: String,
    after: String,
    truncated: bool,
}
#[derive(GraphQLObject)]
struct BoardActivityEntry {
    id: String,
    board_id: Uuid,
    board_name: String,
    item_id: Option<Uuid>,
    post_id: Option<Uuid>,
    item_name: String,
    actor_id: Option<String>,
    actor_name: String,
    actor_avatar_data_url: Option<String>,
    occurred_at: Option<DateTime>,
    description: String,
    column_name: String,
    previous_value: String,
    current_value: String,
    previous_color: Option<String>,
    current_color: Option<String>,
    fields: Vec<SidekickFieldChange>,
    undo_chat_id: Option<Uuid>,
    undo_change_id: Option<Uuid>,
    can_undo: bool,
    undo_status: Option<String>,
    undo_reason: Option<String>,
}
#[derive(GraphQLObject)]
pub(super) struct GlobalSearchExportFile {
    pub(super) file_name: String,
    pub(super) content_type: String,
    pub(super) content_base64: String,
    pub(super) rows: i32,
}
#[derive(GraphQLObject)]
pub(super) struct BoardViewerPage {
    entries: Vec<BoardViewer>,
    has_more: bool,
}
#[derive(GraphQLObject)]
struct BoardViewer {
    person_id: String,
    name: String,
    avatar_data_url: Option<String>,
    viewed_at: DateTime,
}
#[derive(GraphQLObject)]
pub(super) struct BoardActivityUpdatePage {
    entries: Vec<BoardActivityUpdate>,
    has_more: bool,
}
#[derive(GraphQLObject)]
struct BoardActivityUpdate {
    post_id: Uuid,
    item_id: Uuid,
    item_name: String,
    group_name: String,
    post: notices::ConversationPost,
    files: Vec<notices::Attachment>,
}
#[derive(GraphQLObject)]
pub(super) struct ItemActivityPage {
    entries: Vec<ImportedActivity>,
    has_more: bool,
    total_count: i32,
    captured_at: Option<DateTime>,
    notice: String,
}
#[derive(GraphQLObject)]
struct ImportedActivity {
    id: String,
    source_id: String,
    occurred_at: Option<DateTime>,
    actor_name: String,
    event: String,
    description: String,
    column_name: String,
    previous_value: String,
    current_value: String,
}
pub(super) fn item(
    c: &GraphqlContext,
    id: Uuid,
    item: Uuid,
    offset: Option<i32>,
    search: Option<String>,
) -> FieldResult<ItemActivityPage> {
    read(c, |tx, user| {
        authorize(tx, user, id)?;
        let page = boardcraft_board::store::conversations::activity::read(
            tx,
            BoardId::new(id).ok_or_else(bad_input)?,
            ItemId::new(item).ok_or_else(bad_input)?,
            page_offset(offset)? as u32,
            &search.unwrap_or_default(),
        )
        .map_err(|e| match e {
            boardcraft_board::store::conversations::ConversationError::Missing => {
                status_error(404u16.into())
            }
            boardcraft_board::store::conversations::ConversationError::Invalid => bad_input(),
            _ => internal(),
        })?;
        Ok(ItemActivityPage {
            has_more: page.has_more,
            total_count: page.total_count as i32,
            captured_at: page.captured_at.map(DateTime),
            notice: page.notice,
            entries: page
                .entries
                .into_iter()
                .map(|e| ImportedActivity {
                    source_id: if e.id.starts_with("local:") {
                        String::new()
                    } else {
                        e.id.clone()
                    },
                    id: e.id,
                    occurred_at: e.occurred_at.map(DateTime),
                    actor_name: e.actor_name,
                    event: e.event,
                    description: e.description,
                    column_name: e.column_name,
                    previous_value: e.previous_value,
                    current_value: e.current_value,
                })
                .collect(),
        })
    })
}
fn page_offset(n: Option<i32>) -> FieldResult<i64> {
    let n = n.unwrap_or(0);
    if !(0..=1_000_000).contains(&n) {
        return Err(bad_input());
    }
    Ok(n.into())
}
fn authorize(tx: &mut Transaction<'_>, account: &Account, id: Uuid) -> FieldResult<bool> {
    access::authorize(
        tx,
        account,
        BoardId::new(id).ok_or_else(bad_input)?,
        access::Operation::SelectedRead,
    )
    .map_err(|s| status_error(s.into()))
}
fn read<T>(
    c: &GraphqlContext,
    f: impl FnOnce(&mut Transaction<'_>, &Account) -> FieldResult<T>,
) -> FieldResult<T> {
    if c.mode == Mode::Scoped {
        return Err(status_error(403u16.into()));
    }
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db
        .build_transaction()
        .isolation_level(postgres::IsolationLevel::RepeatableRead)
        .start()
        .map_err(|_| internal())?;
    let account = c
        .actor
        .resolve(&mut tx)
        .map_err(|s| status_error(s.into()))?;
    let value = f(&mut tx, &account)?;
    tx.commit().map_err(|_| internal())?;
    Ok(value)
}
pub(super) fn viewers(
    c: &GraphqlContext,
    id: Uuid,
    offset: Option<i32>,
) -> FieldResult<BoardViewerPage> {
    read(c, |tx, user| {
        authorize(tx, user, id)?;
        let rows=tx.query(r#"SELECT a.id::text,a.username,p.avatar_data_url,to_char(v.visited_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
 FROM board_visits v JOIN accounts a ON a.id=v.account_id LEFT JOIN personal_profiles p ON p.account_id=a.id WHERE v.board_id=$1 ORDER BY v.visited_at DESC,a.id DESC LIMIT 51 OFFSET $2"#,&[&id,&page_offset(offset)?]).map_err(|_|internal())?;
        Ok(BoardViewerPage {
            has_more: rows.len() > 50,
            entries: rows
                .into_iter()
                .take(50)
                .map(|r| BoardViewer {
                    person_id: r.get(0),
                    name: r.get(1),
                    avatar_data_url: r.get(2),
                    viewed_at: DateTime(r.get(3)),
                })
                .collect(),
        })
    })
}
pub(super) fn updates(
    c: &GraphqlContext,
    id: Uuid,
    offset: Option<i32>,
) -> FieldResult<BoardActivityUpdatePage> {
    read(c, |tx, user| {
        authorize(tx, user, id)?;
        let rows=tx.query(r#"SELECT p.id,p.parent_id,p.author_id::text,p.body,p.body_format,p.mention_ids,p.rendered_html,p.edited,p.pinned,p.source_id,
 to_char(p.created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
 (SELECT count(*)::int FROM item_updates u WHERE u.parent_id=p.id AND NOT u.deleted),p.item_id,i.title,g.name
 FROM item_updates p JOIN board_items i ON i.board_id=p.board_id AND i.id=p.item_id JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id
 WHERE p.board_id=$1 AND p.parent_id IS NULL AND NOT p.deleted AND i.state=0 AND g.active AND NOT g.deleted
 AND (i.parent_item_id IS NULL OR EXISTS (SELECT 1 FROM board_items parent JOIN board_groups pg ON pg.board_id=parent.board_id AND pg.id=parent.group_id WHERE parent.board_id=i.board_id AND parent.id=i.parent_item_id AND parent.state=0 AND pg.active AND NOT pg.deleted))
 ORDER BY p.created_at DESC,p.id DESC LIMIT 51 OFFSET $2"#,&[&id,&page_offset(offset)?]).map_err(|_|internal())?;
        let has_more = rows.len() > 50;
        let targets: Vec<(Uuid, String, String)> = rows
            .iter()
            .take(50)
            .map(|r| (r.get(12), r.get(13), r.get(14)))
            .collect();
        let (posts, files) = notices::conversation_rows(tx, id, rows.into_iter().take(50))?;
        let mut by_post: HashMap<Uuid, Vec<_>> = HashMap::new();
        for file in files {
            if let Some(post) = file.post_id {
                by_post.entry(post).or_default().push(file);
            }
        }
        Ok(BoardActivityUpdatePage {
            has_more,
            entries: posts
                .into_iter()
                .zip(targets)
                .map(
                    |(post, (item_id, item_name, group_name))| BoardActivityUpdate {
                        post_id: post.id,
                        item_id,
                        item_name,
                        group_name,
                        files: by_post.remove(&post.id).unwrap_or_default(),
                        post,
                    },
                )
                .collect(),
        })
    })
}
pub(super) struct Filters {
    pub board: Option<Uuid>,
    pub chat: Option<Uuid>,
    pub turn: Option<Uuid>,
    pub actor: Option<String>,
    pub since: Option<DateTime>,
    pub column: Option<String>,
    pub group: Option<String>,
    pub ai: Option<bool>,
    pub search: Option<String>,
}
pub(super) fn activity(
    c: &GraphqlContext,
    f: Filters,
    offset: Option<i32>,
    export: bool,
) -> FieldResult<BoardActivityPage> {
    let offset = page_offset(offset)?;
    let take = if export { 50000i64 } else { 50 };
    let term = f.search.unwrap_or_default();
    if f.board.is_none() && f.chat.is_none()
        || f.turn.is_some() && f.chat.is_none()
        || term.encode_utf16().count() > 200
        || [&f.actor, &f.column, &f.group]
            .into_iter()
            .flatten()
            .any(|s| s.encode_utf16().count() > 255)
    {
        return Err(bad_input());
    }
    read(c, |tx, user| {
        let since = f.since.map(|d| d.0);
        if let Some(s) = &since
            && (!s.contains('T')
                || !tx
                    .query_one("SELECT pg_input_is_valid($1,'timestamptz')", &[s])
                    .map_err(|_| internal())?
                    .get::<_, bool>(0))
        {
            return Err(bad_input());
        }
        if let Some(chat) = f.chat
            && tx
                .query_opt(
                    "SELECT 1 FROM pal_chats WHERE id=$1 AND owner_id=$2",
                    &[&chat, &user.id],
                )
                .map_err(|_| internal())?
                .is_none()
        {
            return Err(status_error(404u16.into()));
        }
        let mut grants = HashMap::new();
        if let Some(id) = f.board {
            grants.insert(id, authorize(tx, user, id)?);
            if f.chat.is_none() && !f.ai.unwrap_or(false) {
                boardcraft_board::store::conversations::activity::prepare_board_activity(
                    tx,
                    BoardId::new(id).ok_or_else(bad_input)?,
                )
                .map_err(|_| internal())?;
            }
        } else {
            for row in tx.query("SELECT DISTINCT a.board_id FROM pal_activity_receipts r JOIN item_activity a ON a.id=r.activity_id JOIN pal_turns t ON t.id=r.turn_id WHERE t.chat_id=$1 AND t.owner_id=$2 AND r.owner_id=$2",&[&f.chat,&user.id]).map_err(|_|internal())?{
 let id=row.get(0);
 match access::authorize(tx,user,BoardId::new(id).ok_or_else(bad_input)?,access::Operation::SelectedRead){Ok(write)=>{grants.insert(id,write);},Err(403|404)=>{},Err(s)=>return Err(status_error(s.into()))}
 }
        }
        let ids: Vec<_> = grants.keys().copied().collect();
        let rows=tx.query(r#"SELECT l.event_id,l.board_id,b.name,l.item_id,coalesce(l.item_name,i.title,src.target_name,''),coalesce(coalesce(a.actor_id,s.actor_id)::text,src.source_actor),l.actor_name,p.avatar_data_url,
 to_char(l.occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),l.description,l.column_name,l.before_value,l.after_value,l.before_color,l.after_color,
 CASE WHEN r.owner_id=$2 THEN t.chat_id END,CASE WHEN r.owner_id=$2 AND t.id IS NOT NULL THEN r.activity_id END,
 CASE WHEN r.undone_by IS NOT NULL THEN 'undone' WHEN a.field='name' AND a.column_id IS NULL AND i.revision=l.revision AND i.title=l.after_value AND i.state=0 AND g.active AND t.state NOT IN ('queued','running')
 AND NOT EXISTS(SELECT 1 FROM automations au WHERE au.board_id=l.board_id AND au.enabled AND NOT au.archived)
 AND NOT EXISTS(SELECT 1 FROM pal_activity_receipts other WHERE other.tool_receipt_id=r.tool_receipt_id AND other.activity_id<>r.activity_id) THEN 'ready' ELSE 'conflict' END,a.post_id
 FROM board_activity_log l JOIN board_policies b ON b.board_id=l.board_id
 LEFT JOIN item_activity a ON a.id=l.activity_id
 LEFT JOIN board_structure_activity s ON s.id=CASE WHEN l.event_id LIKE 'structure:%' THEN substr(l.event_id,11)::uuid END
 LEFT JOIN imported_item_activity src ON l.event_id LIKE 'source:%' AND src.id=substr(l.event_id,8)
 AND src.import_id=(SELECT imp.id FROM board_item_imports imp WHERE imp.board_id=l.board_id AND imp.state=5 AND imp.format=1 ORDER BY imp.updated_at DESC,imp.id DESC LIMIT 1)
 LEFT JOIN personal_profiles p ON p.account_id=coalesce(a.actor_id,s.actor_id)
 LEFT JOIN board_items i ON i.board_id=l.board_id AND i.id=l.item_id LEFT JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id
 LEFT JOIN pal_activity_receipts r ON r.activity_id=l.activity_id LEFT JOIN pal_turns t ON t.id=r.turn_id AND t.owner_id=r.owner_id
 WHERE l.board_id=ANY($1) AND ($3::uuid IS NULL OR (t.chat_id=$3 AND r.owner_id=$2)) AND ($4::uuid IS NULL OR t.id=$4)
 AND ($5::text IS NULL OR coalesce(a.actor_id,s.actor_id)::text=$5 OR src.source_actor=$5 OR (l.event_id LIKE 'source:%' AND l.actor_name=$5))
 AND ($6::text IS NULL OR l.occurred_at >= $6::text::timestamptz)
 AND ($7::text IS NULL OR l.column_name=$7) AND ($8::text IS NULL OR i.group_id=$8) AND (NOT $9 OR r.activity_id IS NOT NULL)
 AND ($10='' OR strpos(lower(concat_ws(' ',l.item_name,i.title,l.actor_name,l.description,l.column_name,l.before_value,l.after_value)),$10)>0)
 ORDER BY l.occurred_at DESC NULLS LAST,l.event_id DESC LIMIT $11 OFFSET $12"#,
 &[&ids,&user.id,&f.chat,&f.turn,&f.actor,&since,&f.column,&f.group,&f.ai.unwrap_or(false),&term.trim().to_lowercase(),&(take+1),&offset]).map_err(|e|{log::error!("Activity projection failed: {e:?}");internal()})?;
        let has_more = rows.len() > take as usize;
        let entries = rows
            .into_iter()
            .take(take as usize)
            .map(|r| {
                let board_id = r.get(1);
                let undo_change_id: Option<Uuid> = r.get(16);
                let undo_status = undo_change_id.map(|_| r.get::<_, String>(17));
                let can_undo = grants[&board_id] && undo_status.as_deref() == Some("ready");
                let fields = if undo_change_id.is_some() {
                    vec![SidekickFieldChange {
                        field: r.get(10),
                        label: r.get(10),
                        before: r.get(11),
                        after: r.get(12),
                        truncated: false,
                    }]
                } else {
                    vec![]
                };
                BoardActivityEntry {
                    id: r.get(0),
                    board_id,
                    board_name: r.get(2),
                    item_id: r.get(3),
                    post_id: r.get(18),
                    item_name: r.get(4),
                    actor_id: r.get(5),
                    actor_name: r.get(6),
                    actor_avatar_data_url: r.get(7),
                    occurred_at: r.get::<_, Option<String>>(8).map(DateTime),
                    description: r.get(9),
                    column_name: r.get(10),
                    previous_value: r.get(11),
                    current_value: r.get(12),
                    previous_color: r.get(13),
                    current_color: r.get(14),
                    fields,
                    undo_chat_id: r.get(15),
                    undo_change_id,
                    can_undo,
                    undo_reason: (undo_change_id.is_some() && !can_undo)
                        .then(|| "This change can no longer be undone.".into()),
                    undo_status,
                }
            })
            .collect();
        Ok(BoardActivityPage { entries, has_more })
    })
}
pub(super) fn export(c: &GraphqlContext, f: Filters) -> FieldResult<GlobalSearchExportFile> {
    let page = activity(c, f, None, true)?;
    if page.has_more {
        return Err(bad_input());
    }
    let rows = page.entries.len() as i32;
    let bytes = history::workbook(page.entries.iter().map(|e| {
        [
            e.occurred_at.as_ref().map_or("", |t| t.0.as_str()),
            &e.board_name,
            &e.item_name,
            &e.actor_name,
            &e.description,
            &e.column_name,
            &e.previous_value,
            &e.current_value,
        ]
    }))
    .map_err(|_| internal())?;
    Ok(GlobalSearchExportFile {
        file_name: "Boardcraft-activity-log.xlsx".into(),
        content_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
        content_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        rows,
    })
}
