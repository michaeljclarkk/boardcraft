//! Recipient inbox shared by the connected clients. The host resolves the
//! recipient from the session, so no method takes one.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InboxNotification {
    pub id: Uuid,
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub automation_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub message: String,
    #[serde(default)]
    pub sender_name: String,
    #[serde(default)]
    pub push_eligible: bool,
    pub dont_miss_root: Option<Uuid>,
    #[serde(default)]
    pub excerpt: Option<String>,
    pub board_name: String,
    pub item_name: String,
    pub automation_name: Option<String>,
    pub created_at: String,
    /// RFC 3339 UTC. `created_at` is the older zone-free display value.
    #[serde(default)]
    pub created_at_iso: String,
    pub read_at: Option<String>,
    pub seen_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationInbox {
    pub unread: i64,
    #[serde(default)]
    pub has_more: bool,
    pub notifications: Vec<InboxNotification>,
}
