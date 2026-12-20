//! Accepted changes pushed by the host. A missing value is a freshness hint.
use crate::EditError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    /// An existing item's accepted title/revision changed.
    ItemRenamed,
    /// A new item is visible on the board.
    ItemCreated,
    /// One existing item's accepted values changed (cell, Status, connection,
    /// time session or extraction). The client updates that item only.
    CellChanged,
    /// A structural board write: group, order, lifecycle or column change.
    /// The payload is a freshness hint only, so the client re-reads the board
    /// through its ordinary authorized route.
    BoardChanged,
    ProfileTitleChanged,
    MyWorkPreferences,
    NotificationsChanged,
    NotificationDelivered(Uuid),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeEvent {
    pub seq: u64,
    pub board_id: Uuid,
    pub item_id: Uuid,
    pub kind: ChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<crate::TypedCell>,
}

/// Incremental decoder for the host's change stream. A browser may deliver a
/// line in multiple chunks or several events in one chunk.
#[derive(Default)]
pub struct ChangeDecoder {
    line: Vec<u8>,
    data: Vec<u8>,
}

impl ChangeDecoder {
    pub fn push(
        &mut self,
        bytes: &[u8],
        mut accept: impl FnMut(ChangeEvent),
    ) -> Result<(), EditError> {
        const MAX_BYTES: usize = 64 * 1024;
        for chunk in bytes.split_inclusive(|byte| *byte == b'\n') {
            if chunk.len() > MAX_BYTES - self.line.len() {
                return Err(EditError::Transport);
            }
            self.line.extend_from_slice(chunk);
            if !chunk.ends_with(b"\n") {
                continue;
            }
            let line = self.line.trim_ascii_end();
            if let Some(value) = line.strip_prefix(b"data:") {
                let value = value.strip_prefix(b" ").unwrap_or(value);
                let separator = usize::from(!self.data.is_empty());
                if value.len() + separator > MAX_BYTES - self.data.len() {
                    return Err(EditError::Transport);
                }
                if separator != 0 {
                    self.data.push(b'\n');
                }
                self.data.extend_from_slice(value);
            } else if line.is_empty() && !self.data.is_empty() {
                let event = serde_json::from_slice(&self.data).map_err(|_| EditError::Transport)?;
                self.data.clear();
                accept(event);
            }
            self.line.clear();
        }
        Ok(())
    }
}
