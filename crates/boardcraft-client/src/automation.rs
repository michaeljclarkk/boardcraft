use crate::*;

#[cfg(not(target_family = "wasm"))]
#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct EnabledEdit {
    expected_revision: i64,
    enabled: bool,
}
#[cfg(not(target_family = "wasm"))]
#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct ArchivedEdit {
    expected_revision: i64,
    archived: bool,
}
#[cfg(not(target_family = "wasm"))]
#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct HistoryQuery {
    rule_id: Option<String>,
    offset: i64,
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn automation_catalog(
        &self,
        board: uuid::Uuid,
    ) -> Result<AutomationCatalog, super::EditError> {
        let (catalog, _): (AutomationCatalog, _) = self.gql_as(
            "GET",
            &format!("/navigation/boards/{board}/automation/catalog"),
            None,
        )?;
        Ok(catalog)
    }

    pub fn list_automation_rules(
        &self,
        board: uuid::Uuid,
        archived: bool,
        offset: i64,
    ) -> Result<Vec<AutomationRule>, super::EditError> {
        let (rules, _): (Vec<AutomationRule>, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/boards/{board}/automation/rules?archived={archived}&offset={offset}"
            ),
            None,
        )?;
        Ok(rules)
    }

    pub fn save_automation_rule(
        &self,
        board: uuid::Uuid,
        input: &SaveAutomationRule,
    ) -> Result<AutomationRule, super::EditError> {
        let (rule, _): (AutomationRule, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/automation/rules"),
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(rule)
    }

    pub fn resolve_automation_rule(
        &self,
        board: uuid::Uuid,
        input: &ResolveAutomationRule,
    ) -> Result<AutomationRule, super::EditError> {
        let (rule, _): (AutomationRule, _) = self.gql_as(
            "POST",
            &format!(
                "/navigation/boards/{board}/automation/rules/{}/resolve",
                input.id
            ),
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(rule)
    }

    pub fn set_automation_rule_enabled(
        &self,
        board: uuid::Uuid,
        id: &str,
        expected_revision: i64,
        enabled: bool,
    ) -> Result<AutomationRule, super::EditError> {
        let (rule, _): (AutomationRule, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/automation/rules/{id}/enabled"),
            Some(
                serde_json::to_value(EnabledEdit {
                    expected_revision,
                    enabled,
                })
                .map_err(|_| super::EditError::InvalidDraft)?,
            ),
        )?;
        Ok(rule)
    }

    pub fn set_automation_rule_archived(
        &self,
        board: uuid::Uuid,
        id: &str,
        expected_revision: i64,
        archived: bool,
    ) -> Result<AutomationRule, super::EditError> {
        let (rule, _): (AutomationRule, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/automation/rules/{id}/archived"),
            Some(
                serde_json::to_value(ArchivedEdit {
                    expected_revision,
                    archived,
                })
                .map_err(|_| super::EditError::InvalidDraft)?,
            ),
        )?;
        Ok(rule)
    }

    pub fn automation_history(
        &self,
        board: uuid::Uuid,
        rule_id: Option<&str>,
        offset: i64,
    ) -> Result<AutomationHistory, super::EditError> {
        let (history, _): (AutomationHistory, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/automation/history"),
            Some(
                serde_json::to_value(HistoryQuery {
                    rule_id: rule_id.map(str::to_owned),
                    offset,
                })
                .map_err(|_| super::EditError::InvalidDraft)?,
            ),
        )?;
        Ok(history)
    }
}
