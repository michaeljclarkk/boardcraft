//! Same-origin browser I/O for the shared Rust screens.
use crate::{binding, session};
use boardcraft_client::*;
use boardcraft_ui::{
    automation::{AutomationFuture, AutomationTransport},
    session::{
        BoardFuture, BoardTransport, ColumnSaveFuture, ExtractionFuture, ItemImportFuture,
        SelectionExportFuture, StoredCellDraft,
    },
};
use gpui_kit::BackgroundExecutor;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use uuid::Uuid;
use wasm_bindgen::{JsCast, closure::Closure};

// Fetch does not expose request-body progress. XHR reports actual upload
// bytes, including the encoded attachment, on the same bound GraphQL route.
struct PostRequest {
    xhr: web_sys::XmlHttpRequest,
    upload: web_sys::XmlHttpRequestUpload,
    _listener: Closure<dyn FnMut(web_sys::ProgressEvent)>,
}

impl Drop for PostRequest {
    fn drop(&mut self) {
        self.upload.set_onprogress(None);
        if self.xhr.ready_state() != web_sys::XmlHttpRequest::DONE {
            let _ = self.xhr.abort();
        }
    }
}

#[derive(Clone)]
pub(super) struct BrowserSessionTransport {
    pub(super) binding: String,
    pub(super) executor: BackgroundExecutor,
}
impl BrowserSessionTransport {
    pub(super) fn new(binding: String, executor: BackgroundExecutor) -> Self {
        Self { binding, executor }
    }

    async fn upload_post<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        input: &impl serde::Serialize,
        progress: Arc<AtomicUsize>,
    ) -> Result<T, EditError> {
        let (call, body) = gql::post_upload(path, input)?;
        let xhr = web_sys::XmlHttpRequest::new().map_err(|_| EditError::Transport)?;
        xhr.open_with_async("POST", "/web/api/graphql", true)
            .map_err(|_| EditError::Transport)?;
        xhr.set_timeout(12_000);
        xhr.set_request_header("Boardcraft-Web", &self.binding)
            .map_err(|_| EditError::Transport)?;
        xhr.set_request_header("Content-Type", "application/json")
            .map_err(|_| EditError::Transport)?;
        let upload = xhr.upload().map_err(|_| EditError::Transport)?;
        let token = progress.clone();
        let listener = Closure::new(move |event: web_sys::ProgressEvent| {
            if event.length_computable() && event.total() > 0. {
                let percent = (100. * event.loaded() / event.total()) as usize;
                token.fetch_max(percent.min(100), Ordering::AcqRel);
            }
        });
        upload.set_onprogress(Some(listener.as_ref().unchecked_ref()));
        let request = PostRequest {
            xhr,
            upload,
            _listener: listener,
        };
        if progress.load(Ordering::Acquire) == usize::MAX {
            return Err(EditError::Transport);
        }
        request
            .xhr
            .send_with_opt_str(Some(&body))
            .map_err(|_| EditError::Transport)?;
        drop(body);
        while request.xhr.ready_state() != web_sys::XmlHttpRequest::DONE {
            if progress.load(Ordering::Acquire) == usize::MAX {
                return Err(EditError::Transport);
            }
            self.executor
                .timer(std::time::Duration::from_millis(25))
                .await;
        }
        let status = request.xhr.status().map_err(|_| EditError::Transport)?;
        let text = request
            .xhr
            .response_text()
            .map_err(|_| EditError::Transport)?
            .unwrap_or_default();
        match status {
            200..=299 => (),
            0 => return Err(EditError::Transport),
            401 => return Err(EditError::SessionRejected),
            403 => return Err(EditError::PermissionDenied),
            404 => return Err(EditError::Missing),
            409 => return Err(EditError::Conflict),
            422 => return Err(EditError::from_validation_body(&text)),
            503 => return Err(EditError::AccessUnavailable),
            _ => return Err(EditError::HostFault),
        }
        let reply = serde_json::from_str(&text).map_err(|_| EditError::Transport)?;
        gql::decode(&call, &reply).map(|(result, _)| result)
    }
}
impl AutomationTransport for BrowserSessionTransport {
    fn catalog(&self, board: Uuid) -> AutomationFuture<AutomationCatalog> {
        let s = self.clone();
        Box::pin(async move { session::automation_catalog(&s.binding, board, &s.executor).await })
    }
    fn rules(
        &self,
        board: Uuid,
        archived: bool,
        offset: i64,
    ) -> AutomationFuture<Vec<AutomationRule>> {
        let s = self.clone();
        Box::pin(async move {
            session::automation_rules(&s.binding, board, archived, offset, &s.executor).await
        })
    }
    fn history(
        &self,
        board: Uuid,
        rule: Option<String>,
        offset: i64,
    ) -> AutomationFuture<AutomationHistory> {
        let s = self.clone();
        Box::pin(async move {
            session::automation_history(&s.binding, board, rule.as_deref(), offset, &s.executor)
                .await
        })
    }
    fn save(&self, board: Uuid, input: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
        let s = self.clone();
        Box::pin(async move {
            session::save_automation_rule(&s.binding, board, &input, &s.executor).await
        })
    }
    fn resolve(
        &self,
        board: Uuid,
        input: boardcraft_client::ResolveAutomationRule,
    ) -> AutomationFuture<AutomationRule> {
        let s = self.clone();
        Box::pin(async move {
            session::resolve_automation_rule(&s.binding, board, &input, &s.executor).await
        })
    }
    fn set_enabled(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        enabled: bool,
    ) -> AutomationFuture<AutomationRule> {
        let s = self.clone();
        Box::pin(async move {
            session::set_automation_enabled(&s.binding, board, &id, revision, enabled, &s.executor)
                .await
        })
    }
    fn set_archived(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        archived: bool,
    ) -> AutomationFuture<AutomationRule> {
        let s = self.clone();
        Box::pin(async move {
            session::set_automation_archived(
                &s.binding,
                board,
                &id,
                revision,
                archived,
                &s.executor,
            )
            .await
        })
    }
}
impl BoardTransport for BrowserSessionTransport {
    fn web_origin(&self) -> String {
        web_sys::window()
            .and_then(|w| w.location().origin().ok())
            .unwrap_or_default()
    }

    fn monday_account_details(
        &self,
        run_id: String,
        team: bool,
        search: String,
        offset: i32,
    ) -> ItemImportFuture<boardcraft_client::AccountImportDetails> {
        let s = self.clone();
        Box::pin(async move {
            session::monday_account_details(&s.binding, run_id, team, search, offset, &s.executor)
                .await
        })
    }
    fn monday_account_file(&self, run_id: String, path: String) -> ItemImportFuture<String> {
        let s = self.clone();
        Box::pin(async move {
            session::monday_account_file(&s.binding, run_id, path, &s.executor).await
        })
    }
    fn monday_account_catalog(&self) -> ItemImportFuture<boardcraft_client::AccountImportCatalog> {
        let s = self.clone();
        Box::pin(async move { session::monday_account_catalog(&s.binding, &s.executor).await })
    }
    fn upload_monday_account_chunk(
        &self,
        upload_id: Uuid,
        file_name: String,
        offset: u64,
        total: u64,
        bytes: Vec<u8>,
        cancel: bool,
    ) -> ItemImportFuture<String> {
        let s = self.clone();
        Box::pin(async move {
            session::upload_monday_account_chunk(
                &s.binding,
                upload_id,
                file_name,
                offset,
                total,
                bytes,
                cancel,
                &s.executor,
            )
            .await
        })
    }
    fn monday_account_progress(
        &self,
        cancel: bool,
        paused: Option<bool>,
    ) -> ItemImportFuture<String> {
        let s = self.clone();
        Box::pin(async move {
            session::monday_account_progress(&s.binding, cancel, paused, &s.executor).await
        })
    }
    fn import_monday_account(
        &self,
        file_name: String,
        subdomain: String,
        skip_existing: bool,
    ) -> ItemImportFuture<String> {
        let s = self.clone();
        Box::pin(async move {
            session::import_monday_account(
                &s.binding,
                &file_name,
                &subdomain,
                skip_existing,
                &s.executor,
            )
            .await
        })
    }
    fn upload_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        name: String,
        bytes: Vec<u8>,
    ) -> ItemImportFuture<ItemImportRecord> {
        let s = self.clone();
        Box::pin(async move {
            session::upload_item_import(&s.binding, board, id, &name, &bytes, &s.executor).await
        })
    }
    fn read_item_import_sheet(
        &self,
        board: Uuid,
        id: Uuid,
        header_row: u32,
        sheet: Option<String>,
    ) -> ItemImportFuture<ItemImportRecord> {
        let s = self.clone();
        Box::pin(async move {
            session::read_item_import(
                &s.binding,
                board,
                id,
                header_row,
                sheet.as_deref(),
                &s.executor,
            )
            .await
        })
    }
    fn recent_item_imports(&self, board: Uuid) -> ItemImportFuture<Vec<ItemImportRecord>> {
        let s = self.clone();
        Box::pin(async move { session::recent_item_imports(&s.binding, board, &s.executor).await })
    }
    fn validate_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        revision: i64,
        config: ItemImportConfig,
        new_board_name: Option<String>,
    ) -> ItemImportFuture<ItemImportRecord> {
        let s = self.clone();
        Box::pin(async move {
            session::validate_item_import(
                &s.binding,
                board,
                id,
                revision,
                &config,
                new_board_name.as_deref(),
                &s.executor,
            )
            .await
        })
    }
    fn apply_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        revision: i64,
    ) -> ItemImportFuture<ItemImportRecord> {
        let s = self.clone();
        Box::pin(async move {
            session::apply_item_import(&s.binding, board, id, revision, &s.executor).await
        })
    }

    fn extraction_availability(&self) -> BoardFuture<ExtractionAvailability> {
        let s = self.clone();
        Box::pin(async move { session::extraction_availability(&s.binding, &s.executor).await })
    }

    fn run_column_extraction(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: ExtractionRequest,
    ) -> ExtractionFuture<ExtractionResult> {
        let s = self.clone();
        Box::pin(async move {
            session::run_column_extraction(&s.binding, board, item, column, &input, &s.executor)
                .await
        })
    }

    fn save_extracted_value(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: SaveExtractedValue,
    ) -> ExtractionFuture<TypedCell> {
        let s = self.clone();
        Box::pin(async move {
            session::save_extracted_value(&s.binding, board, item, column, &input, &s.executor)
                .await
        })
    }
    fn time_tracking_history(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        offset: u32,
    ) -> BoardFuture<TrackedHistory> {
        let s = self.clone();
        Box::pin(async move {
            session::time_tracking_history(&s.binding, board, item, column, offset, &s.executor)
                .await
        })
    }

    fn change_time_session(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: ChangeTimeSession,
    ) -> BoardFuture<TimeSessionOutcome> {
        let s = self.clone();
        Box::pin(async move {
            session::change_time_session(&s.binding, board, item, column, &input, &s.executor).await
        })
    }
    fn mirror_choices(
        &self,
        board: Uuid,
        connection_column: Uuid,
    ) -> BoardFuture<Vec<MirrorBoardChoice>> {
        let s = self.clone();
        Box::pin(async move {
            session::mirror_choices(&s.binding, board, connection_column, &s.executor).await
        })
    }
    fn connection_preview(&self, board: Uuid, item: Uuid) -> BoardFuture<ConnectionPreview> {
        let s = self.clone();
        Box::pin(
            async move { session::connection_preview(&s.binding, board, item, &s.executor).await },
        )
    }
    fn connection_boards(
        &self,
        board: Uuid,
        search: String,
        offset: u32,
    ) -> BoardFuture<ConnectionBoardPage> {
        let s = self.clone();
        Box::pin(async move {
            session::connection_boards(&s.binding, board, &search, offset, &s.executor).await
        })
    }
    fn connection_items(
        &self,
        board: Uuid,
        column: Uuid,
        target_board: Uuid,
        search: String,
        offset: u32,
    ) -> BoardFuture<ConnectionItemPage> {
        let s = self.clone();
        Box::pin(async move {
            session::connection_items(
                &s.binding,
                board,
                column,
                target_board,
                &search,
                offset,
                &s.executor,
            )
            .await
        })
    }
    fn connection_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
    ) -> BoardFuture<ConnectionCell> {
        let s = self.clone();
        Box::pin(async move {
            session::connection_cell(&s.binding, board, column, item, &s.executor).await
        })
    }
    fn save_connections(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: SaveBoardConnections,
    ) -> BoardFuture<ConnectionCell> {
        let s = self.clone();
        Box::pin(async move {
            session::save_connections(&s.binding, board, column, item, &input, &s.executor).await
        })
    }
    fn read_files(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        offset: u32,
    ) -> BoardFuture<FilePage> {
        let s = self.clone();
        Box::pin(async move {
            session::read_files(&s.binding, board, column, item, offset, &s.executor).await
        })
    }
    fn upload_file(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: UploadColumnFile,
    ) -> BoardFuture<FileEntry> {
        let s = self.clone();
        Box::pin(async move {
            session::upload_file(&s.binding, board, column, item, &input, &s.executor).await
        })
    }
    fn remove_file(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        file: Uuid,
        input: RemoveColumnFile,
    ) -> BoardFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            session::remove_file(&s.binding, board, column, item, file, &input, &s.executor).await
        })
    }
    fn read_file(&self, board: Uuid, column: Uuid, item: Uuid, file: Uuid) -> BoardFuture<Vec<u8>> {
        let s = self.clone();
        Box::pin(async move {
            session::read_file(&s.binding, board, column, item, file, &s.executor).await
        })
    }
    fn export_board_file(&self, board: Uuid, excel: bool) -> SelectionExportFuture {
        let s = self.clone();
        Box::pin(async move {
            session::export_sheet(&s.binding, board, &[], Some(excel), &s.executor)
                .await
                .map_err(SelectionExportError::into_message)
        })
    }
    fn export_selection(&self, board: Uuid, ids: Vec<Uuid>) -> SelectionExportFuture {
        let s = self.clone();
        Box::pin(async move {
            session::export_sheet(&s.binding, board, &ids, None, &s.executor)
                .await
                .map_err(SelectionExportError::into_message)
        })
    }
    fn stored_cell_drafts(&self, actor: Uuid, board: Uuid) -> BoardFuture<Vec<StoredCellDraft>> {
        Box::pin(async move {
            binding::stored_cell_drafts(actor, board)
                .await
                .map_err(|_| EditError::Transport)
        })
    }
    fn read_columns(&self, board: Uuid) -> BoardFuture<ColumnTable> {
        let s = self.clone();
        Box::pin(async move { session::read_columns(&s.binding, board, &s.executor).await })
    }
    fn column_structure(&self, board: Uuid) -> BoardFuture<Option<ColumnTable>> {
        let s = self.clone();
        Box::pin(async move {
            session::column_structure(&s.binding, board, false, &s.executor)
                .await
                .map(Some)
        })
    }
    fn selection_columns(&self, board: Uuid) -> BoardFuture<Option<ColumnTable>> {
        let s = self.clone();
        Box::pin(async move {
            session::column_structure(&s.binding, board, true, &s.executor)
                .await
                .map(Some)
        })
    }
    fn create_column(&self, board: Uuid, input: CreateColumn) -> ColumnSaveFuture {
        let s = self.clone();
        Box::pin(
            async move { session::create_column(&s.binding, board, &input, &s.executor).await },
        )
    }
    fn reorder_columns(&self, board: Uuid, input: ReorderColumns) -> BoardFuture<ColumnTable> {
        let s = self.clone();
        Box::pin(
            async move { session::reorder_columns(&s.binding, board, &input, &s.executor).await },
        )
    }
    fn set_column_state(
        &self,
        board: Uuid,
        column: Uuid,
        input: SetColumnState,
    ) -> BoardFuture<ColumnTable> {
        let s = self.clone();
        Box::pin(async move {
            session::set_column_state(&s.binding, board, column, &input, &s.executor).await
        })
    }
    fn save_dropdown_options(
        &self,
        board: Uuid,
        column: Uuid,
        input: SaveDropdownOptions,
    ) -> BoardFuture<ColumnTable> {
        let s = self.clone();
        Box::pin(async move {
            session::save_dropdown_options(&s.binding, board, column, &input, &s.executor).await
        })
    }
    fn save_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: CellEdit,
    ) -> BoardFuture<TypedCell> {
        let s = self.clone();
        Box::pin(async move {
            session::save_cell(&s.binding, board, column, item, &edit, &s.executor).await
        })
    }
    fn run_button(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        click_id: Uuid,
    ) -> BoardFuture<ButtonOutcome> {
        let s = self.clone();
        Box::pin(async move {
            session::run_button(&s.binding, board, column, item, click_id, &s.executor).await
        })
    }
    fn list_users(&self, query: String) -> BoardFuture<Vec<boardcraft_client::DirectoryUser>> {
        let s = self.clone();
        Box::pin(async move { session::list_users(&s.binding, &query, &s.executor).await })
    }
    fn list_tags(&self, board: Uuid, query: String) -> BoardFuture<Vec<String>> {
        let s = self.clone();
        Box::pin(async move { session::list_tags(&s.binding, board, &query, &s.executor).await })
    }
    fn table(&self, board: Uuid) -> BoardFuture<MainTableRead> {
        let s = self.clone();
        Box::pin(async move { session::table(&s.binding, board, &s.executor).await })
    }
    fn table_structure(&self, board: Uuid, search: &str) -> BoardFuture<MainTableRead> {
        self.table_structure_with_filters(board, search, &ViewFilters::default())
    }
    fn table_structure_with_filters(
        &self,
        board: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<MainTableRead> {
        let s = self.clone();
        let search = search.to_owned();
        let filters = filters.clone();
        Box::pin(async move {
            session::table_structure(&s.binding, board, &search, &filters, &s.executor).await
        })
    }
    fn table_window(
        &self,
        board: Uuid,
        offset: usize,
        limit: usize,
        search: &str,
    ) -> BoardFuture<TableWindow> {
        self.table_window_with_filters(board, offset, limit, search, &ViewFilters::default())
    }
    fn table_window_with_filters(
        &self,
        board: Uuid,
        offset: usize,
        limit: usize,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<TableWindow> {
        let s = self.clone();
        let search = search.to_owned();
        let filters = filters.clone();
        Box::pin(async move {
            session::table_window(
                &s.binding,
                board,
                offset,
                limit,
                &search,
                &filters,
                &s.executor,
            )
            .await
        })
    }
    fn projected_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<TableWindow> {
        let s = self.clone();
        let search = search.to_owned();
        let filters = filters.clone();
        Box::pin(async move {
            session::projected_table_item(&s.binding, board, item, &search, &filters, &s.executor)
                .await
        })
    }
    fn group_selection(
        &self,
        board: Uuid,
        group: &str,
        search: &str,
    ) -> BoardFuture<GroupSelection> {
        let s = self.clone();
        let group = group.to_owned();
        let search = search.to_owned();
        Box::pin(async move {
            session::group_selection(&s.binding, board, &group, &search, &s.executor).await
        })
    }
    fn range_selection(
        &self,
        board: Uuid,
        anchor: Uuid,
        target: Uuid,
        search: &str,
    ) -> BoardFuture<RangeSelection> {
        let s = self.clone();
        let search = search.to_owned();
        Box::pin(async move {
            session::range_selection(&s.binding, board, anchor, target, &search, &s.executor).await
        })
    }
    fn command(&self, board: Uuid, command: TableCommand) -> BoardFuture<()> {
        let s = self.clone();
        Box::pin(async move { session::command(&s.binding, board, &command, &s.executor).await })
    }
    fn recovery(&self, board: Uuid, request: RecoveryRequest) -> BoardFuture<ArchiveRead> {
        let s = self.clone();
        Box::pin(async move { session::recovery(&s.binding, board, request, &s.executor).await })
    }
    fn name_for_retry(&self, board: Uuid, item: Uuid) -> BoardFuture<SavedItem> {
        let s = self.clone();
        Box::pin(async move { session::name_for_retry(&s.binding, board, item, &s.executor).await })
    }
    fn rename(&self, board: Uuid, item: Uuid, edit: NameEdit) -> BoardFuture<SavedItem> {
        let s = self.clone();
        Box::pin(async move { session::rename(&s.binding, board, item, &edit, &s.executor).await })
    }
    fn read_status(&self, board: Uuid) -> BoardFuture<StatusTable> {
        let s = self.clone();
        Box::pin(async move { session::read_status(&s.binding, board, &s.executor).await })
    }
    fn set_status(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: StatusEdit,
    ) -> BoardFuture<StatusCell> {
        let s = self.clone();
        Box::pin(async move {
            session::set_status(&s.binding, board, column, item, &edit, &s.executor).await
        })
    }
    fn read_status_labels(&self, board: Uuid, column: Uuid) -> BoardFuture<StatusLabels> {
        let s = self.clone();
        Box::pin(async move {
            session::read_status_labels(&s.binding, board, column, &s.executor).await
        })
    }
    fn save_status_label(
        &self,
        board: Uuid,
        column: Uuid,
        key: String,
        edit: StatusLabelEdit,
    ) -> BoardFuture<SavedStatusLabel> {
        let s = self.clone();
        Box::pin(async move {
            session::save_status_label(&s.binding, board, column, &key, &edit, &s.executor).await
        })
    }
    fn read_status_defaults(&self) -> BoardFuture<StatusDefaults> {
        let s = self.clone();
        Box::pin(async move { session::read_status_defaults(&s.binding, &s.executor).await })
    }
    fn save_status_defaults(&self, input: SaveStatusDefaults) -> BoardFuture<StatusDefaults> {
        let s = self.clone();
        Box::pin(
            async move { session::save_status_defaults(&s.binding, &input, &s.executor).await },
        )
    }
    fn read_view_catalog(&self, board: Uuid) -> BoardFuture<ViewCatalog> {
        let s = self.clone();
        Box::pin(async move { session::read_view_catalog(&s.binding, board, &s.executor).await })
    }
    fn save_board_view(&self, board: Uuid, input: SaveBoardView) -> BoardFuture<SavedView> {
        let s = self.clone();
        Box::pin(
            async move { session::save_board_view(&s.binding, board, &input, &s.executor).await },
        )
    }
    fn duplicate_board_view(
        &self,
        board: Uuid,
        view: Uuid,
        input: DuplicateView,
    ) -> BoardFuture<SavedView> {
        let s = self.clone();
        Box::pin(async move {
            session::duplicate_board_view(&s.binding, board, view, &input, &s.executor).await
        })
    }
    fn delete_board_view(&self, board: Uuid, view: Uuid, input: DeleteView) -> BoardFuture<bool> {
        let s = self.clone();
        Box::pin(async move {
            session::delete_board_view(&s.binding, board, view, &input, &s.executor).await
        })
    }
    fn select_board_view(&self, board: Uuid, view: Uuid) -> BoardFuture<ViewCatalog> {
        let s = self.clone();
        Box::pin(
            async move { session::select_board_view(&s.binding, board, view, &s.executor).await },
        )
    }
    fn reorder_board_views(&self, board: Uuid, input: ReorderViews) -> BoardFuture<ViewCatalog> {
        let s = self.clone();
        Box::pin(async move {
            session::reorder_board_views(&s.binding, board, &input, &s.executor).await
        })
    }
    fn read_table_structure(
        &self,
        board: Uuid,
        query: TableViewQuery,
    ) -> BoardFuture<MainTableRead> {
        let s = self.clone();
        Box::pin(async move {
            session::read_table_structure(&s.binding, board, &query, &s.executor).await
        })
    }
    fn read_table_window(
        &self,
        board: Uuid,
        query: TableViewQuery,
        offset: usize,
        limit: usize,
    ) -> BoardFuture<TableWindow> {
        let s = self.clone();
        Box::pin(async move {
            session::read_table_window(&s.binding, board, &query, offset, limit, &s.executor).await
        })
    }
    fn read_projected_table_item(
        &self,
        board: Uuid,
        query: TableViewQuery,
        item: Uuid,
    ) -> BoardFuture<TableWindow> {
        let s = self.clone();
        Box::pin(async move {
            session::read_projected_table_view_item(&s.binding, board, &query, item, &s.executor)
                .await
        })
    }
    fn read_table_group_selection(
        &self,
        board: Uuid,
        query: TableViewQuery,
        group: String,
    ) -> BoardFuture<GroupSelection> {
        let s = self.clone();
        Box::pin(async move {
            session::read_table_group_selection(&s.binding, board, &query, &group, &s.executor)
                .await
        })
    }
    fn read_table_range_selection(
        &self,
        board: Uuid,
        query: TableViewQuery,
        anchor: Uuid,
        target: Uuid,
    ) -> BoardFuture<RangeSelection> {
        let s = self.clone();
        Box::pin(async move {
            session::read_table_range_selection(
                &s.binding,
                board,
                &query,
                anchor,
                target,
                &s.executor,
            )
            .await
        })
    }
    fn map_report(&self, board: Uuid, view: Uuid, query: MapQuery) -> BoardFuture<MapReport> {
        let s = self.clone();
        Box::pin(
            async move { session::map_report(&s.binding, board, view, &query, &s.executor).await },
        )
    }
    fn read_visual_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: VisualQuery,
    ) -> BoardFuture<VisualReport> {
        let s = self.clone();
        Box::pin(async move {
            session::read_visual_report(&s.binding, board, view, &query, &s.executor).await
        })
    }
    fn submit_board_form(
        &self,
        b: Uuid,
        v: Uuid,
        i: SubmitBoardForm,
        u: Vec<BoardFormUpload>,
    ) -> boardcraft_ui::session::FormSubmitFuture {
        let s = self.clone();
        Box::pin(
            async move { session::submit_board_form(&s.binding, b, v, &i, &u, &s.executor).await },
        )
    }
    fn save_board_form(
        &self,
        b: Uuid,
        i: SaveVisualView,
    ) -> boardcraft_ui::session::FormSaveFuture {
        let s = self.clone();
        Box::pin(async move { session::save_board_form(&s.binding, b, &i, &s.executor).await })
    }
    fn item_update_email(&self, b: Uuid, i: Uuid) -> BoardFuture<String> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/conversations/{b}/{i}/email"),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn captured_item_activity(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
        search: String,
    ) -> BoardFuture<boardcraft_client::CapturedActivityPage> {
        let s = self.clone();
        Box::pin(async move {
            let page: boardcraft_client::CapturedActivityPage = session::navigation_request(
                &s.binding,
                "GET",
                &boardcraft_client::captured_activity_path(board, item, offset, &search),
                None,
                &s.executor,
            )
            .await?;
            page.checked(board, item, offset, &search)
        })
    }
    fn read_conversation(&self, b: Uuid, i: Uuid, o: u32) -> BoardFuture<ConversationPage> {
        let s = self.clone();
        Box::pin(async move {
            let page: ConversationPage = session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/conversations/{b}/{i}?offset={o}"),
                None,
                &s.executor,
            )
            .await?;
            page.checked(b, i, o)
        })
    }
    fn read_conversation_replies(
        &self,
        b: Uuid,
        i: Uuid,
        root: Uuid,
        offset: u32,
    ) -> BoardFuture<ConversationReplies> {
        let s = self.clone();
        Box::pin(async move {
            let replies: ConversationReplies = session::navigation_request(
                &s.binding,
                "GET",
                &format!(
                    "/navigation/conversations/{b}/{i}/replies?root_id={root}&offset={offset}"
                ),
                None,
                &s.executor,
            )
            .await?;
            replies.checked(b, i, root, offset)
        })
    }
    fn read_scheduled_updates(&self, b: Uuid, i: Uuid, o: u32) -> BoardFuture<ScheduledPostPage> {
        let s = self.clone();
        Box::pin(async move {
            let page: ScheduledPostPage = session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/conversations/{b}/{i}/scheduled?offset={o}"),
                None,
                &s.executor,
            )
            .await?;
            page.checked(i)
        })
    }
    fn cancel_scheduled_post(
        &self,
        b: Uuid,
        i: Uuid,
        id: Uuid,
        r: u32,
    ) -> BoardFuture<ScheduledPost> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&serde_json::json!({"id": id, "revision": r}))
                .map_err(|_| EditError::InvalidDraft)?;
            let post: ScheduledPost = session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/conversations/{b}/{i}/scheduled/cancel"),
                Some(body),
                &s.executor,
            )
            .await?;
            post.checked(i, id)
        })
    }
    fn retry_scheduled_post(
        &self,
        b: Uuid,
        i: Uuid,
        id: Uuid,
        r: u32,
        scheduled_at: String,
    ) -> BoardFuture<ScheduledPost> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&serde_json::json!({
                "id": id, "revision": r, "scheduled_at": scheduled_at
            }))
            .map_err(|_| EditError::InvalidDraft)?;
            let post: ScheduledPost = session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/conversations/{b}/{i}/scheduled/retry"),
                Some(body),
                &s.executor,
            )
            .await?;
            post.checked(i, id)
        })
    }
    fn publish_scheduled_post(
        &self,
        b: Uuid,
        i: Uuid,
        id: Uuid,
        r: u32,
    ) -> BoardFuture<ScheduledPost> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&serde_json::json!({"id": id, "revision": r}))
                .map_err(|_| EditError::InvalidDraft)?;
            let post: ScheduledPost = session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/conversations/{b}/{i}/scheduled/publish"),
                Some(body),
                &s.executor,
            )
            .await?;
            post.checked(i, id)
        })
    }
    fn edit_scheduled_post(
        &self,
        b: Uuid,
        i: Uuid,
        id: Uuid,
        expected_revision: u32,
        html: String,
        format: String,
    ) -> BoardFuture<ScheduledPost> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&serde_json::json!({
                "id": id, "expected_revision": expected_revision, "html": html, "format": format
            }))
            .map_err(|_| EditError::InvalidDraft)?;
            let post: ScheduledPost = session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/conversations/{b}/{i}/scheduled/edit"),
                Some(body),
                &s.executor,
            )
            .await?;
            post.checked(i, id)
        })
    }
    fn schedule_post_with_progress(
        &self,
        b: Uuid,
        i: Uuid,
        input: SchedulePostInput,
        progress: Arc<AtomicUsize>,
    ) -> BoardFuture<ScheduledPost> {
        let s = self.clone();
        Box::pin(async move {
            if b.is_nil() || i.is_nil() {
                return Err(EditError::InvalidDraft);
            }
            input.validate()?;
            let post: ScheduledPost = s
                .upload_post(
                    &format!("/navigation/conversations/{b}/{i}/scheduled"),
                    &input,
                    progress,
                )
                .await?;
            post.checked(i, input.id)
        })
    }
    fn schedule_post(
        &self,
        b: Uuid,
        i: Uuid,
        input: SchedulePostInput,
    ) -> BoardFuture<ScheduledPost> {
        let s = self.clone();
        Box::pin(async move {
            input.validate()?;
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            let post: ScheduledPost = session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/conversations/{b}/{i}/scheduled"),
                Some(body),
                &s.executor,
            )
            .await?;
            post.checked(i, input.id)
        })
    }
    fn post_seen(
        &self,
        input: boardcraft_client::PostSeenRequest,
    ) -> BoardFuture<boardcraft_client::PostSeenPage> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/conversations/seen",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn read_linked_update(&self, b: Uuid, i: Uuid, p: Uuid) -> BoardFuture<LinkedUpdate> {
        let s = self.clone();
        Box::pin(async move {
            let linked: LinkedUpdate = session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/conversations/{b}/{i}/linked?post_id={p}"),
                None,
                &s.executor,
            )
            .await?;
            linked.checked(b, i, p)
        })
    }
    fn save_post_with_progress(
        &self,
        b: Uuid,
        i: Uuid,
        p: SavePost,
        progress: Arc<AtomicUsize>,
    ) -> BoardFuture<ConversationPage> {
        let s = self.clone();
        Box::pin(async move {
            p.validate()?;
            let page: ConversationPage = s
                .upload_post(&format!("/navigation/conversations/{b}/{i}"), &p, progress)
                .await?;
            page.checked(b, i, 0)
        })
    }
    fn save_post(&self, b: Uuid, i: Uuid, p: SavePost) -> BoardFuture<ConversationPage> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&p).map_err(|_| EditError::InvalidDraft)?;
            let page: ConversationPage = session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/conversations/{b}/{i}"),
                Some(body),
                &s.executor,
            )
            .await?;
            page.checked(b, i, 0)
        })
    }
    fn change_post(&self, b: Uuid, i: Uuid, p: ChangePost) -> BoardFuture<ConversationPage> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&p).map_err(|_| EditError::InvalidDraft)?;
            let page: ConversationPage = session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/conversations/{b}/{i}/change"),
                Some(body),
                &s.executor,
            )
            .await?;
            page.checked(b, i, 0)
        })
    }
    fn read_item_files(&self, b: Uuid, i: Uuid, o: u32) -> BoardFuture<FilePage> {
        let s = self.clone();
        Box::pin(async move { session::read_item_files(&s.binding, b, i, o, &s.executor).await })
    }
    fn upload_item_file(&self, b: Uuid, i: Uuid, input: UploadItemFile) -> BoardFuture<FileEntry> {
        let s = self.clone();
        Box::pin(
            async move { session::upload_item_file(&s.binding, b, i, &input, &s.executor).await },
        )
    }
    fn read_item_file(&self, b: Uuid, i: Uuid, f: Uuid) -> BoardFuture<Vec<u8>> {
        let s = self.clone();
        Box::pin(async move { session::read_item_file(&s.binding, b, i, f, &s.executor).await })
    }
    fn remove_item_file(&self, b: Uuid, i: Uuid, f: Uuid, r: i64) -> BoardFuture<()> {
        let s = self.clone();
        Box::pin(
            async move { session::remove_item_file(&s.binding, b, i, f, r, &s.executor).await },
        )
    }
    fn read_chart_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: VisualQuery,
    ) -> BoardFuture<ChartReport> {
        let s = self.clone();
        Box::pin(async move {
            session::read_chart_report(&s.binding, board, view, &query, &s.executor).await
        })
    }
    fn read_view_facets(&self, board: Uuid, query: ViewFacetsQuery) -> BoardFuture<ViewFacets> {
        let s = self.clone();
        Box::pin(
            async move { session::read_view_facets(&s.binding, board, &query, &s.executor).await },
        )
    }
    fn read_view_principals(
        &self,
        board: Uuid,
        retained: Vec<String>,
    ) -> BoardFuture<Vec<ViewPrincipal>> {
        let s = self.clone();
        Box::pin(async move {
            session::read_view_principals(&s.binding, board, &retained, &s.executor).await
        })
    }
    fn save_map_view(&self, board: Uuid, input: SaveMapView) -> BoardFuture<SavedView> {
        let s = self.clone();
        Box::pin(
            async move { session::save_map_view(&s.binding, board, &input, &s.executor).await },
        )
    }
    fn save_visual_view(&self, board: Uuid, input: SaveVisualView) -> BoardFuture<SavedView> {
        let s = self.clone();
        Box::pin(
            async move { session::save_visual_view(&s.binding, board, &input, &s.executor).await },
        )
    }
    fn create_kanban_item(
        &self,
        board: Uuid,
        view: Uuid,
        input: CreateKanbanItem,
    ) -> BoardFuture<SavedItem> {
        let s = self.clone();
        Box::pin(async move {
            session::create_kanban_item(&s.binding, board, view, &input, &s.executor).await
        })
    }
    fn read_label_draft(&self, key: String) -> BoardFuture<Option<String>> {
        Box::pin(async move {
            binding::read_label_draft(&key)
                .await
                .map_err(|_| EditError::Transport)
        })
    }
    fn update_label_draft(
        &self,
        key: String,
        expected: Option<String>,
        wanted: Option<String>,
    ) -> BoardFuture<bool> {
        Box::pin(async move {
            binding::update_label_draft(&key, expected, wanted)
                .await
                .map_err(|_| EditError::Transport)
        })
    }
}

fn notification_api() -> Option<(web_sys::js_sys::Function, &'static str)> {
    use web_sys::js_sys::{Function, Reflect};
    let window = web_sys::window()?;
    if !window.is_secure_context() {
        return None;
    }
    let api = Reflect::get(window.as_ref(), &"Notification".into())
        .ok()?
        .dyn_into::<Function>()
        .ok()?;
    let permission = Reflect::get(&api, &"permission".into()).ok()?.as_string()?;
    let state = match permission.as_str() {
        "granted" => "granted",
        "denied" => "denied",
        "default" => "default",
        _ => return None,
    };
    Some((api, state))
}

impl boardcraft_ui::workspace::WorkspaceTransport for BrowserSessionTransport {
    fn list_boards(&self) -> boardcraft_ui::workspace::WorkspaceFuture<Vec<BoardRecord>> {
        let s = self.clone();
        Box::pin(async move { session::list(&s.binding, &s.executor).await })
    }
    fn integrations(
        &self,
        board: Uuid,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<Vec<BoardIntegration>> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/boards/{board}/integrations"),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn save_integration(
        &self,
        board: Uuid,
        input: SaveBoardIntegration,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardIntegration> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "PUT",
                &format!("/navigation/boards/{board}/integrations"),
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn workspace_chats(
        &self,
        skip: i32,
        take: i32,
        search: String,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<WorkspaceChatPage> {
        let s = self.clone();
        Box::pin(async move {
            let variables = serde_json::json!({"skip": skip, "take": take, "search": search});
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/chats/list",
                Some(variables.to_string()),
                &s.executor,
            )
            .await
        })
    }
    fn workspace_chat(
        &self,
        workspace: Uuid,
        before: Option<i32>,
        take: i32,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<WorkspaceChatDetail> {
        let s = self.clone();
        Box::pin(async move {
            let variables = serde_json::json!({"workspaceId": workspace, "beforeSequence": before, "take": take});
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/chats/read",
                Some(variables.to_string()),
                &s.executor,
            )
            .await
        })
    }
    fn send_workspace_chat_message(
        &self,
        workspace: Uuid,
        client_id: Uuid,
        text: String,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<WorkspaceChatMessage> {
        let s = self.clone();
        Box::pin(async move {
            let variables = serde_json::json!({"workspaceId": workspace, "clientMessageId": client_id, "text": text});
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/chats/send",
                Some(variables.to_string()),
                &s.executor,
            )
            .await
        })
    }
    fn delete_workspace_chat_message(
        &self,
        workspace: Uuid,
        message: Uuid,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<WorkspaceChatMessage> {
        let s = self.clone();
        Box::pin(async move {
            let variables = serde_json::json!({"workspaceId": workspace, "messageId": message});
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/chats/delete",
                Some(variables.to_string()),
                &s.executor,
            )
            .await
        })
    }
    fn workspace_details(
        &self,
        workspace: Uuid,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<WorkspaceDetails> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/workspaces/{workspace}/details"),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn create_board(
        &self,
        input: CreateBoard,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardSummary> {
        let s = self.clone();
        Box::pin(async move {
            let path = format!("/navigation/workspaces/{}/boards", input.workspace_id);
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(&s.binding, "POST", &path, Some(body), &s.executor).await
        })
    }
    fn global_search(
        &self,
        input: GlobalSearchInput,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<GlobalSearchPage> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/search",
                Some(serde_json::json!(input).to_string()),
                &s.executor,
            )
            .await
        })
    }
    fn export_global_search(
        &self,
        input: GlobalSearchInput,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<Vec<u8>> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/search/export",
                Some(serde_json::json!(input).to_string()),
                &s.executor,
            )
            .await
        })
    }
    fn search_home(&self) -> boardcraft_ui::workspace::WorkspaceFuture<SearchHome> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                "/navigation/search/home",
                None,
                &s.executor,
            )
            .await
        })
    }
    fn save_global_search(
        &self,
        id: Uuid,
        name: String,
        input: GlobalSearchInput,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<SavedGlobalSearch> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "PUT",
                "/navigation/search/saved",
                Some(serde_json::json!({ "id": id, "name": name, "input": input }).to_string()),
                &s.executor,
            )
            .await
        })
    }
    fn delete_global_search(&self, id: Uuid) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request::<bool>(
                &s.binding,
                "DELETE",
                &format!("/navigation/search/saved/{id}"),
                None,
                &s.executor,
            )
            .await?
            .then_some(())
            .ok_or(EditError::HostFault)
        })
    }
    fn remember_global_search(
        &self,
        input: GlobalSearchInput,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request::<bool>(
                &s.binding,
                "PUT",
                "/navigation/search/recent",
                Some(serde_json::json!(input).to_string()),
                &s.executor,
            )
            .await?
            .then_some(())
            .ok_or(EditError::HostFault)
        })
    }
    fn clear_recent_searches(&self) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request::<bool>(
                &s.binding,
                "DELETE",
                "/navigation/search/recent",
                None,
                &s.executor,
            )
            .await?
            .then_some(())
            .ok_or(EditError::HostFault)
        })
    }
    fn set_quick_search_for_toolbar(
        &self,
        value: bool,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request::<bool>(
                &s.binding,
                "PUT",
                "/navigation/search/preference",
                Some(serde_json::json!(value).to_string()),
                &s.executor,
            )
            .await?
            .then_some(())
            .ok_or(EditError::HostFault)
        })
    }
    fn search_suggestions(
        &self,
        query: String,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<Vec<String>> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &search_choices_path("suggestions", &query, 0),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn search_workspace_choices(
        &self,
        query: String,
        offset: usize,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<SearchScopeChoicePage> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &search_choices_path("workspaces", &query, offset),
                None,
                &s.executor,
            )
            .await
        })
    }

    fn quick_search(
        &self,
        query: String,
        offset: usize,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<QuickSearchPage> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &quick_search_path(&query, offset),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn record_quick_search_visit(
        &self,
        kind: QuickSearchKind,
        id: Uuid,
        query: String,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            let accepted = session::navigation_request::<bool>(
                &s.binding,
                "PUT",
                "/navigation/quick-search/visit",
                Some(serde_json::json!({ "kind": kind, "id": id, "query": query }).to_string()),
                &s.executor,
            )
            .await?;
            if accepted {
                Ok(())
            } else {
                Err(EditError::HostFault)
            }
        })
    }
    fn home(
        &self,
        appearance: &str,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<boardcraft_client::HomeData> {
        let s = self.clone();
        let appearance = appearance.to_owned();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/home?appearance={appearance}"),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn server_label(&self) -> String {
        web_sys::window()
            .and_then(|window| window.location().host().ok())
            .unwrap_or_default()
    }
    fn theme(
        &self,
        surface: &str,
        appearance: &str,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<ThemeState> {
        let s = self.clone();
        let path = format!("/navigation/theme?surface={surface}&appearance={appearance}");
        Box::pin(async move {
            session::navigation_request(&s.binding, "GET", &path, None, &s.executor).await
        })
    }
    fn set_theme_preference(
        &self,
        surface: &str,
        preference: &str,
        appearance: &str,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<ThemeState> {
        let s = self.clone();
        let body = serde_json::json!({
            "surface": surface,
            "preference": preference,
            "appearance": appearance,
        })
        .to_string();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "PUT",
                "/navigation/theme",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn browser_notification_permission(&self) -> &'static str {
        notification_api().map_or("unavailable", |(_, state)| state)
    }
    fn request_browser_notification_permission(
        &self,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<String> {
        use web_sys::js_sys::{Function, Promise, Reflect};
        let Some((api, state)) = notification_api() else {
            return Box::pin(async { Ok("unavailable".into()) });
        };
        if state != "default" {
            return Box::pin(async move { Ok(state.into()) });
        }
        // Start the browser prompt during the click while user activation is live.
        let prompt = Reflect::get(&api, &"requestPermission".into())
            .and_then(|method| method.dyn_into::<Function>())
            .and_then(|method| method.call0(&api))
            .and_then(|value| value.dyn_into::<Promise>())
            .map(wasm_bindgen_futures::JsFuture::from);
        // Some embedded browsers expose Notification but never display the
        // permission dialog. Return control to the existing retry UI.
        let timeout = self.executor.timer(std::time::Duration::from_secs(30));
        Box::pin(async move {
            let prompt = prompt.map_err(|_| EditError::Transport)?;
            futures::pin_mut!(prompt, timeout);
            let answer = match futures::future::select(prompt, timeout).await {
                futures::future::Either::Left((answer, _)) => {
                    answer.map_err(|_| EditError::Transport)?
                }
                futures::future::Either::Right(_) => return Err(EditError::Transport),
            };
            answer
                .as_string()
                .filter(|state| matches!(state.as_str(), "granted" | "denied" | "default"))
                .ok_or(EditError::Transport)
        })
    }
    fn pal_settings(
        &self,
        edit: boardcraft_client::PalEdit,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<boardcraft_client::PalSettings> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&edit).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/pal-settings",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn personal_settings(
        &self,
        edit: Option<boardcraft_client::PersonalEdit>,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<boardcraft_client::PersonalSettings> {
        let s = self.clone();
        Box::pin(async move {
            let body = edit
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|_| EditError::InvalidDraft)?;
            let method = if body.is_some() { "PUT" } else { "GET" };
            session::navigation_request(
                &s.binding,
                method,
                "/navigation/personal-settings",
                body,
                &s.executor,
            )
            .await
        })
    }
    fn personal_profile(&self) -> boardcraft_ui::workspace::WorkspaceFuture<PersonalProfile> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(&s.binding, "GET", "/navigation/profile", None, &s.executor)
                .await
        })
    }
    fn save_profile_title(
        &self,
        input: SaveProfileTitle,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<PersonalProfile> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "PUT",
                "/navigation/profile/title",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn notification_settings(
        &self,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<NotificationSettings> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                "/navigation/notification-settings",
                None,
                &s.executor,
            )
            .await
        })
    }
    fn save_notification_settings(
        &self,
        edit: SaveNotificationSettings,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<NotificationSettings> {
        let s = self.clone();
        let body = serde_json::to_string(&edit).unwrap_or_else(|_| "null".into());
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "PUT",
                "/navigation/notification-settings",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn my_work(&self, input: MyWorkInput) -> boardcraft_ui::workspace::WorkspaceFuture<MyWorkData> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "GET",
                "/navigation/my-work",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn save_my_work_preferences(
        &self,
        input: SaveMyWorkPreferences,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<MyWorkPreferences> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "PUT",
                "/navigation/my-work/preferences",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn my_work_create_groups(
        &self,
        board: Uuid,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<Vec<MyWorkGroup>> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/my-work/boards/{board}/groups"),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn create_my_work_item(
        &self,
        input: CreateMyWorkItem,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<CreatedMyWorkItem> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/my-work/items",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn set_board_favorite(
        &self,
        board: Uuid,
        favorite: bool,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request::<bool>(
                &s.binding,
                "PUT",
                &format!("/navigation/boards/{board}/favorite"),
                Some(serde_json::json!({"favorite": favorite}).to_string()),
                &s.executor,
            )
            .await
            .map(drop)
        })
    }
    fn board_record(&self, board: Uuid) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/boards/{board}/record"),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn rename_board(
        &self,
        board: Uuid,
        input: RenameBoard,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
        board_request(self.clone(), board, "name", input)
    }
    fn change_board_state(
        &self,
        board: Uuid,
        input: ChangeBoardState,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
        board_request(self.clone(), board, "state", input)
    }
    fn set_board_folder(
        &self,
        board: Uuid,
        input: SetBoardFolder,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
        board_request(self.clone(), board, "folder", input)
    }
    fn move_board(
        &self,
        board: Uuid,
        input: MoveBoard,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
        board_request(self.clone(), board, "workspace", input)
    }
    fn set_board_template(
        &self,
        board: Uuid,
        input: SetBoardTemplate,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
        board_request(self.clone(), board, "template", input)
    }
    fn set_board_access(
        &self,
        board: Uuid,
        input: SetBoardAccess,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
        board_request(self.clone(), board, "type", input)
    }
    fn copy_board_structure(
        &self,
        board: Uuid,
        input: CopyBoardStructure,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/boards/{board}/duplicate"),
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn archived_boards(
        &self,
        workspace: Uuid,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<Vec<BoardRecord>> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/workspaces/{workspace}/archived-boards"),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn record_board_visit(&self, board: Uuid) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request::<bool>(
                &s.binding,
                "PUT",
                &format!("/navigation/boards/{board}/visit"),
                Some("{}".into()),
                &s.executor,
            )
            .await
            .map(drop)
        })
    }
    fn notifications(&self) -> boardcraft_ui::workspace::WorkspaceFuture<NotificationInbox> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                "/navigation/notifications",
                None,
                &s.executor,
            )
            .await
        })
    }
    fn notifications_before(
        &self,
        before: Option<Uuid>,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<NotificationInbox> {
        let s = self.clone();
        Box::pin(async move {
            let path = before.map_or_else(
                || "/navigation/notifications".to_string(),
                |id| format!("/navigation/notifications?before={id}"),
            );
            session::navigation_request(&s.binding, "GET", &path, None, &s.executor).await
        })
    }
    fn read_notification_batch(
        &self,
        ids: Vec<Uuid>,
        undo: Option<String>,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<String> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/notifications/read-batch",
                Some(serde_json::json!({"ids":ids,"undo":undo}).to_string()),
                &s.executor,
            )
            .await
        })
    }
    fn connected_alert(&self, row: &boardcraft_client::InboxNotification) {
        use web_sys::js_sys::{Array, Object, Reflect};
        let Some((api, "granted")) = notification_api() else {
            return;
        };
        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(document) = window.document() else {
            return;
        };
        if !Reflect::get(document.as_ref(), &"hidden".into())
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            return;
        }
        let options = Object::new();
        let body = row.excerpt.as_deref().unwrap_or(&row.message);
        let _ = Reflect::set(&options, &"body".into(), &body.into());
        let _ = Reflect::set(
            &options,
            &"tag".into(),
            &format!("boardcraft-{}", row.id).into(),
        );
        let args = Array::new();
        args.push(&row.title.clone().into());
        args.push(&options);
        if let Ok(notification) = Reflect::construct(&api, &args) {
            let path = format!("/web/notifications/{}", row.id);
            let click =
                wasm_bindgen::closure::Closure::once_into_js(move |_event: web_sys::Event| {
                    if let Some(window) = web_sys::window() {
                        let _ = window.focus();
                        let _ = window.location().set_href(&path);
                    }
                });
            let _ = Reflect::set(&notification, &"onclick".into(), &click);
        }
    }
    fn notification_action(
        &self,
        action: boardcraft_ui::NotificationAction,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            use boardcraft_ui::NotificationAction;
            match action {
                NotificationAction::Read { id, .. } | NotificationAction::Open { id, .. } => {
                    let read = !matches!(action, NotificationAction::Read { read: false, .. });
                    session::navigation_request::<serde_json::Value>(
                        &s.binding,
                        "POST",
                        &format!("/navigation/notifications/{id}/read"),
                        Some(serde_json::json!({"read":read}).to_string()),
                        &s.executor,
                    )
                    .await
                    .map(drop)
                }
                NotificationAction::Delete(id) => session::navigation_request::<serde_json::Value>(
                    &s.binding,
                    "DELETE",
                    &format!("/navigation/notifications/{id}"),
                    None,
                    &s.executor,
                )
                .await
                .map(drop),
                NotificationAction::ReadAll => session::navigation_request::<serde_json::Value>(
                    &s.binding,
                    "POST",
                    "/navigation/notifications/read-all",
                    Some("null".into()),
                    &s.executor,
                )
                .await
                .map(drop),
            }
        })
    }
    fn mark_seen(&self, ids: Vec<Uuid>) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request::<bool>(
                &s.binding,
                "POST",
                "/navigation/notifications/seen",
                Some(serde_json::json!({"ids":ids}).to_string()),
                &s.executor,
            )
            .await
            .map(drop)
        })
    }
    fn undo_board_log(
        &self,
        board: Uuid,
        id: Uuid,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<()> {
        let s = self.clone();
        Box::pin(async move {
            let _: bool = session::navigation_request(
                &s.binding,
                "POST",
                &format!("/navigation/board-log/{board}/{id}/undo"),
                None,
                &s.executor,
            )
            .await?;
            Ok(())
        })
    }
    fn board_log(
        &self,
        board: Uuid,
        query: boardcraft_client::BoardLogQuery,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<boardcraft_client::BoardLogPage> {
        let s = self.clone();
        Box::pin(async move {
            session::navigation_request(
                &s.binding,
                "GET",
                &query.path(board, false),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn export_board_log(
        &self,
        board: Uuid,
        query: boardcraft_client::BoardLogQuery,
        cx: &mut gpui_kit::App,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<String> {
        let s = self.clone();
        let mut app = cx.to_async();
        Box::pin(async move {
            let bytes: Vec<u8> = session::navigation_request(
                &s.binding,
                "GET",
                &query.path(board, true),
                None,
                &s.executor,
            )
            .await?;
            let download = boardcraft_ui::session::FileDownload::new(
                "Boardcraft-activity-log.xlsx".into(),
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
                bytes,
            );
            let save = app.update(|cx| crate::file_saver::save(cx, download));
            save.await.map_err(|_| EditError::HostFault)?;
            Ok("Activity log saved".into())
        })
    }
    fn people(
        &self,
        query: String,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<Vec<DirectoryUser>> {
        let s = self.clone();
        Box::pin(async move {
            let query = query
                .bytes()
                .map(|byte| match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        (byte as char).to_string()
                    }
                    _ => format!("%{byte:02X}"),
                })
                .collect::<String>();
            session::navigation_request(
                &s.binding,
                "GET",
                &format!("/navigation/users?q={query}"),
                None,
                &s.executor,
            )
            .await
        })
    }
    fn directory(
        &self,
        request: boardcraft_client::teams::DirectoryRequest,
    ) -> boardcraft_ui::workspace::WorkspaceFuture<boardcraft_client::teams::DirectoryPage> {
        let s = self.clone();
        Box::pin(async move {
            let body = serde_json::to_string(&request).map_err(|_| EditError::InvalidDraft)?;
            session::navigation_request(
                &s.binding,
                "POST",
                "/navigation/directory",
                Some(body),
                &s.executor,
            )
            .await
        })
    }
    fn board_link(&self, board: Uuid) -> String {
        let origin = web_sys::window()
            .and_then(|w| w.location().origin().ok())
            .unwrap_or_default();
        format!("{origin}/web/boards/{board}")
    }
    fn my_work_link(&self) -> String {
        let origin = web_sys::window()
            .and_then(|w| w.location().origin().ok())
            .unwrap_or_default();
        format!("{origin}{MY_WORK_WEB_PATH}")
    }
}

/// One owner board-organization write; every action posts the same typed draft
/// the native client sends, so browser and Windows share the route contract.
fn board_request<T: serde::Serialize + 'static>(
    session: BrowserSessionTransport,
    board: Uuid,
    action: &'static str,
    input: T,
) -> boardcraft_ui::workspace::WorkspaceFuture<BoardRecord> {
    Box::pin(async move {
        let body = serde_json::to_string(&input).map_err(|_| EditError::InvalidDraft)?;
        session::navigation_request(
            &session.binding,
            "PUT",
            &format!("/navigation/boards/{board}/{action}"),
            Some(body),
            &session.executor,
        )
        .await
    })
}
