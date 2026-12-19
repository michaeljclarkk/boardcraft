use super::*;
use juniper::{GraphQLEnum, GraphQLObject};
use serde::{Deserialize, Serialize};

#[derive(GraphQLObject)]
pub(super) struct NotificationEmailSettings {
    smtp_implemented: bool,
    smtp_port: i32,
    reply_by_email_available: bool,
    pub(super) status: String,
}
pub(super) fn email_settings() -> NotificationEmailSettings {
    NotificationEmailSettings {
        smtp_implemented: true,
        smtp_port: crate::notification_delivery::Relay::port().into(),
        reply_by_email_available: crate::conversations::mail::Addresses::configured()
            .ok()
            .flatten()
            .is_some(),
        status: crate::notification_delivery::Relay::status(),
    }
}
#[derive(Copy, Clone, GraphQLEnum, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum NotificationDeliveryState {
    Pending,
    Failed,
    Delivered,
    Suppressed,
}
#[derive(Copy, Clone, GraphQLEnum, Deserialize)]
#[serde(rename_all = "snake_case")]
enum NotificationKind {
    Creation,
    Assignment,
    Mention,
    Automation,
    Reply,
    Reaction,
    OwnedItemUpdate,
}
#[derive(Copy, Clone, GraphQLEnum, Deserialize)]
#[serde(rename_all = "snake_case")]
enum NotificationEmailStatus {
    NotRequested,
    NotConfigured,
    NoAddress,
    Submitting,
    Submitted,
    Unconfirmed,
}
#[derive(GraphQLObject)]
pub(super) struct NotificationDeliveryPage {
    pub(super) deliveries: Vec<NotificationDelivery>,
    has_more: bool,
}
#[derive(GraphQLObject)]
pub(super) struct NotificationDelivery {
    id: Uuid,
    idempotency_key: String,
    execution_id: Option<Uuid>,
    rule_id: Option<String>,
    rule_name: String,
    rule_revision: i32,
    item_id: Uuid,
    post_id: Option<Uuid>,
    actor_id: Option<String>,
    recipient_id: String,
    kind: NotificationKind,
    title: String,
    message: String,
    state: NotificationDeliveryState,
    email_status: NotificationEmailStatus,
    attempts: i32,
    automatic_attempts: i32,
    manual_retries: i32,
    error: Option<String>,
    created_at: String,
    next_attempt_at: Option<String>,
    delivered_at: Option<String>,
}
fn enum_field<T: DeserializeOwned>(row: &postgres::Row, n: usize) -> FieldResult<T> {
    serde_json::from_value(Value::String(row.get(n))).map_err(|_| internal())
}
pub(super) fn read(
    c: &GraphqlContext,
    state: Option<NotificationDeliveryState>,
    item: Option<Uuid>,
    failed_only: bool,
    offset: i32,
    retry: Option<Uuid>,
) -> FieldResult<NotificationDeliveryPage> {
    accounts::admin(c)?;
    if offset < 0 || failed_only && state.is_some_and(|s| s != NotificationDeliveryState::Failed) {
        return Err(bad_input());
    }
    let state = if failed_only {
        Some(NotificationDeliveryState::Failed)
    } else {
        state
    };
    let state = state.and_then(|s| serde_json::to_value(s).ok()?.as_str().map(str::to_owned));
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    let actor = c
        .actor
        .resolve(&mut tx)
        .map_err(|s| status_error(s.into()))?;
    if actor.role != boardcraft_account::Role::Owner {
        return Err(status_error(403u16.into()));
    }
    if let Some(id) = retry {
        let r = tx
            .query_opt(
                "SELECT state FROM notification_deliveries WHERE id=$1 FOR UPDATE",
                &[&id],
            )
            .map_err(|_| internal())?
            .ok_or_else(|| status_error(404u16.into()))?;
        if r.get::<_, String>(0) != "failed" {
            return Err(FieldError::new(
                "Only failed delivery work can be retried. Accepted pending or delivered work is preserved.",
                graphql_value!({"code":"VALIDATION","http":422}),
            ));
        }
        tx.execute("UPDATE notification_deliveries SET state='pending',error=NULL,next_attempt_at=now(),automatic_attempts=0,manual_retries=manual_retries+1,revision=revision+1 WHERE id=$1",&[&id]).map_err(|_|internal())?;
    }
    let rows=tx.query(r#"SELECT d.id,d.idempotency_key,d.automation_id::text,COALESCE(a.name,''),COALESCE(a.revision,0)::int,d.item_id,d.actor_id::text,d.recipient_id::text,d.kind,d.title,d.message,d.state,d.email_status,d.attempts,d.automatic_attempts,d.manual_retries,d.error,
        to_char(d.created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),to_char(d.next_attempt_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),to_char(d.delivered_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')
        FROM notification_deliveries d LEFT JOIN automations a ON a.id=d.automation_id
        WHERE ($1::text IS NULL OR d.state=$1) AND ($2::uuid IS NULL OR d.item_id=$2) AND ($3::uuid IS NULL OR d.id=$3)
        ORDER BY d.created_at DESC,d.id DESC LIMIT 51 OFFSET $4"#,&[&state,&item,&retry,&i64::from(offset)]).map_err(|_|internal())?;
    let has_more = rows.len() > 50;
    let mut deliveries = Vec::new();
    for r in rows.iter().take(50) {
        let idempotency_key: String = r.get(1);
        let post_id = idempotency_key
            .strip_prefix("post:")
            .and_then(|s| Uuid::parse_str(s.split(':').next()?).ok());
        deliveries.push(NotificationDelivery {
            id: r.get(0),
            idempotency_key,
            execution_id: None,
            rule_id: r.get(2),
            rule_name: r.get(3),
            rule_revision: r.get(4),
            item_id: r.get(5),
            post_id,
            actor_id: r.get(6),
            recipient_id: r.get(7),
            kind: enum_field(r, 8)?,
            title: r.get(9),
            message: r.get(10),
            state: enum_field(r, 11)?,
            email_status: enum_field(r, 12)?,
            attempts: r.get(13),
            automatic_attempts: r.get(14),
            manual_retries: r.get(15),
            error: r.get(16),
            created_at: r.get(17),
            next_attempt_at: r.get(18),
            delivered_at: r.get(19),
        });
    }
    tx.commit().map_err(|_| internal())?;
    Ok(NotificationDeliveryPage {
        deliveries,
        has_more,
    })
}

// The external conversation contract. The app and this projection share
// receipt identities, board grants and the same accepted read timestamps.
#[derive(juniper::GraphQLScalar)]
#[graphql(transparent)]
#[derive(serde::Deserialize)]
pub(super) struct DateTime(pub(super) String);

#[derive(GraphQLObject)]
pub(super) struct DontMissCard {
    post_id: Uuid,
    item_id: Uuid,
    board_id: Uuid,
    item_name: String,
    board_name: String,
    created_at: DateTime,
    notification_ids: Vec<Uuid>,
    has_more_notifications: bool,
}
#[derive(GraphQLObject)]
pub(super) struct DontMissPage {
    cards: Vec<DontMissCard>,
    unread_count: i32,
    has_more: bool,
    creators: Vec<GqlDevelopmentPerson>,
}
#[derive(GraphQLObject)]
pub(super) struct DontMissThread {
    card: DontMissCard,
    item_revision: i32,
    posts: Vec<ConversationPost>,
    files: Vec<Attachment>,
    people: Vec<GqlDevelopmentPerson>,
    me: GqlDevelopmentPerson,
    has_more: bool,
}
#[derive(GraphQLObject)]
pub(super) struct NotificationReadBatch {
    ids: Vec<Uuid>,
    read_at: DateTime,
}
#[derive(GraphQLObject)]
pub(super) struct ConversationPost {
    reply_count: i32,
    pub(super) id: Uuid,
    item_id: Uuid,
    parent_id: Option<Uuid>,
    author_id: String,
    source_id: Option<String>,
    source_updated_at: Option<DateTime>,
    source_original_creation_date: Option<DateTime>,
    source_like_count: Option<i32>,
    reactions: Vec<ImportedReaction>,
    post_reactions: Vec<PostReaction>,
    html: String,
    body_source: Option<String>,
    body_format: String,
    mentions: Vec<String>,
    pinned: bool,
    deleted: bool,
    edited: bool,
    sent_via_email: bool,
    created_at: DateTime,
    mention_html: Option<String>,
}
#[derive(GraphQLObject)]
struct ImportedReaction {
    reaction_type: String,
    person_id: String,
    created_at: Option<DateTime>,
}
#[derive(GraphQLObject)]
struct PostReaction {
    id: Uuid,
    post_id: Uuid,
    person_id: String,
    reaction_type: String,
    created_at: DateTime,
}
#[derive(GraphQLObject)]
pub(super) struct Attachment {
    id: Uuid,
    item_id: Uuid,
    pub(super) post_id: Option<Uuid>,
    column_id: Option<String>,
    owner_id: String,
    source_id: Option<String>,
    content_type: String,
    name: String,
    size: pal_settings::Long,
    deleted: bool,
    created_at: DateTime,
}

fn missing() -> FieldError {
    FieldError::new(
        "This conversation is no longer available. Refresh to continue.",
        graphql_value!({"code":"NOT_FOUND"}),
    )
}
fn invalid() -> FieldError {
    FieldError::new(
        "Invalid conversation page or receipt selection.",
        graphql_value!({"code":"VALIDATION"}),
    )
}
fn eligible() -> String {
    format!("WITH eligible AS (
      SELECT n.id,n.created_at,thread.id AS root,n.item_id,n.board_id,i.title,b.name,d.actor_id,i.revision
      {} JOIN board_policies b ON b.board_id=n.board_id JOIN workspaces w ON w.id=b.workspace_id
      WHERE n.recipient_id=$1 AND n.deleted_at IS NULL AND n.created_at>=now()-interval '30 days'
      AND thread.id IS NOT NULL AND (n.kind='mention' OR (n.kind='reply' AND thread.author_id=$1))
      AND {} AND {} AND ($2::uuid IS NULL OR thread.id=$2)
      AND ($2 IS NOT NULL OR (n.read_at IS NULL AND NOT EXISTS (
        SELECT 1 FROM item_updates answered WHERE answered.parent_id=thread.id
        AND answered.item_id=n.item_id AND NOT answered.deleted AND answered.author_id=$1
        AND answered.created_at>=n.created_at))))",
        boardcraft_board::notifications::RECEIPT_FROM,access::board_visible(""),access::workspace_visible(""))
}

fn person(row: &postgres::Row) -> GqlDevelopmentPerson {
    let role: String = row.get(2);
    let edit = matches!(role.as_str(), "owner" | "member");
    GqlDevelopmentPerson {
        id: row.get(0),
        name: row.get(1),
        can_assign: edit,
        can_mention: role != "guest",
        can_edit_board: edit,
        role,
        profile_label: None,
        avatar_data_url: None,
    }
}

fn cards(
    tx: &mut Transaction<'_>,
    actor: Uuid,
    root: Option<Uuid>,
    offset: i32,
) -> FieldResult<(DontMissPage, i32)> {
    if !(0..=100000).contains(&offset) {
        return Err(invalid());
    }
    let sql = format!(
        r#"{} , grouped AS (
      SELECT root,item_id,board_id,title,name,min(created_at) AS first_at,revision,
        (array_agg(id ORDER BY created_at,id))[1:100] AS ids,count(*)>100 AS more,
        array_remove(array_agg(DISTINCT actor_id),NULL) AS creators
      FROM eligible GROUP BY root,item_id,board_id,title,name,revision
    )
    SELECT g.root,g.item_id,g.board_id,g.title,g.name,
      to_char(g.first_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
      g.ids,g.more,g.creators,g.revision::int,totals.n
    FROM (SELECT count(*)::int AS n FROM grouped) totals LEFT JOIN
      (SELECT * FROM grouped ORDER BY first_at DESC,root LIMIT 20 OFFSET $3) g ON true
    ORDER BY g.first_at DESC,g.root"#,
        eligible()
    );
    let rows = tx
        .query(&sql, &[&actor, &root, &i64::from(offset)])
        .map_err(|_| internal())?;
    let count: i32 = rows[0].get(10);
    let mut people = Vec::new();
    let mut result = Vec::new();
    let mut revision = 0;
    for r in rows {
        let Some(post_id) = r.get::<_, Option<Uuid>>(0) else {
            continue;
        };
        revision = r.get(9);
        for id in r.get::<_, Vec<Uuid>>(8) {
            if people.len() < 4 && !people.contains(&id) {
                people.push(id);
            }
        }
        result.push(DontMissCard {
            post_id,
            item_id: r.get(1),
            board_id: r.get(2),
            item_name: r.get(3),
            board_name: r.get(4),
            created_at: DateTime(r.get(5)),
            notification_ids: r.get(6),
            has_more_notifications: r.get(7),
        });
    }
    let creators=tx.query("SELECT id::text,username,role::text FROM accounts WHERE active AND id=ANY($1) ORDER BY username,id",&[&people]).map_err(|_|internal())?.iter().map(person).collect();
    Ok((
        DontMissPage {
            cards: result,
            unread_count: count,
            has_more: count > offset + 20,
            creators,
        },
        revision,
    ))
}
fn begin<'a>(c: &GraphqlContext, db: &'a mut Client) -> FieldResult<(Transaction<'a>, Uuid)> {
    if c.mode == Mode::Scoped {
        return Err(status_error(403u16.into()));
    }
    let mut tx = db
        .build_transaction()
        .isolation_level(postgres::IsolationLevel::RepeatableRead)
        .start()
        .map_err(|_| internal())?;
    let actor = c
        .actor
        .resolve(&mut tx)
        .map_err(|s| status_error(s.into()))?;
    Ok((tx, actor.id))
}
pub(super) fn dont_miss(c: &GraphqlContext, offset: i32) -> FieldResult<DontMissPage> {
    let mut db = c.db.lock().map_err(|_| internal())?;
    let (mut tx, actor) = begin(c, &mut db)?;
    let (page, _) = cards(&mut tx, actor, None, offset)?;
    tx.commit().map_err(|_| internal())?;
    Ok(page)
}
pub(super) fn thread(c: &GraphqlContext, root: Uuid, offset: i32) -> FieldResult<DontMissThread> {
    if !(0..=100000).contains(&offset) {
        return Err(invalid());
    }
    let mut db = c.db.lock().map_err(|_| internal())?;
    let (mut tx, actor) = begin(c, &mut db)?;
    let (mut page, item_revision) = cards(&mut tx, actor, Some(root), 0)?;
    let card = page.cards.pop().ok_or_else(missing)?;
    let directory = format!(
        "SELECT a.id::text,a.username,a.role::text FROM accounts a
      JOIN board_policies b ON b.board_id=$1 JOIN workspaces w ON w.id=b.workspace_id
      WHERE a.active AND {} AND {} ORDER BY lower(a.username),a.id",
        access::board_visible("").replace("$1", "a.id"),
        access::workspace_visible("").replace("$1", "a.id")
    );
    let people: Vec<_> = tx
        .query(&directory, &[&card.board_id])
        .map_err(|_| internal())?
        .iter()
        .map(person)
        .collect();
    let me = people
        .iter()
        .find(|p| p.id == actor.to_string())
        .cloned()
        .ok_or_else(missing)?;
    let rows=tx.query(r#"WITH selected AS (
        SELECT * FROM item_updates WHERE id=$1 AND item_id=$2 AND NOT deleted
        UNION ALL (SELECT * FROM item_updates WHERE parent_id=$1 AND item_id=$2 AND NOT deleted
                   ORDER BY created_at DESC,id DESC LIMIT 21 OFFSET $3))
      SELECT id,parent_id,author_id::text,body,body_format,mention_ids,rendered_html,edited,pinned,source_id,
          to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
          (SELECT count(*)::int FROM item_updates u WHERE u.parent_id=selected.id AND NOT u.deleted),item_id
      FROM selected ORDER BY parent_id NULLS FIRST,created_at DESC,id DESC"#,
      &[&root,&card.item_id,&i64::from(offset)]).map_err(|_|internal())?;
    let has_more = rows.len() > 21;
    let (posts, files) = conversation_rows(&mut tx, card.board_id, rows.into_iter().take(21))?;
    tx.commit().map_err(|_| internal())?;
    Ok(DontMissThread {
        card,
        item_revision,
        posts,
        files,
        people,
        me,
        has_more,
    })
}

pub(super) fn set_read(
    c: &GraphqlContext,
    root: Uuid,
    ids: Vec<Uuid>,
    undo: Option<DateTime>,
) -> FieldResult<NotificationReadBatch> {
    if ids.is_empty()
        || ids.len() > 100
        || ids.contains(&Uuid::nil())
        || ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len()
    {
        return Err(invalid());
    }
    let mut db = c.db.lock().map_err(|_| internal())?;
    let (mut tx, actor) = begin(c, &mut db)?;
    let sql = format!(
        "{} SELECT n.id FROM inbox_notifications n JOIN eligible e ON n.id=e.id
        WHERE n.id=ANY($3) ORDER BY n.id FOR UPDATE OF n",
        eligible()
    );
    if tx
        .query(&sql, &[&actor, &root, &ids])
        .map_err(|_| internal())?
        .len()
        != ids.len()
    {
        return Err(missing());
    }
    let stamp = undo.map(|v| v.0);
    if let Some(s) = &stamp
        && (!s.contains('T')
            || s.len() > 40
            || !s.ends_with('Z')
                && !s.contains('+')
                && !s.split_once('T').is_some_and(|(_, t)| t.contains('-')))
    {
        return Err(invalid());
    }
    let accepted:String=tx.query_one(r#"SELECT to_char(coalesce($1::text::timestamptz,now()) AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')"#,&[&stamp]).map_err(|_|invalid())?.get(0);
    // A concurrent read or stale undo affects only that receipt. Never
    // acknowledge a later arrival that wasn't captured by the caller.
    let changed=tx.query("UPDATE inbox_notifications SET read_at=CASE WHEN $3::boolean THEN NULL ELSE $4::text::timestamptz END
        WHERE recipient_id=$1 AND id=ANY($2) AND deleted_at IS NULL
        AND read_at IS NOT DISTINCT FROM CASE WHEN $3 THEN $4::text::timestamptz ELSE NULL END RETURNING id",
        &[&actor,&ids,&stamp.is_some(),&accepted]).map_err(|_|internal())?;
    tx.commit().map_err(|_| internal())?;
    if !changed.is_empty() {
        c.hub.notifications_changed(actor, None);
    }
    Ok(NotificationReadBatch {
        ids: changed.iter().map(|r| r.get(0)).collect(),
        read_at: DateTime(accepted),
    })
}

pub(super) fn conversation_rows(
    tx: &mut Transaction<'_>,
    board: Uuid,
    rows: impl IntoIterator<Item = postgres::Row>,
) -> FieldResult<(Vec<ConversationPost>, Vec<Attachment>)> {
    let mut posts = Vec::new();
    for row in rows {
        let item: Uuid = row.get(12);
        let source: Option<String> = row.get(9);
        let sent_via_email = source.as_deref() == Some("inbound-email");
        let body: String = row.get(3);
        let html = row.get::<_, Option<String>>(6).unwrap_or_else(|| {
            body.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        });
        posts.push(ConversationPost {
            id: row.get(0),
            item_id: item,
            parent_id: row.get(1),
            author_id: row.get(2),
            body_source: Some(body),
            body_format: row.get(4),
            mentions: row.get(5),
            html,
            edited: row.get(7),
            pinned: row.get(8),
            sent_via_email,
            source_id: source.filter(|_| !sent_via_email),
            created_at: DateTime(row.get(10)),
            reply_count: row.get(11),
            deleted: false,
            post_reactions: vec![],
            reactions: vec![],
            source_updated_at: None,
            source_original_creation_date: None,
            source_like_count: None,
            mention_html: None,
        });
    }
    let ids: Vec<_> = posts.iter().map(|p| p.id).collect();
    for row in tx.query(r#"SELECT id,post_id,account_id::text,kind,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
      FROM item_update_reactions WHERE post_id=ANY($1) ORDER BY created_at,id"#,&[&ids]).map_err(|_|internal())?{
        let post_id=row.get::<_,Uuid>(1);
        if let Some(post)=posts.iter_mut().find(|p|p.id==post_id){
            post.post_reactions.push(PostReaction{id:row.get(0),post_id,person_id:row.get(2),reaction_type:row.get(3),created_at:DateTime(row.get(4))});
        }
    }
    let mut files = Vec::new();
    for row in tx.query(r#"SELECT id,post_id,column_id::text,owner_id::text,content_type,name,size,
        to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
         ,item_id FROM column_files WHERE board_id=$1 AND post_id=ANY($2) AND NOT deleted ORDER BY created_at,id LIMIT 2020"#,
        &[&board,&ids]).map_err(|_|internal())?{
        files.push(Attachment{id:row.get(0),item_id:row.get(8),post_id:row.get(1),column_id:row.get(2),
            owner_id:row.get(3),content_type:row.get(4),name:row.get(5),size:pal_settings::Long(row.get::<_,i64>(6).try_into().map_err(|_|internal())?),
            deleted:false,created_at:DateTime(row.get(7)),source_id:None});
    }
    Ok((posts, files))
}
