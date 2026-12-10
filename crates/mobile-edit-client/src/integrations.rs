//! Saved board integrations shared by every client. Shape and validation live
//! in the host; this module only carries the accepted record and the draft.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One saved integration exactly as the host accepted it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardIntegration {
    pub id: Uuid,
    pub board_id: Uuid,
    pub revision: i64,
    pub name: String,
    pub kind: String,
    pub group_id: String,
    #[serde(default)]
    pub phone_column_id: Option<Uuid>,
    #[serde(default)]
    pub reported_by_column_id: Option<Uuid>,
    #[serde(default)]
    pub message_column_id: Option<Uuid>,
    pub enabled: bool,
    pub has_token: bool,
    pub actor_id: Uuid,
    pub created_by: Uuid,
}

impl BoardIntegration {
    pub fn is_sms(&self) -> bool {
        self.kind == "sms"
    }
}

/// The draft sent to the host. `revision` 0 creates; otherwise it is the
/// accepted revision, so a concurrent change is a conflict instead of a write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveBoardIntegration {
    pub id: Uuid,
    pub revision: i64,
    pub name: String,
    pub kind: String,
    pub group_id: String,
    #[serde(default)]
    pub phone_column_id: Option<Uuid>,
    #[serde(default)]
    pub reported_by_column_id: Option<Uuid>,
    #[serde(default)]
    pub message_column_id: Option<Uuid>,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    /// The board's saved integrations, newest first (Owner only).
    pub fn integrations(&self, board: Uuid) -> Result<Vec<BoardIntegration>, super::EditError> {
        let (entries, _): (Vec<BoardIntegration>, _) = self.gql_as(
            "GET",
            &format!("/navigation/boards/{board}/integrations"),
            None,
        )?;
        if entries
            .iter()
            .any(|entry| entry.id.is_nil() || entry.board_id != board)
        {
            return Err(super::EditError::HostFault);
        }
        Ok(entries)
    }

    /// Create or update one integration at the accepted revision.
    pub fn save_integration(
        &self,
        board: Uuid,
        input: &SaveBoardIntegration,
    ) -> Result<BoardIntegration, super::EditError> {
        let body = serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?;
        let (entry, _): (BoardIntegration, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/integrations"),
            Some(body),
        )?;
        if entry.id.is_nil() || entry.board_id != board {
            return Err(super::EditError::HostFault);
        }
        Ok(entry)
    }
}
