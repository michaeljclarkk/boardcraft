use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::EditError;

/// The board's Status column, ordered palette and active item cells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusTable {
    pub column_id: Uuid,
    pub title: String,
    pub choices: Vec<StatusChoice>,
    pub cells: Vec<StatusCell>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusChoice {
    pub key: String,
    pub label: String,
    pub color: String,
    /// 0 active, 1 archived, 2 deleted. Archived labels stay readable in cells.
    #[serde(default)]
    pub state: i16,
}

impl StatusChoice {
    /// The configured default label describes a cleared cell.
    pub fn value(&self) -> Option<String> {
        (self.key != "empty").then(|| self.key.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusLabels {
    pub actor_id: Uuid,
    pub column_id: Uuid,
    pub choices: Vec<StatusChoice>,
    pub can_edit: bool,
}

/// Account-level labels copied into a newly created Status column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusDefaultLabel {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusDefaults {
    pub revision: i64,
    pub labels: Vec<StatusDefaultLabel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveStatusDefaults {
    pub expected_revision: i64,
    pub labels: Vec<StatusDefaultLabel>,
}

pub fn checked_status_defaults(defaults: StatusDefaults) -> Result<StatusDefaults, EditError> {
    let mut ids = std::collections::HashSet::new();
    if defaults.revision < 1
        || defaults.labels.is_empty()
        || defaults.labels.len() > 250
        || defaults.labels.iter().any(|label| {
            label.id.is_empty()
                || label.id.len() > 128
                || !ids.insert(label.id.as_str())
                || label.name.is_empty()
                || label.name.encode_utf16().count() > 160
                || label.color.len() != 7
                || !label.color.starts_with('#')
                || !label.color[1..]
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err(EditError::Transport);
    }
    Ok(defaults)
}

impl SaveStatusDefaults {
    pub fn checked(self, saved: &StatusDefaults) -> Result<StatusDefaults, EditError> {
        if saved.revision <= self.expected_revision
            || saved.labels.len() != self.labels.len()
            || saved
                .labels
                .iter()
                .zip(&self.labels)
                .any(|(accepted, sent)| {
                    accepted.id != sent.id
                        || accepted.name != sent.name
                        || accepted.color != sent.color
                })
        {
            return Err(EditError::Transport);
        }
        Ok(saved.clone())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusLabelEdit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// The accepted palette choice and, when available, its transaction's revisions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedStatusLabel {
    #[serde(flatten)]
    pub choice: StatusChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisions: Option<StatusLabelRevisions>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusLabelRevisions {
    pub previous_board_revision: i64,
    pub board_revision: i64,
    pub previous_column_revision: i64,
    pub column_revision: i64,
}

impl StatusLabelRevisions {
    pub fn is_valid(&self) -> bool {
        let board_delta = self
            .board_revision
            .checked_sub(self.previous_board_revision);
        let column_delta = self
            .column_revision
            .checked_sub(self.previous_column_revision);
        self.previous_board_revision > 0
            && self.previous_column_revision > 0
            && matches!(board_delta, Some(0 | 1))
            && board_delta == column_delta
    }
}

impl SavedStatusLabel {
    pub fn checked_choice(self, key: &str, edit: &StatusLabelEdit) -> Result<Self, EditError> {
        if self.choice.key != key
            || edit.label.as_ref().is_some_and(|s| s != &self.choice.label)
            || edit.color.as_ref().is_some_and(|s| s != &self.choice.color)
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}

/// The Status value and the item's current shared revision, including an empty cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusCell {
    pub item_id: Uuid,
    pub revision: i64,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub value: Option<String>,
}

/// A clear is explicitly `null`; an absent value is a malformed request.
/// Any known positive item revision may submit this scalar value.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusEdit {
    pub revision: i64,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<Uuid>,
}

#[cfg(test)]
mod tests {
    use super::{StatusChoice, StatusEdit, StatusLabelEdit};
    use serde_json::{from_value, json, to_value};

    #[test]
    fn clearing_requires_an_explicit_null() {
        let clear = json!({"revision": 3, "value": null});
        let edit: StatusEdit = from_value(clear.clone()).unwrap();
        assert_eq!(to_value(edit).unwrap(), clear);
        assert!(from_value::<StatusEdit>(json!({"revision": 3})).is_err());
        let tracked =
            json!({"revision": 3, "value": null, "operation_id": super::Uuid::from_u128(42)});
        let edit: StatusEdit = from_value(tracked.clone()).unwrap();
        assert_eq!(to_value(edit).unwrap(), tracked);
    }

    #[test]
    fn label_patch_omits_untouched_fields_and_default_maps_to_clear() {
        let patch: StatusLabelEdit = from_value(json!({"label":""})).unwrap();
        assert_eq!(to_value(patch).unwrap(), json!({"label":""}));
        assert!(from_value::<StatusLabelEdit>(json!({"position":2})).is_err());
        let choice = StatusChoice {
            key: "empty".into(),
            label: "Unassigned".into(),
            color: "#123456".into(),
            state: 0,
        };
        assert_eq!(choice.value(), None);
    }
}
