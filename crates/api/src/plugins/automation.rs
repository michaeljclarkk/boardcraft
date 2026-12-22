//! Board-scoped building blocks for the native automation editor.
use serde::{Deserialize, Serialize};

pub use crate::{
    AutomationAction, AutomationActionKind, AutomationCondition, AutomationConditionOperator,
    AutomationDateBasis, AutomationRecipient, AutomationTrigger, AutomationTriggerKind,
};

/// A named choice in exactly one picker. Selection copies the block into an
/// editable draft. The board owner reviews it before the normal save checks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationExtension {
    /// Installation ID assigned by Boardcraft. Leave empty in the manifest.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
    /// Short label shown in the picker.
    pub name: String,
    /// A preconfigured event and optional transition filters.
    pub trigger: Option<AutomationTrigger>,
    /// A test against a board column.
    pub condition: Option<AutomationCondition>,
    /// An operation to add to the rule or a conditional group.
    pub action: Option<AutomationAction>,
}

impl AutomationExtension {
    /// Validate manifest structure before attribution. Board-specific values are checked on save.
    pub fn is_valid(&self) -> bool {
        self.plugin_id.is_empty()
            && !self.name.is_empty()
            && self.name.trim() == self.name
            && self.name.chars().count() <= 80
            && !self.name.chars().any(char::is_control)
            && matches!(
                (&self.trigger, &self.condition, &self.action),
                (Some(_), None, None) | (None, Some(_), None) | (None, None, Some(_))
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_choice_targets_exactly_one_picker() {
        let mut block: AutomationExtension = serde_json::from_value(serde_json::json!({
            "name": "Submitted for review",
            "trigger": {"kind":"column_changed", "column_id":"Name", "value":"Review"}
        }))
        .unwrap();
        assert!(block.is_valid());
        block.plugin_id = "another-plugin".into();
        assert!(!block.is_valid());
        block.plugin_id.clear();
        block.condition = Some(AutomationCondition {
            column_id: "Name".into(),
            operator: AutomationConditionOperator::IsNotEmpty,
            value: None,
        });
        assert!(!block.is_valid());
        block.trigger = None;
        assert!(block.is_valid());
        block.name.clear();
        assert!(!block.is_valid());
        block.name = "Empty".into();
        block.condition = None;
        assert!(!block.is_valid());
    }
}
