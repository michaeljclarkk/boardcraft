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

/// Record a failed attempt: retry after the reference's 1, 2, 4, 8 minute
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
    pub item_name: String,
    pub automation_name: Option<String>,
    pub created_at: String,
    /// The same instant with its UTC offset, so the phone can show the source's
    /// relative time and date sections without guessing the server's zone.
    pub created_at_iso: String,
    pub read_at: Option<String>,
    pub seen_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inbox {
    pub unread: i64,
    pub rows: Vec<Notification>,
}

pub enum NotificationError {
    Invalid,
    Missing,
    Database(postgres::Error),
}

/// Newest first. The unread count covers the whole inbox, not just the page.
pub fn list(
    db: &mut impl GenericClient,
    recipient: Uuid,
    unread_only: bool,
) -> Result<Inbox, NotificationError> {
    let unread = db
        .query_one(
            "SELECT count(*) FROM inbox_notifications
             WHERE recipient_id = $1 AND deleted_at IS NULL AND read_at IS NULL",
            &[&recipient],
        )
        .map_err(NotificationError::Database)?
        .get(0);
    let rows = db
        .query(
            &format!(
                "{SELECT} WHERE n.recipient_id = $1 AND n.deleted_at IS NULL
                      AND (NOT $2 OR n.read_at IS NULL)
                      ORDER BY n.created_at DESC, n.id DESC LIMIT $3"
            ),
            &[&recipient, &unread_only, &INBOX_LIMIT],
        )
        .map_err(NotificationError::Database)?
        .into_iter()
        .map(read_row)
        .collect::<Result<Vec<_>, _>>()
        .map_err(NotificationError::Database)?;
    Ok(Inbox { unread, rows })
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
        &format!("{SELECT} WHERE n.id = $2 AND n.recipient_id = $1 AND n.deleted_at IS NULL"),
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
        to_char(n.seen_at, 'YYYY-MM-DD HH24:MI')
 FROM inbox_notifications n
 LEFT JOIN board_items i ON i.id = n.item_id AND i.board_id = n.board_id
 LEFT JOIN automations a ON a.id = n.automation_id";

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
    })
}
