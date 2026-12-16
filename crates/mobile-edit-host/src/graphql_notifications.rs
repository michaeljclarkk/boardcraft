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
        reply_by_email_available: crate::conversations::mail::Addresses::configured().ok().flatten().is_some(),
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
