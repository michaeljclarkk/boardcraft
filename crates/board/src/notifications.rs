//! The inbox receipt. An automation run creates one row for the rule's owner,
//! pointing at the board and item that produced it. Reads are recipient-scoped;
//! the transport never supplies a recipient.
use postgres::GenericClient;
use uuid::Uuid;

pub const INBOX_LIMIT: i64 = 200;
pub const SEEN_LIMIT: usize = 100;
pub const MAXIMUM_AUTOMATIC_ATTEMPTS: i32 = 5;

/// An accepted notification intent. The caller supplies `idempotency_key` from
/// the automation run so replaying the enclosing item write cannot queue a
/// second delivery.
#[derive(Clone, Debug)]
pub struct DeliveryIntent {
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub automation_id: Option<Uuid>,
    pub recipient_id: Uuid,
    pub actor_id: Option<Uuid>,
    pub kind: &'static str,
    pub title: String,
    pub message: String,
    pub idempotency_key: String,
}

/// One claimed delivery. `revision` is the optimistic guard used by the final
/// update, so an Owner retry accepted meanwhile cannot be overwritten.
#[derive(Clone, Debug)]
pub struct Delivery {
    pub id: Uuid,
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub automation_id: Option<Uuid>,
    pub recipient_id: Uuid,
    pub actor_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub message: String,
    pub attempts: i32,
    pub automatic_attempts: i32,
    pub revision: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryState {
    Delivered,
    Suppressed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryOutcome {
    Missing,
    NotFailed,
    Retried,
}

impl DeliveryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Suppressed => "suppressed",
        }
    }
}

/// Queue one delivery inside the caller's item transaction.
pub fn enqueue_delivery(
    db: &mut impl GenericClient,
    intent: &DeliveryIntent,
) -> Result<Uuid, postgres::Error> {
    let row = db.query_one(
        "INSERT INTO notification_deliveries(
             id,board_id,item_id,automation_id,recipient_id,actor_id,kind,title,message,
             next_attempt_at,idempotency_key)
         VALUES(gen_random_uuid(),$1,$2,$3,$4,$5,$6,$7,$8,now(),$9)
         ON CONFLICT (idempotency_key) DO UPDATE SET id=notification_deliveries.id
         RETURNING id",
        &[
            &intent.board_id,
            &intent.item_id,
            &intent.automation_id,
            &intent.recipient_id,
            &intent.actor_id,
            &intent.kind,
            &intent.title,
            &intent.message,
            &intent.idempotency_key,
        ],
    )?;
    Ok(row.get(0))
}

/// Claim the oldest due delivery with `FOR UPDATE SKIP LOCKED`. A concurrent
/// sweep skips it instead of delivering the same receipt twice.
pub fn claim_due(db: &mut impl GenericClient) -> Result<Option<Delivery>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT id,board_id,item_id,automation_id,recipient_id,actor_id,kind,title,message,
                    attempts,automatic_attempts,revision
             FROM notification_deliveries
             WHERE state IN ('pending','failed') AND automatic_attempts < $1
               AND next_attempt_at IS NOT NULL AND next_attempt_at <= now()
             ORDER BY created_at, id
             LIMIT 1
             FOR UPDATE SKIP LOCKED",
            &[&MAXIMUM_AUTOMATIC_ATTEMPTS],
        )?
        .map(|row| Delivery {
            id: row.get(0),
            board_id: row.get(1),
            item_id: row.get(2),
            automation_id: row.get(3),
            recipient_id: row.get(4),
            actor_id: row.get(5),
            kind: row.get(6),
            title: row.get(7),
            message: row.get(8),
            attempts: row.get(9),
            automatic_attempts: row.get(10),
            revision: row.get(11),
        }))
}

/// Record the terminal outcome. The caller inserts the inbox row in the same
/// transaction, so the receipt and its visible notification commit together.
pub fn complete_delivery(
    db: &mut impl GenericClient,
    delivery: &Delivery,
    state: DeliveryState,
    email_status: &str,
) -> Result<bool, postgres::Error> {
    Ok(db.execute(
        "UPDATE notification_deliveries
         SET state=$2, email_status=$3, attempts=attempts+1,
             automatic_attempts=automatic_attempts+1, revision=revision+1,
             delivered_at=CASE WHEN $2='delivered' THEN now() ELSE NULL END,
             next_attempt_at=NULL, error=NULL
         WHERE id=$1 AND revision=$4 AND state IN ('pending','failed')",
        &[
            &delivery.id,
            &state.as_str(),
            &email_status,
            &delivery.revision,
        ],
    )? == 1)
}

/// Record a failed attempt: retry after the product's 1, 2, 4, 8 minute
/// backoff, or become terminal on the fifth automatic attempt.
pub fn fail_delivery(
    db: &mut impl GenericClient,
    delivery: &Delivery,
    error: &str,
) -> Result<bool, postgres::Error> {
    let attempts = delivery.attempts + 1;
    let automatic = delivery.automatic_attempts + 1;
    let next = backoff_seconds(automatic);
    Ok(db.execute(
        "UPDATE notification_deliveries
         SET state='failed', attempts=$2, automatic_attempts=$3, revision=revision+1,
             next_attempt_at=CASE WHEN $4::double precision IS NULL THEN NULL
                                  ELSE now()+make_interval(secs => $4::double precision) END,
             error=$5
         WHERE id=$1 AND revision=$6 AND state IN ('pending','failed')",
        &[
            &delivery.id,
            &attempts,
            &automatic,
            &next,
            &error,
            &delivery.revision,
        ],
    )? == 1)
}

/// Reset relay submissions whose outcome stayed ambiguous for long enough,
/// updating the delivery receipt and its inbox projection together.
pub fn reset_interrupted_email_statuses(
    db: &mut impl GenericClient,
) -> Result<(), postgres::Error> {
    db.execute(
        "WITH interrupted AS (UPDATE notification_deliveries SET email_status='unconfirmed'
         WHERE email_status='submitting' AND delivered_at < now() - interval '10 minutes' RETURNING id)
         UPDATE inbox_notifications SET email_status='unconfirmed' WHERE delivery_id IN (SELECT id FROM interrupted)",
        &[],
    )?;
    Ok(())
}

/// Materialize the visible inbox receipt for a delivery. The delivery identity
/// is also the inbox identity, so replay returns `false` without changing an
/// existing row. The caller decides eligibility and channel policy.
pub fn materialize_inbox_notification(
    db: &mut impl GenericClient,
    delivery: &Delivery,
    email_status: &str,
    push_eligible: bool,
) -> Result<bool, postgres::Error> {
    Ok(db.execute(
        "INSERT INTO inbox_notifications(
             id,board_id,item_id,automation_id,recipient_id,kind,title,message,
             delivery_id,email_status,push_eligible)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$1,$9,$10)
         ON CONFLICT (id) DO NOTHING",
        &[
            &delivery.id,
            &delivery.board_id,
            &delivery.item_id,
            &delivery.automation_id,
            &delivery.recipient_id,
            &delivery.kind,
            &delivery.title,
            &delivery.message,
            &email_status,
            &push_eligible,
        ],
    )? == 1)
}

/// Record the post-commit relay outcome only while both the delivery and its
/// inbox projection are still submitting. A stale report changes nothing.
pub fn record_relay_email_status(
    db: &mut impl GenericClient,
    delivery_id: Uuid,
    status: &str,
) -> Result<(), postgres::Error> {
    db.execute(
        "WITH sent AS (UPDATE notification_deliveries SET email_status=$2
         WHERE id=$1 AND email_status='submitting' RETURNING id)
         UPDATE inbox_notifications SET email_status=$2
         WHERE delivery_id IN (SELECT id FROM sent) AND email_status='submitting'",
        &[&delivery_id, &status],
    )?;
    Ok(())
}

/// Requeue failed delivery work while holding its row lock. Pending, delivered
/// and suppressed work stays unchanged.
pub fn retry_failed_delivery(
    db: &mut impl GenericClient,
    id: Uuid,
) -> Result<RetryOutcome, postgres::Error> {
    let Some(row) = db.query_opt(
        "SELECT state FROM notification_deliveries WHERE id=$1 FOR UPDATE",
        &[&id],
    )?
    else {
        return Ok(RetryOutcome::Missing);
    };
    if row.get::<_, String>(0) != "failed" {
        return Ok(RetryOutcome::NotFailed);
    }
    db.execute(
        "UPDATE notification_deliveries
         SET state='pending',error=NULL,next_attempt_at=now(),automatic_attempts=0,
             manual_retries=manual_retries+1,revision=revision+1
         WHERE id=$1",
        &[&id],
    )?;
    Ok(RetryOutcome::Retried)
}

/// `None` means the automatic attempt budget is spent.
pub fn backoff_seconds(automatic_attempt: i32) -> Option<f64> {
    if automatic_attempt >= MAXIMUM_AUTOMATIC_ATTEMPTS {
        return None;
    }
    let exponent = automatic_attempt.clamp(1, 10) as u32 - 1;
    Some((60 * 2_u64.pow(exponent)) as f64)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub id: Uuid,
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub automation_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub message: String,
    pub sender_name: String,
    pub excerpt: Option<String>,
    pub push_eligible: bool,
    pub dont_miss_root: Option<Uuid>,
    pub item_name: String,
    pub automation_name: Option<String>,
    pub created_at: String,
    /// The same instant with its UTC offset so clients can show relative time
    /// and date sections without guessing the server's zone.
    pub created_at_iso: String,
    pub read_at: Option<String>,
    pub seen_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inbox {
    pub unread: i64,
    pub rows: Vec<Notification>,
    pub has_more: bool,
}

pub enum NotificationError {
    Invalid,
    Missing,
    Database(postgres::Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadAtChange {
    pub ids: Vec<Uuid>,
    pub read_at: String,
}

/// Newest first. The unread count covers the whole inbox, not just the page.
pub fn list(
    db: &mut impl GenericClient,
    recipient: Uuid,
    unread_only: bool,
) -> Result<Inbox, NotificationError> {
    list_page(db, recipient, unread_only, None)
}

pub fn list_page(
    db: &mut impl GenericClient,
    recipient: Uuid,
    unread_only: bool,
    before: Option<Uuid>,
) -> Result<Inbox, NotificationError> {
    let unread = db
        .query_one(
            "SELECT count(*) FROM inbox_notifications
             WHERE recipient_id = $1 AND deleted_at IS NULL AND read_at IS NULL",
            &[&recipient],
        )
        .map_err(NotificationError::Database)?
        .get(0);
    let mut rows = db
        .query(
            &format!(
                "{SELECT} {RECEIPT_FROM} WHERE n.recipient_id = $1 AND n.deleted_at IS NULL
                      AND (NOT $2 OR n.read_at IS NULL)
                      AND ($4::uuid IS NULL OR (n.created_at,n.id) < (
                          SELECT cursor_row.created_at,cursor_row.id FROM inbox_notifications cursor_row
                          WHERE cursor_row.recipient_id=$1 AND cursor_row.id=$4))
                      ORDER BY n.created_at DESC, n.id DESC LIMIT $3"
            ),
            &[&recipient, &unread_only, &(INBOX_LIMIT+1), &before],
        )
        .map_err(NotificationError::Database)?
        .into_iter()
        .map(read_row)
        .collect::<Result<Vec<_>, _>>()
        .map_err(NotificationError::Database)?;
    let has_more = rows.len() > INBOX_LIMIT as usize;
    rows.truncate(INBOX_LIMIT as usize);
    Ok(Inbox {
        unread,
        rows,
        has_more,
    })
}

pub fn set_read(
    db: &mut impl GenericClient,
    recipient: Uuid,
    id: Uuid,
    read: bool,
) -> Result<Notification, NotificationError> {
    db.execute(
        "UPDATE inbox_notifications
         SET read_at = CASE WHEN $3 THEN now() ELSE NULL END
         WHERE id = $1 AND recipient_id = $2 AND deleted_at IS NULL
           AND (($3 AND read_at IS NULL) OR (NOT $3 AND read_at IS NOT NULL))",
        &[&id, &recipient, &read],
    )
    .map_err(NotificationError::Database)?;
    fetch(db, recipient, id)
}

/// Compare and set a batch of recipient-owned, undeleted inbox rows. `undo`
/// names the accepted read timestamp to undo; without it only unread rows are
/// marked at the newly accepted timestamp. Returns the ids that changed and the
/// accepted timestamp, even when no row matched.
pub fn set_read_at(
    db: &mut impl GenericClient,
    recipient: Uuid,
    ids: &[Uuid],
    undo: Option<&str>,
) -> Result<ReadAtChange, NotificationError> {
    let accepted: String = db
        .query_one(
            r#"SELECT to_char(coalesce($1::text::timestamptz,now()) AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')"#,
            &[&undo],
        )
        .map_err(|_| NotificationError::Invalid)?
        .get(0);
    let changed = db
        .query(
            "UPDATE inbox_notifications SET read_at=CASE WHEN $3::boolean THEN NULL ELSE $4::text::timestamptz END
             WHERE recipient_id=$1 AND id=ANY($2) AND deleted_at IS NULL
             AND read_at IS NOT DISTINCT FROM CASE WHEN $3 THEN $4::text::timestamptz ELSE NULL END RETURNING id",
            &[&recipient, &ids, &undo.is_some(), &accepted],
        )
        .map_err(NotificationError::Database)?;
    Ok(ReadAtChange {
        ids: changed.iter().map(|row| row.get(0)).collect(),
        read_at: accepted,
    })
}

/// Use the exact database timestamp as an undo token so that a later read
/// on another client cannot be undone by an old Don't Miss card.
pub fn read_batch(
    db: &mut postgres::Transaction<'_>,
    recipient: Uuid,
    ids: &[Uuid],
    undo: Option<&str>,
) -> Result<String, NotificationError> {
    if ids.is_empty() || ids.len() > 100 || ids.contains(&Uuid::nil()) {
        return Err(NotificationError::Invalid);
    }
    let changed = db.query(
        "UPDATE inbox_notifications SET read_at=CASE WHEN $3::text IS NULL THEN now() ELSE NULL END
         WHERE recipient_id=$1 AND id=ANY($2) AND deleted_at IS NULL
         AND to_char(read_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') IS NOT DISTINCT FROM $3
         RETURNING coalesce(to_char(read_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),'undone')",
        &[&recipient,&ids,&undo],
    ).map_err(NotificationError::Database)?;
    if changed.len() != ids.len() {
        return Err(NotificationError::Missing);
    }
    Ok(changed[0].get(0))
}

pub fn mark_all_read(
    db: &mut impl GenericClient,
    recipient: Uuid,
) -> Result<bool, NotificationError> {
    db.execute(
        "UPDATE inbox_notifications SET read_at = now()
         WHERE recipient_id = $1 AND deleted_at IS NULL AND read_at IS NULL",
        &[&recipient],
    )
    .map_err(NotificationError::Database)?;
    Ok(true)
}

pub fn mark_seen(
    db: &mut impl GenericClient,
    recipient: Uuid,
    ids: &[Uuid],
) -> Result<bool, NotificationError> {
    if ids.is_empty() || ids.len() > SEEN_LIMIT || ids.contains(&Uuid::nil()) {
        return Err(NotificationError::Invalid);
    }
    db.execute(
        "UPDATE inbox_notifications SET seen_at = now()
         WHERE recipient_id = $1 AND id = ANY($2) AND deleted_at IS NULL AND seen_at IS NULL",
        &[&recipient, &ids],
    )
    .map_err(NotificationError::Database)?;
    Ok(true)
}

pub fn delete(
    db: &mut impl GenericClient,
    recipient: Uuid,
    id: Uuid,
) -> Result<bool, NotificationError> {
    let known = db
        .query_opt(
            "SELECT 1 FROM inbox_notifications WHERE id = $1 AND recipient_id = $2",
            &[&id, &recipient],
        )
        .map_err(NotificationError::Database)?
        .is_some();
    if !known {
        return Err(NotificationError::Missing);
    }
    db.execute(
        "UPDATE inbox_notifications SET deleted_at = now()
         WHERE id = $1 AND recipient_id = $2 AND deleted_at IS NULL",
        &[&id, &recipient],
    )
    .map_err(NotificationError::Database)?;
    Ok(true)
}

fn fetch(
    db: &mut impl GenericClient,
    recipient: Uuid,
    id: Uuid,
) -> Result<Notification, NotificationError> {
    db.query_opt(
        &format!("{SELECT} {RECEIPT_FROM} WHERE n.id = $2 AND n.recipient_id = $1 AND n.deleted_at IS NULL"),
        &[&recipient, &id],
    )
    .map_err(NotificationError::Database)?
    .map(read_row)
    .transpose()
    .map_err(NotificationError::Database)?
    .ok_or(NotificationError::Missing)
}

const SELECT: &str = "SELECT n.id, n.board_id, n.item_id, n.automation_id, n.kind,
        n.title, n.message, coalesce(i.title, ''), a.name,
        to_char(n.created_at, 'YYYY-MM-DD HH24:MI'),
        to_char(n.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
        to_char(n.read_at, 'YYYY-MM-DD HH24:MI'),
        to_char(n.seen_at, 'YYYY-MM-DD HH24:MI'),
        coalesce(nullif(trim(profile.display_name),''),actor.username,a.name,'Boardcraft'),
        CASE WHEN n.automation_id IS NULL OR (n.title='You were mentioned' AND n.message='You were mentioned in a local item update or reply.') THEN post.rendered_html END,n.push_eligible,
        CASE WHEN n.created_at >= now() - interval '30 days'
             AND (n.kind='mention' OR (n.kind='reply' AND thread.author_id=n.recipient_id))
             AND NOT EXISTS (SELECT 1 FROM item_updates answered
                 WHERE answered.parent_id=thread.id AND answered.item_id=n.item_id
                   AND NOT answered.deleted AND answered.author_id=n.recipient_id
                   AND answered.created_at>=n.created_at)
        THEN thread.id END";

/// The recipient and board-access predicates are supplied by the caller.
pub const RECEIPT_FROM: &str = "FROM inbox_notifications n
 LEFT JOIN board_items i ON i.id = n.item_id AND i.board_id = n.board_id
 LEFT JOIN automations a ON a.id = n.automation_id
 LEFT JOIN notification_deliveries d ON d.id=n.delivery_id
 LEFT JOIN accounts actor ON actor.id=d.actor_id
 LEFT JOIN personal_profiles profile ON profile.account_id=actor.id
 LEFT JOIN item_updates post ON post.board_id=n.board_id AND post.item_id=n.item_id
    AND n.kind IN ('mention','reply','owned_item_update')
    AND post.author_id=d.actor_id AND NOT post.deleted AND i.state=0
    AND post.id = CASE
      WHEN d.idempotency_key ~ '^post:([0-9a-f]{32}|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}):'
        THEN split_part(d.idempotency_key,':',2)::uuid
      WHEN d.idempotency_key ~ '^notify:[0-9a-f]{32}:post:[0-9a-f]{32}:'
        THEN split_part(d.idempotency_key,':',4)::uuid END
    AND (post.parent_id IS NULL OR EXISTS (SELECT 1 FROM item_updates root
        WHERE root.id=post.parent_id AND root.item_id=post.item_id AND NOT root.deleted))
    AND EXISTS (SELECT 1 FROM board_groups g WHERE g.board_id=i.board_id AND g.id=i.group_id AND g.active)
 LEFT JOIN item_updates thread ON thread.id=coalesce(post.parent_id,post.id)
    AND thread.item_id=n.item_id AND thread.parent_id IS NULL AND NOT thread.deleted";

fn read_row(row: postgres::Row) -> Result<Notification, postgres::Error> {
    Ok(Notification {
        id: row.try_get(0)?,
        board_id: row.try_get(1)?,
        item_id: row.try_get(2)?,
        automation_id: row.try_get(3)?,
        kind: row.try_get(4)?,
        title: row.try_get(5)?,
        message: row.try_get(6)?,
        item_name: row.try_get(7)?,
        automation_name: row.try_get(8)?,
        created_at: row.try_get(9)?,
        created_at_iso: row.try_get(10)?,
        read_at: row.try_get(11)?,
        seen_at: row.try_get(12)?,
        sender_name: row.try_get(13)?,
        excerpt: row
            .try_get::<_, Option<String>>(14)?
            .map(|html| crate::store::conversations::content::excerpt(&html))
            .filter(|s| !s.is_empty()),
        push_eligible: row.try_get(15)?,
        dont_miss_root: row.try_get(16)?,
    })
}
