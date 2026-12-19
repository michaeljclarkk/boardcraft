//! The native HTTP adapter shared by desktop and Android.
use super::*;
use boardcraft_client::EditClient;
use gpui_kit::BackgroundExecutor;

pub struct NativeAutomationTransport {
    client: EditClient,
    executor: BackgroundExecutor,
}

impl NativeAutomationTransport {
    pub fn new(client: EditClient, executor: BackgroundExecutor) -> Self {
        Self { client, executor }
    }

    fn request<T: Send + 'static>(
        &self,
        call: impl FnOnce(EditClient) -> Result<T, EditError> + Send + 'static,
    ) -> AutomationFuture<T> {
        let client = self.client.clone();
        let task = self.executor.spawn(async move { call(client) });
        Box::pin(async move { task.await })
    }
}

impl AutomationTransport for NativeAutomationTransport {
    fn catalog(&self, board: Uuid) -> AutomationFuture<AutomationCatalog> {
        self.request(move |client| client.automation_catalog(board))
    }

    fn rules(
        &self,
        board: Uuid,
        archived: bool,
        offset: i64,
    ) -> AutomationFuture<Vec<AutomationRule>> {
        self.request(move |client| client.list_automation_rules(board, archived, offset))
    }

    fn history(
        &self,
        board: Uuid,
        rule: Option<String>,
        offset: i64,
    ) -> AutomationFuture<AutomationHistory> {
        self.request(move |client| client.automation_history(board, rule.as_deref(), offset))
    }

    fn save(&self, board: Uuid, input: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
        self.request(move |client| client.save_automation_rule(board, &input))
    }

    fn resolve(
        &self,
        board: Uuid,
        input: boardcraft_client::ResolveAutomationRule,
    ) -> AutomationFuture<AutomationRule> {
        self.request(move |client| client.resolve_automation_rule(board, &input))
    }

    fn set_enabled(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        enabled: bool,
    ) -> AutomationFuture<AutomationRule> {
        self.request(move |client| {
            client.set_automation_rule_enabled(board, &id, revision, enabled)
        })
    }

    fn set_archived(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        archived: bool,
    ) -> AutomationFuture<AutomationRule> {
        self.request(move |client| {
            client.set_automation_rule_archived(board, &id, revision, archived)
        })
    }
}
