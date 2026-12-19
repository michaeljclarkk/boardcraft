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

#[cfg(not(target_family = "wasm"))]
#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct ReadDraft {
    read: bool,
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn list_notifications(
        &self,
        unread_only: bool,
    ) -> Result<NotificationInbox, super::EditError> {
        self.list_notifications_before(unread_only, None)
    }

    pub fn list_notifications_before(
        &self,
        unread_only: bool,
        before: Option<Uuid>,
    ) -> Result<NotificationInbox, super::EditError> {
        let mut params = Vec::new();
        if unread_only {
            params.push("unread=1".to_string());
        }
        if let Some(id) = before {
            params.push(format!("before={id}"));
        }
        let suffix = if params.is_empty() {
            String::new()
        } else {
            format!("?{}", params.join("&"))
        };
        let (inbox, _): (NotificationInbox, _) =
            self.gql_as("GET", &format!("/navigation/notifications{suffix}"), None)?;
        Ok(inbox)
    }

    pub fn set_notification_read(
        &self,
        id: Uuid,
        read: bool,
    ) -> Result<InboxNotification, super::EditError> {
        let (saved, _): (InboxNotification, _) = self.gql_as(
            "POST",
            &format!("/navigation/notifications/{id}/read"),
            Some(
                serde_json::to_value(ReadDraft { read })
                    .map_err(|_| super::EditError::InvalidDraft)?,
            ),
        )?;
        Ok(saved)
    }

    pub fn read_notification_batch(
        &self,
        ids: Vec<Uuid>,
        undo: Option<String>,
    ) -> Result<String, super::EditError> {
        self.gql_as(
            "POST",
            "/navigation/notifications/read-batch",
            Some(serde_json::json!({"ids":ids,"undo":undo})),
        )
        .map(|(receipt, _)| receipt)
    }

    pub fn mark_notifications_seen(&self, ids: &[Uuid]) -> Result<bool, super::EditError> {
        let (seen, _): (bool, _) = self.gql_as(
            "POST",
            "/navigation/notifications/seen",
            Some(serde_json::json!({ "ids": ids })),
        )?;
        Ok(seen)
    }

    pub fn mark_all_notifications_read(&self) -> Result<bool, super::EditError> {
        let (seen, _): (bool, _) = self.gql_as(
            "POST",
            "/navigation/notifications/read-all",
            Some(serde_json::Value::Null),
        )?;
        Ok(seen)
    }

    pub fn delete_notification(&self, id: Uuid) -> Result<bool, super::EditError> {
        let (deleted, _): (bool, _) =
            self.gql_as("DELETE", &format!("/navigation/notifications/{id}"), None)?;
        Ok(deleted)
    }
}
