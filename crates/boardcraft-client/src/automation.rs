use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn automation_catalog(
        &self,
        board: uuid::Uuid,
    ) -> Result<AutomationCatalog, super::EditError> {
        self.send_op_value(ops::automation::catalog(board)?)
    }

    pub fn list_automation_rules(
        &self,
        board: uuid::Uuid,
        archived: bool,
        offset: i64,
    ) -> Result<Vec<AutomationRule>, super::EditError> {
        self.send_op_value(ops::automation::rules(board, archived, offset)?)
    }

    pub fn save_automation_rule(
        &self,
        board: uuid::Uuid,
        input: &SaveAutomationRule,
    ) -> Result<AutomationRule, super::EditError> {
        self.send_op_value(ops::automation::save(board, input)?)
    }

    pub fn resolve_automation_rule(
        &self,
        board: uuid::Uuid,
        input: &ResolveAutomationRule,
    ) -> Result<AutomationRule, super::EditError> {
        self.send_op_value(ops::automation::resolve(board, input)?)
    }

    pub fn set_automation_rule_enabled(
        &self,
        board: uuid::Uuid,
        id: &str,
        expected_revision: i64,
        enabled: bool,
    ) -> Result<AutomationRule, super::EditError> {
        self.send_op_value(ops::automation::set_enabled(
            board,
            id,
            expected_revision,
            enabled,
        )?)
    }

    pub fn set_automation_rule_archived(
        &self,
        board: uuid::Uuid,
        id: &str,
        expected_revision: i64,
        archived: bool,
    ) -> Result<AutomationRule, super::EditError> {
        self.send_op_value(ops::automation::set_archived(
            board,
            id,
            expected_revision,
            archived,
        )?)
    }

    pub fn automation_history(
        &self,
        board: uuid::Uuid,
        rule_id: Option<&str>,
        offset: i64,
    ) -> Result<AutomationHistory, super::EditError> {
        self.send_op_value(ops::automation::history(board, rule_id, offset)?)
    }
}
