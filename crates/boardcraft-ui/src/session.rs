//! Transport boundary used by the single shared board UI.
use crate::automation::{AutomationFuture, AutomationTransport};
use boardcraft_mobile_edit_client::{
    ArchiveRead, AutomationCatalog, AutomationHistory, AutomationRule, EditError, MainTableRead,
    NameEdit, SaveAutomationRule, SavedItem, SavedView, StatusCell, StatusChoice, StatusEdit,
    StatusLabelEdit, StatusLabels, StatusTable, TableCommand, ViewFilters,
};
use gpui_kit::BackgroundExecutor;
use std::rc::Rc;
use uuid::Uuid;

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub use native::NativeSessionTransport;

pub type BoardFuture<T> = AutomationFuture<T>;

/// Shells implement I/O; screen state, controls and result handling stay shared.
pub trait BoardTransport: AutomationTransport {
    fn table(&self, board: Uuid) -> BoardFuture<MainTableRead>;
    fn command(&self, board: Uuid, command: TableCommand) -> BoardFuture<()>;
    fn recovery(
        &self,
        board: Uuid,
        trash: bool,
        cursor: Option<(i64, i64)>,
    ) -> BoardFuture<ArchiveRead>;
    fn name_for_retry(&self, board: Uuid, item: Uuid) -> BoardFuture<SavedItem>;
    fn rename(&self, board: Uuid, item: Uuid, edit: NameEdit) -> BoardFuture<SavedItem>;
    fn read_status(&self, board: Uuid) -> BoardFuture<StatusTable>;
    fn set_status(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: StatusEdit,
    ) -> BoardFuture<StatusCell>;
    fn read_status_labels(&self, board: Uuid, column: Uuid) -> BoardFuture<StatusLabels>;
    fn save_status_label(
        &self,
        board: Uuid,
        column: Uuid,
        key: String,
        edit: StatusLabelEdit,
    ) -> BoardFuture<StatusChoice>;
    fn list_views(&self, board: Uuid) -> BoardFuture<Vec<SavedView>>;
    fn save_view(
        &self,
        board: Uuid,
        id: Uuid,
        name: String,
        filter: String,
        filters: ViewFilters,
    ) -> BoardFuture<SavedView>;
    fn read_label_draft(&self, key: String) -> BoardFuture<Option<String>>;
    fn update_label_draft(
        &self,
        key: String,
        expected: Option<String>,
        wanted: Option<String>,
    ) -> BoardFuture<bool>;
}

#[derive(Clone)]
pub struct Session {
    transport: Rc<dyn BoardTransport>,
}

impl Session {
    pub fn new(transport: Rc<dyn BoardTransport>) -> Self {
        Self { transport }
    }

    pub async fn read_label_draft(&self, key: String) -> Result<Option<String>, ()> {
        self.transport.read_label_draft(key).await.map_err(|_| ())
    }

    pub async fn update_label_draft(
        &self,
        key: String,
        expected: Option<String>,
        wanted: Option<String>,
    ) -> Result<bool, ()> {
        self.transport
            .update_label_draft(key, expected, wanted)
            .await
            .map_err(|_| ())
    }
}

impl AutomationTransport for Session {
    fn catalog(&self, board: Uuid) -> AutomationFuture<AutomationCatalog> {
        self.transport.catalog(board)
    }
    fn rules(
        &self,
        board: Uuid,
        archived: bool,
        offset: i64,
    ) -> AutomationFuture<Vec<AutomationRule>> {
        self.transport.rules(board, archived, offset)
    }
    fn history(
        &self,
        board: Uuid,
        rule: Option<String>,
        offset: i64,
    ) -> AutomationFuture<AutomationHistory> {
        self.transport.history(board, rule, offset)
    }
    fn save(&self, board: Uuid, input: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
        self.transport.save(board, input)
    }
    fn set_enabled(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        enabled: bool,
    ) -> AutomationFuture<AutomationRule> {
        self.transport.set_enabled(board, id, revision, enabled)
    }
    fn set_archived(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        archived: bool,
    ) -> AutomationFuture<AutomationRule> {
        self.transport.set_archived(board, id, revision, archived)
    }
}

pub(crate) async fn table(
    binding: &Session,
    board: Uuid,
    _: &BackgroundExecutor,
) -> Result<MainTableRead, EditError> {
    binding.transport.table(board).await
}
pub(crate) async fn command(
    binding: &Session,
    board: Uuid,
    command: &TableCommand,
    _: &BackgroundExecutor,
) -> Result<(), EditError> {
    binding.transport.command(board, command.clone()).await
}
pub(crate) async fn recovery(
    binding: &Session,
    board: Uuid,
    trash: bool,
    cursor: Option<(i64, i64)>,
    _: &BackgroundExecutor,
) -> Result<ArchiveRead, EditError> {
    binding.transport.recovery(board, trash, cursor).await
}
pub(crate) async fn name_for_retry(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    _: &BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    binding.transport.name_for_retry(board, item).await
}
pub(crate) async fn rename(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    edit: &NameEdit,
    _: &BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    binding.transport.rename(board, item, edit.clone()).await
}
pub(crate) async fn read_status(
    binding: &Session,
    board: Uuid,
    _: &BackgroundExecutor,
) -> Result<StatusTable, EditError> {
    binding.transport.read_status(board).await
}
pub(crate) async fn set_status(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    edit: &StatusEdit,
    _: &BackgroundExecutor,
) -> Result<StatusCell, EditError> {
    binding
        .transport
        .set_status(board, column, item, edit.clone())
        .await
}
pub(crate) async fn read_status_labels(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    _: &BackgroundExecutor,
) -> Result<StatusLabels, EditError> {
    binding.transport.read_status_labels(board, column).await
}
pub(crate) async fn save_status_label(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    key: &str,
    edit: &StatusLabelEdit,
    _: &BackgroundExecutor,
) -> Result<StatusChoice, EditError> {
    binding
        .transport
        .save_status_label(board, column, key.into(), edit.clone())
        .await
}
pub(crate) async fn list_views(
    binding: &Session,
    board: Uuid,
    _: &BackgroundExecutor,
) -> Result<Vec<SavedView>, EditError> {
    binding.transport.list_views(board).await
}
pub(crate) async fn save_view(
    binding: &Session,
    board: Uuid,
    id: Uuid,
    name: &str,
    filter: &str,
    filters: &ViewFilters,
    _: &BackgroundExecutor,
) -> Result<SavedView, EditError> {
    binding
        .transport
        .save_view(board, id, name.into(), filter.into(), filters.clone())
        .await
}

#[cfg(test)]
mod synthetic;
