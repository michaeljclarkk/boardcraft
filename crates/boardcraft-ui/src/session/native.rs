//! Shared native transport and GPUI executor glue for the single application UI.
//!
//! Request construction and decoding stay in `boardcraft-client`; this module
//! only drives its blocking `EditClient` calls on GPUI's background executor
//! and stores drafts in the per-origin directory the shell supplies. OS
//! services (Win32 clipboard, save dialogs and platform directory rules) live
//! in the desktop and Android shells and reach the shared UI through the
//! capability hooks below.
use super::{
    BoardFuture, BoardTransport, ColumnSaveFuture, ExtractionFuture, FileDownload, FilePickFuture,
    FileSaveFuture, ItemImportFuture, SelectedFile, SelectionExportFuture, StoredCellDraft,
};
use crate::{
    NotificationAction,
    automation::{AutomationTransport, NativeAutomationTransport},
    workspace::{WorkspaceFuture, WorkspaceTransport},
};
use boardcraft_client::{
    ArchiveRead, AutomationCatalog, AutomationHistory, AutomationRule, BoardIntegration,
    BoardRecord, BoardSummary, ButtonOutcome, CellEdit, ChangeBoardState, ChartReport, ColumnTable,
    CopyBoardStructure, CreateBoard, CreateColumn, CreateKanbanItem, CreateMyWorkItem,
    CreatedMyWorkItem, DirectoryUser, EditClient, EditError, FileEntry, FilePage, GroupSelection,
    MY_WORK_WEB_PATH, MainTableRead, MapQuery, MapReport, MoveBoard, MyWorkData, MyWorkGroup,
    MyWorkInput, MyWorkPreferences, NameEdit, NotificationInbox, PersonalProfile, QuickSearchKind,
    QuickSearchPage, RangeSelection, RecoveryRequest, RemoveColumnFile, RenameBoard,
    ReorderColumns, SaveAutomationRule, SaveBoardIntegration, SaveDropdownOptions, SaveMapView,
    SaveMyWorkPreferences, SaveProfileTitle, SaveStatusDefaults, SaveVisualView, SavedItem,
    SavedStatusLabel, SavedView, SetBoardAccess, SetBoardFolder, SetBoardTemplate, SetColumnState,
    StatusCell, StatusDefaults, StatusEdit, StatusLabelEdit, StatusLabels, StatusTable,
    TableCommand, TableWindow, TypedCell, UploadColumnFile, UploadItemFile, ViewFacets,
    ViewFacetsQuery, ViewFilters, ViewPrincipal, VisualQuery, VisualReport, WorkspaceChatDetail,
    WorkspaceChatMessage, WorkspaceChatPage, WorkspaceDetails,
};
use boardcraft_client::{
    ChangeTimeSession, ConnectionBoardPage, ConnectionCell, ConnectionItemPage, ConnectionPreview,
    GlobalSearchInput, GlobalSearchPage, MirrorBoardChoice, SaveBoardConnections,
    SavedGlobalSearch, SearchHome, SearchScopeChoicePage, TimeSessionOutcome, TrackedHistory,
};
use boardcraft_client::{
    DeleteView, DuplicateView, ReorderViews, SaveBoardView, TableViewQuery, ViewCatalog,
};
use boardcraft_client::{
    ExtractionAvailability, ExtractionRequest, ExtractionResult, SaveExtractedValue,
};
use boardcraft_client::{ItemImportConfig, ItemImportRecord, SelectionExportError};
use futures::future::LocalBoxFuture;
use gpui_kit::BackgroundExecutor;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// Fallback file picker built on GPUI Kit's generic prompt.
///
/// GPUI Kit's prompt has no MIME filters, so both native shells install their
/// own filtered picker through `Session::with_file_picker` and delegate
/// unfiltered or multi-file selections back to this helper: the desktop shell
/// uses a filtered Windows image dialog and the Android shell uses the photo
/// picker / Storage Access Framework. Only names and lengths are collected
/// after selection; each file's bytes are read when its upload starts.
pub fn native_file_picker(
    options: super::FilePickOptions,
    cx: &mut gpui_kit::App,
) -> FilePickFuture {
    // PathPromptOptions cannot express MIME filters; native selection remains unrestricted.
    let selected = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
        files: true,
        directories: false,
        multiple: options.multiple,
        prompt: None,
    });
    let executor = cx.background_executor().clone();
    Box::pin(async move {
        let paths = selected
            .await
            .map_err(|_| "File selection was interrupted.".to_owned())?
            .map_err(|_| "Could not open the file picker.".to_owned())?;
        let Some(paths) = paths else {
            return Ok(None);
        };
        selected_files(paths, executor).await
    })
}

/// Converts paths returned by a shell's filtered OS picker (or a clipboard file
/// list) to lazy, bounded file reads. Both native shells share the read
/// adapter: errors, empty-file checks and size limits stay in shared UI code
/// and the Forms/Files commands keep ownership of validation and upload.
pub fn native_selected_files(paths: Vec<PathBuf>, cx: &mut gpui_kit::App) -> FilePickFuture {
    Box::pin(selected_files(paths, cx.background_executor().clone()))
}

async fn selected_files(
    paths: Vec<PathBuf>,
    executor: BackgroundExecutor,
) -> Result<Option<Vec<SelectedFile>>, String> {
    let details = executor
        .spawn(async move {
            paths
                .into_iter()
                .map(|path| {
                    let metadata = fs::metadata(&path)
                        .map_err(|_| "Could not read the selected file.".to_owned())?;
                    if !metadata.is_file() {
                        return Err("Choose a file rather than a folder.".to_owned());
                    }
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .ok_or_else(|| "The file name could not be read.".to_owned())?
                        .to_owned();
                    Ok((path, name, metadata.len()))
                })
                .collect::<Result<Vec<_>, String>>()
        })
        .await?;
    let files = details
        .into_iter()
        .map(|(path, name, size)| selected_path_file(path, name, size, executor.clone()))
        .collect();
    Ok(Some(files))
}

/// Wraps one filesystem path as a lazy, bounded `SelectedFile`.
///
/// Desktop and Android both hand paths to this shared adapter (from their OS
/// pickers or the desktop clipboard). The shell owns obtaining the path; the
/// shared UI owns the read limit and user-facing errors.
pub fn selected_path_file(
    path: PathBuf,
    name: String,
    size: u64,
    executor: BackgroundExecutor,
) -> SelectedFile {
    let range_path = path.clone();
    let range_executor = executor.clone();
    SelectedFile::with_bounded_read(name, size, move |limit| {
        let path = path.clone();
        let work = executor.spawn(async move {
            let file = fs::File::open(path)
                .map_err(|_| "Could not read the selected file. Select it again.".to_owned())?;
            let mut bytes = Vec::new();
            file.take(limit.saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(|_| "Could not read the selected file. Select it again.".to_owned())?;
            if bytes.is_empty() || bytes.len() as u64 > limit {
                return Err(format!(
                    "Choose a non-empty file up to {} MiB.",
                    limit / (1024 * 1024)
                ));
            }
            Ok(bytes)
        });
        Box::pin(work)
    })
    .with_range_reader(move |offset, len| {
        let path = range_path.clone();
        let work = range_executor.spawn(async move {
            use std::io::{Read, Seek, SeekFrom};
            let mut file =
                fs::File::open(path).map_err(|_| "Could not read the selected file.".to_owned())?;
            file.seek(SeekFrom::Start(offset))
                .map_err(|_| "Could not seek the selected file.".to_owned())?;
            let mut bytes = vec![0; len];
            file.read_exact(&mut bytes)
                .map_err(|_| "Could not read the selected file range.".to_owned())?;
            Ok(bytes)
        });
        Box::pin(work)
    })
}

type ConnectedAlert = std::rc::Rc<dyn Fn(&boardcraft_client::InboxNotification)>;
/// The shell's save-path adapter for one accepted file download.
type FileSaver = fn(&mut gpui_kit::App, FileDownload) -> FileSaveFuture;
/// The shell's legacy status-label draft path for a shared key suffix.
type LegacyDraftPath = std::rc::Rc<dyn Fn(&str) -> Option<PathBuf>>;
#[cfg(windows)]
type AccountEntrySaver =
    std::rc::Rc<dyn Fn(&mut gpui_kit::App, String, String, String) -> ItemImportFuture<bool>>;

pub struct NativeSessionTransport {
    client: EditClient,
    executor: BackgroundExecutor,
    automation: NativeAutomationTransport,
    drafts: Option<PathBuf>,
    legacy_draft_path: Option<LegacyDraftPath>,
    notification_permission: Option<fn()>,
    connected_alert: Option<ConnectedAlert>,
    file_saver: Option<FileSaver>,
    #[cfg(windows)]
    account_entry_saver: Option<AccountEntrySaver>,
}

impl NativeSessionTransport {
    pub fn new(client: EditClient, executor: BackgroundExecutor) -> Self {
        Self {
            automation: NativeAutomationTransport::new(client.clone(), executor.clone()),
            client,
            executor,
            drafts: None,
            legacy_draft_path: None,
            notification_permission: None,
            connected_alert: None,
            file_saver: None,
            #[cfg(windows)]
            account_entry_saver: None,
        }
    }

    /// Supplies the shell's save-path adapter for transport-owned exports.
    pub fn with_file_saver(
        mut self,
        save: fn(&mut gpui_kit::App, FileDownload) -> FileSaveFuture,
    ) -> Self {
        self.file_saver = Some(save);
        self
    }

    #[cfg(windows)]
    /// Supplies the Windows-only account export save flow.
    ///
    /// The shell owns the save dialog and the streaming destination write; the
    /// shared UI keeps the account-export screen and its success/failure state.
    pub fn with_account_entry_saver(
        mut self,
        save: impl Fn(&mut gpui_kit::App, String, String, String) -> ItemImportFuture<bool> + 'static,
    ) -> Self {
        self.account_entry_saver = Some(std::rc::Rc::new(save));
        self
    }

    pub fn with_notification_permission(mut self, request: fn()) -> Self {
        self.notification_permission = Some(request);
        self
    }

    pub fn with_connected_alert(
        mut self,
        alert: impl Fn(&boardcraft_client::InboxNotification) + 'static,
    ) -> Self {
        self.connected_alert = Some(std::rc::Rc::new(alert));
        self
    }

    /// Supply an app-private directory already scoped to this connection's origin.
    pub fn draft_directory(mut self, directory: PathBuf) -> Self {
        self.drafts = Some(directory);
        self
    }

    /// Supplies the shell's path for a pre-per-origin status-label draft.
    ///
    /// The shared UI decides which keys may fall back (only local connections
    /// and `status-labels:` keys) and validates the key; the shell knows where
    /// its earlier release stored the file. Android keeps the file beside its
    /// no-backup draft directory and Windows keeps
    /// `%LOCALAPPDATA%\Boardcraft\status-label-drafts`.
    pub fn with_legacy_draft_path(
        mut self,
        legacy: impl Fn(&str) -> Option<PathBuf> + 'static,
    ) -> Self {
        self.legacy_draft_path = Some(std::rc::Rc::new(legacy));
        self
    }

    fn request<T: Send + 'static, E: Send + 'static>(
        &self,
        call: impl FnOnce(EditClient) -> Result<T, E> + Send + 'static,
    ) -> LocalBoxFuture<'static, Result<T, E>> {
        let client = self.client.clone();
        let work = self.executor.spawn(async move { call(client) });
        Box::pin(work)
    }

    fn draft_file(&self, key: &str) -> Result<PathBuf, EditError> {
        let name = super::draft::draft_file_name(key).map_err(|_| EditError::InvalidDraft)?;
        Ok(self.drafts.as_ref().ok_or(EditError::Transport)?.join(name))
    }

    /// Resolves the shell-provided legacy path only for the keys that ever had
    /// legacy files: local-server status-label drafts.
    fn legacy_draft_file(&self, key: &str) -> Option<PathBuf> {
        if self.client.address().host() != std::net::Ipv4Addr::LOCALHOST {
            return None;
        }
        let suffix = super::draft::status_label_legacy_suffix(key)?;
        let legacy = self.legacy_draft_path.as_ref()?;
        legacy(&suffix)
    }
}

impl AutomationTransport for NativeSessionTransport {
    fn catalog(&self, board: Uuid) -> crate::automation::AutomationFuture<AutomationCatalog> {
        self.automation.catalog(board)
    }
    fn rules(
        &self,
        board: Uuid,
        archived: bool,
        offset: i64,
    ) -> crate::automation::AutomationFuture<Vec<AutomationRule>> {
        self.automation.rules(board, archived, offset)
    }
    fn history(
        &self,
        board: Uuid,
        rule: Option<String>,
        offset: i64,
    ) -> crate::automation::AutomationFuture<AutomationHistory> {
        self.automation.history(board, rule, offset)
    }
    fn save(
        &self,
        board: Uuid,
        input: SaveAutomationRule,
    ) -> crate::automation::AutomationFuture<AutomationRule> {
        self.automation.save(board, input)
    }
    fn resolve(
        &self,
        board: Uuid,
        input: boardcraft_client::ResolveAutomationRule,
    ) -> crate::automation::AutomationFuture<AutomationRule> {
        self.automation.resolve(board, input)
    }
    fn set_enabled(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        enabled: bool,
    ) -> crate::automation::AutomationFuture<AutomationRule> {
        self.automation.set_enabled(board, id, revision, enabled)
    }
    fn set_archived(
        &self,
        board: Uuid,
        id: String,
        revision: i64,
        archived: bool,
    ) -> crate::automation::AutomationFuture<AutomationRule> {
        self.automation.set_archived(board, id, revision, archived)
    }
}

impl BoardTransport for NativeSessionTransport {
    fn web_origin(&self) -> String {
        self.client.origin()
    }
    fn monday_account_details(
        &self,
        run_id: String,
        team: bool,
        search: String,
        offset: i32,
    ) -> ItemImportFuture<boardcraft_client::AccountImportDetails> {
        self.request(move |client| client.monday_account_details(run_id, team, search, offset))
    }
    fn monday_account_file(&self, run_id: String, path: String) -> ItemImportFuture<String> {
        self.request(move |client| client.monday_account_file(run_id, path))
    }
    #[cfg(windows)]
    fn save_account_entry(
        &self,
        cx: &mut gpui_kit::App,
        run_id: String,
        path: String,
        name: String,
    ) -> ItemImportFuture<bool> {
        match &self.account_entry_saver {
            Some(save) => save(cx, run_id, path, name),
            None => Box::pin(async { Err(boardcraft_client::EditError::Transport.into()) }),
        }
    }
    fn monday_account_catalog(&self) -> ItemImportFuture<boardcraft_client::AccountImportCatalog> {
        self.request(move |client| client.monday_account_catalog())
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
        self.request(move |client| {
            client.upload_monday_account_chunk(upload_id, file_name, offset, total, bytes, cancel)
        })
    }
    fn monday_account_progress(
        &self,
        cancel: bool,
        paused: Option<bool>,
    ) -> ItemImportFuture<String> {
        self.request(move |client| client.monday_account_progress(cancel, paused))
    }
    fn import_monday_account(
        &self,
        file_name: String,
        subdomain: String,
        skip_existing: bool,
    ) -> ItemImportFuture<String> {
        self.request(move |client| {
            client.import_monday_account(&file_name, &subdomain, skip_existing)
        })
    }
    fn upload_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        name: String,
        bytes: Vec<u8>,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.request(move |client| client.upload_item_import(board, id, &name, &bytes))
    }
    fn read_item_import_sheet(
        &self,
        board: Uuid,
        id: Uuid,
        header_row: u32,
        sheet: Option<String>,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.request(move |client| client.read_item_import_sheet(board, id, header_row, sheet))
    }
    fn recent_item_imports(&self, board: Uuid) -> ItemImportFuture<Vec<ItemImportRecord>> {
        self.request(move |client| client.recent_item_imports(board))
    }
    fn validate_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
        config: ItemImportConfig,
        new_board_name: Option<String>,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.request(move |client| {
            client.validate_item_import_target(
                board,
                id,
                expected_revision,
                &config,
                new_board_name.as_deref(),
            )
        })
    }
    fn apply_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.request(move |client| client.apply_item_import(board, id, expected_revision))
    }

    fn extraction_availability(&self) -> BoardFuture<ExtractionAvailability> {
        self.request(|client| client.extraction_availability())
    }

    fn run_column_extraction(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: ExtractionRequest,
    ) -> ExtractionFuture<ExtractionResult> {
        self.request(move |client| client.run_column_extraction(board, item, column, &input))
    }

    fn save_extracted_value(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: SaveExtractedValue,
    ) -> ExtractionFuture<TypedCell> {
        self.request(move |client| client.save_extracted_value(board, item, column, &input))
    }
    fn time_tracking_history(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        offset: u32,
    ) -> BoardFuture<TrackedHistory> {
        self.request(move |client| client.time_tracking_history(board, item, column, offset))
    }

    fn change_time_session(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: ChangeTimeSession,
    ) -> BoardFuture<TimeSessionOutcome> {
        self.request(move |client| client.change_time_session(board, item, column, &input))
    }
    fn mirror_choices(
        &self,
        board: Uuid,
        connection_column: Uuid,
    ) -> BoardFuture<Vec<MirrorBoardChoice>> {
        self.request(move |client| client.mirror_choices(board, connection_column))
    }
    fn connection_preview(&self, board: Uuid, item: Uuid) -> BoardFuture<ConnectionPreview> {
        self.request(move |client| client.connection_preview(board, item))
    }
    fn connection_boards(
        &self,
        board: Uuid,
        search: String,
        offset: u32,
    ) -> BoardFuture<ConnectionBoardPage> {
        self.request(move |client| client.connection_boards(board, &search, offset))
    }
    fn connection_items(
        &self,
        board: Uuid,
        column: Uuid,
        target_board: Uuid,
        search: String,
        offset: u32,
    ) -> BoardFuture<ConnectionItemPage> {
        self.request(move |client| {
            client.connection_items(board, column, target_board, &search, offset)
        })
    }
    fn connection_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
    ) -> BoardFuture<ConnectionCell> {
        self.request(move |client| client.connection_cell(board, column, item))
    }
    fn save_connections(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: SaveBoardConnections,
    ) -> BoardFuture<ConnectionCell> {
        self.request(move |client| client.save_connections(board, column, item, &input))
    }
    fn read_files(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        offset: u32,
    ) -> BoardFuture<FilePage> {
        self.request(move |client| client.read_files(board, column, item, offset))
    }
    fn upload_file(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: UploadColumnFile,
    ) -> BoardFuture<FileEntry> {
        self.request(move |client| client.upload_file(board, column, item, &input))
    }
    fn remove_file(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        file: Uuid,
        input: RemoveColumnFile,
    ) -> BoardFuture<()> {
        self.request(move |client| client.remove_file(board, column, item, file, &input))
    }
    fn read_file(&self, board: Uuid, column: Uuid, item: Uuid, file: Uuid) -> BoardFuture<Vec<u8>> {
        self.request(move |client| client.read_file(board, column, item, file))
    }
    fn export_board_file(&self, board: Uuid, excel: bool) -> SelectionExportFuture {
        self.request(move |client| {
            client
                .export_board_file(board, excel)
                .map_err(SelectionExportError::into_message)
        })
    }
    fn export_selection(&self, board: Uuid, ids: Vec<Uuid>) -> SelectionExportFuture {
        self.request(move |client| {
            client
                .export_selection(board, &ids)
                .map_err(SelectionExportError::into_message)
        })
    }
    fn stored_cell_drafts(&self, actor: Uuid, board: Uuid) -> BoardFuture<Vec<StoredCellDraft>> {
        let directory = self.drafts.clone();
        let work = self.executor.spawn(async move {
            stored_cell_drafts(&directory.ok_or(EditError::Transport)?, actor, board)
        });
        Box::pin(work)
    }
    fn read_columns(&self, board: Uuid) -> BoardFuture<ColumnTable> {
        self.request(move |client| client.read_columns(board))
    }
    fn column_structure(&self, board: Uuid) -> BoardFuture<Option<ColumnTable>> {
        self.request(move |client| match client.read_column_structure(board) {
            Err(EditError::Missing | EditError::PermissionDenied) => Ok(None),
            result => result.map(Some),
        })
    }
    fn selection_columns(&self, board: Uuid) -> BoardFuture<Option<ColumnTable>> {
        self.request(move |client| client.read_selection_columns(board).map(Some))
    }
    fn create_column(&self, board: Uuid, input: CreateColumn) -> ColumnSaveFuture {
        self.request(move |client| client.save_column(board, &input))
    }
    fn reorder_columns(&self, board: Uuid, input: ReorderColumns) -> BoardFuture<ColumnTable> {
        self.request(move |client| client.reorder_columns(board, &input))
    }
    fn set_column_state(
        &self,
        board: Uuid,
        column: Uuid,
        input: SetColumnState,
    ) -> BoardFuture<ColumnTable> {
        self.request(move |client| client.set_column_state(board, column, &input))
    }
    fn save_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: CellEdit,
    ) -> BoardFuture<TypedCell> {
        self.request(move |client| client.save_cell(board, column, item, &edit))
    }
    fn run_button(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        click_id: Uuid,
    ) -> BoardFuture<ButtonOutcome> {
        self.request(move |client| client.run_button(board, column, item, click_id))
    }
    fn save_dropdown_options(
        &self,
        board: Uuid,
        column: Uuid,
        input: SaveDropdownOptions,
    ) -> BoardFuture<ColumnTable> {
        self.request(move |client| client.save_dropdown_options(board, column, &input))
    }
    fn list_users(&self, query: String) -> BoardFuture<Vec<DirectoryUser>> {
        self.request(move |client| client.list_users(&query))
    }
    fn list_tags(&self, board: Uuid, query: String) -> BoardFuture<Vec<String>> {
        self.request(move |client| client.list_tags(board, &query))
    }
    fn table(&self, board: Uuid) -> BoardFuture<MainTableRead> {
        self.request(move |client| match client.read_main_table(board) {
            Err(EditError::Missing) => {
                let read = client.read_with_access(board)?;
                MainTableRead::from_flat_response(read.rows, read.can_edit)
            }
            result => result,
        })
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
        let search = search.to_owned();
        let filters = filters.clone();
        self.request(move |client| {
            match client.read_main_table_structure_with_filters(board, &search, &filters) {
                Err(EditError::Missing)
                    if search.is_empty() && filters == ViewFilters::default() =>
                {
                    let read = client.read_with_access(board)?;
                    MainTableRead::from_flat_response(read.rows, read.can_edit)
                }
                result => result,
            }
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
        let search = search.to_owned();
        let filters = filters.clone();
        self.request(move |client| {
            client.read_main_table_window_with_filters(board, offset, limit, &search, &filters)
        })
    }
    fn projected_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<TableWindow> {
        let search = search.to_owned();
        let filters = filters.clone();
        self.request(move |client| client.read_projected_table_item(board, item, &search, &filters))
    }
    fn table_item(&self, board: Uuid, item: Uuid) -> BoardFuture<SavedItem> {
        self.request(move |client| client.read_main_table_item(board, item))
    }
    fn group_selection(
        &self,
        board: Uuid,
        group: &str,
        search: &str,
    ) -> BoardFuture<GroupSelection> {
        let group = group.to_owned();
        let search = search.to_owned();
        self.request(move |client| client.read_group_selection(board, &group, &search))
    }
    fn range_selection(
        &self,
        board: Uuid,
        anchor: Uuid,
        target: Uuid,
        search: &str,
    ) -> BoardFuture<RangeSelection> {
        let search = search.to_owned();
        self.request(move |client| client.read_range_selection(board, anchor, target, &search))
    }
    fn command(&self, board: Uuid, command: TableCommand) -> BoardFuture<()> {
        self.request(move |client| client.submit_table(board, command))
    }
    fn recovery(&self, board: Uuid, request: RecoveryRequest) -> BoardFuture<ArchiveRead> {
        self.request(move |client| client.read_recovery(board, request))
    }
    fn name_for_retry(&self, board: Uuid, item: Uuid) -> BoardFuture<SavedItem> {
        self.request(
            move |client| match client.read_main_table_item(board, item) {
                Err(EditError::Missing) => {
                    let read = client.read_with_access(board)?;
                    if !read.can_edit {
                        return Err(EditError::PermissionDenied);
                    }
                    let row = read
                        .rows
                        .into_iter()
                        .find(|row| row.id == item)
                        .ok_or(EditError::Missing)?;
                    if row.revision < 1 {
                        return Err(EditError::Transport);
                    }
                    Ok(row)
                }
                result => result,
            },
        )
    }
    fn rename(&self, board: Uuid, item: Uuid, edit: NameEdit) -> BoardFuture<SavedItem> {
        self.request(
            move |client| match client.rename_main_table_item(board, item, &edit) {
                Err(EditError::Missing) => {
                    let saved = client.rename(board, item, &edit)?;
                    if saved.id != item || saved.revision < edit.revision || saved.revision < 1 {
                        return Err(EditError::Transport);
                    }
                    Ok(saved)
                }
                result => result,
            },
        )
    }
    fn read_status(&self, board: Uuid) -> BoardFuture<StatusTable> {
        self.request(move |client| client.read_status(board))
    }
    fn set_status(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        edit: StatusEdit,
    ) -> BoardFuture<StatusCell> {
        self.request(move |client| client.set_status_edit(board, column, item, &edit))
    }
    fn read_status_labels(&self, board: Uuid, column: Uuid) -> BoardFuture<StatusLabels> {
        self.request(move |client| client.read_status_labels(board, column))
    }
    fn save_status_label(
        &self,
        board: Uuid,
        column: Uuid,
        key: String,
        edit: StatusLabelEdit,
    ) -> BoardFuture<SavedStatusLabel> {
        self.request(move |client| client.save_status_label(board, column, &key, &edit))
    }
    fn read_status_defaults(&self) -> BoardFuture<StatusDefaults> {
        self.request(|client| client.read_status_defaults())
    }
    fn save_status_defaults(&self, input: SaveStatusDefaults) -> BoardFuture<StatusDefaults> {
        self.request(move |client| client.save_status_defaults(input))
    }
    fn read_view_catalog(&self, board: Uuid) -> BoardFuture<ViewCatalog> {
        self.request(move |client| client.read_view_catalog(board))
    }
    fn save_board_view(&self, board: Uuid, input: SaveBoardView) -> BoardFuture<SavedView> {
        self.request(move |client| client.save_board_view(board, &input))
    }
    fn duplicate_board_view(
        &self,
        board: Uuid,
        view: Uuid,
        input: DuplicateView,
    ) -> BoardFuture<SavedView> {
        self.request(move |client| client.duplicate_board_view(board, view, &input))
    }
    fn delete_board_view(&self, board: Uuid, view: Uuid, input: DeleteView) -> BoardFuture<bool> {
        self.request(move |client| client.delete_board_view(board, view, &input))
    }
    fn select_board_view(&self, board: Uuid, view: Uuid) -> BoardFuture<ViewCatalog> {
        self.request(move |client| client.select_board_view(board, view))
    }
    fn reorder_board_views(&self, board: Uuid, input: ReorderViews) -> BoardFuture<ViewCatalog> {
        self.request(move |client| client.reorder_board_views(board, &input))
    }
    fn read_table_structure(
        &self,
        board: Uuid,
        query: TableViewQuery,
    ) -> BoardFuture<MainTableRead> {
        self.request(move |client| client.read_table_structure(board, &query))
    }
    fn read_table_window(
        &self,
        board: Uuid,
        query: TableViewQuery,
        offset: usize,
        limit: usize,
    ) -> BoardFuture<TableWindow> {
        self.request(move |client| client.read_table_window(board, &query, offset, limit))
    }
    fn read_projected_table_item(
        &self,
        board: Uuid,
        query: TableViewQuery,
        item: Uuid,
    ) -> BoardFuture<TableWindow> {
        self.request(move |client| client.read_projected_table_view_item(board, &query, item))
    }
    fn read_table_group_selection(
        &self,
        board: Uuid,
        query: TableViewQuery,
        group: String,
    ) -> BoardFuture<GroupSelection> {
        self.request(move |client| client.read_table_group_selection(board, &query, &group))
    }
    fn read_table_range_selection(
        &self,
        board: Uuid,
        query: TableViewQuery,
        anchor: Uuid,
        target: Uuid,
    ) -> BoardFuture<RangeSelection> {
        self.request(move |client| client.read_table_range_selection(board, &query, anchor, target))
    }
    fn read_view_facets(&self, board: Uuid, query: ViewFacetsQuery) -> BoardFuture<ViewFacets> {
        self.request(move |client| client.read_view_facets(board, &query))
    }
    fn read_view_principals(
        &self,
        board: Uuid,
        retained: Vec<String>,
    ) -> BoardFuture<Vec<ViewPrincipal>> {
        self.request(move |client| client.read_view_principals(board, &retained))
    }
    fn map_report(&self, board: Uuid, view: Uuid, query: MapQuery) -> BoardFuture<MapReport> {
        self.request(move |client| client.read_map_report(board, view, &query))
    }
    fn save_map_view(&self, board: Uuid, input: SaveMapView) -> BoardFuture<SavedView> {
        self.request(move |client| client.save_map_view(board, &input))
    }
    fn read_visual_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: VisualQuery,
    ) -> BoardFuture<VisualReport> {
        self.request(move |client| client.read_visual_report(board, view, &query))
    }
    fn submit_board_form(
        &self,
        b: Uuid,
        v: Uuid,
        i: boardcraft_client::SubmitBoardForm,
        u: Vec<boardcraft_client::BoardFormUpload>,
    ) -> super::FormSubmitFuture {
        self.request(move |client| client.submit_board_form(b, v, &i, &u))
    }
    fn save_board_form(&self, b: Uuid, i: SaveVisualView) -> super::FormSaveFuture {
        self.request(move |client| client.save_board_form(b, &i))
    }
    fn captured_item_activity(
        &self,
        board: Uuid,
        item: Uuid,
        offset: u32,
        search: String,
    ) -> BoardFuture<boardcraft_client::CapturedActivityPage> {
        self.request(move |client| client.captured_item_activity(board, item, offset, &search))
    }
    fn read_conversation(
        &self,
        b: Uuid,
        i: Uuid,
        o: u32,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        self.request(move |c| c.read_conversation(b, i, o))
    }
    fn read_conversation_replies(
        &self,
        b: Uuid,
        i: Uuid,
        root: Uuid,
        o: u32,
    ) -> BoardFuture<boardcraft_client::ConversationReplies> {
        self.request(move |c| c.read_conversation_replies(b, i, root, o))
    }
    fn read_scheduled_updates(
        &self,
        b: Uuid,
        i: Uuid,
        o: u32,
    ) -> BoardFuture<boardcraft_client::ScheduledPostPage> {
        self.request(move |c| c.read_scheduled_updates(b, i, o))
    }
    fn cancel_scheduled_post(
        &self,
        b: Uuid,
        i: Uuid,
        id: Uuid,
        r: u32,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        self.request(move |c| c.cancel_scheduled_post(b, i, id, r))
    }
    fn retry_scheduled_post(
        &self,
        b: Uuid,
        i: Uuid,
        id: Uuid,
        r: u32,
        scheduled_at: String,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        self.request(move |c| c.retry_scheduled_post(b, i, id, r, scheduled_at))
    }
    fn publish_scheduled_post(
        &self,
        b: Uuid,
        i: Uuid,
        id: Uuid,
        r: u32,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        self.request(move |c| c.publish_scheduled_post(b, i, id, r))
    }
    fn edit_scheduled_post(
        &self,
        b: Uuid,
        i: Uuid,
        id: Uuid,
        expected_revision: u32,
        html: String,
        format: String,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        self.request(move |c| c.edit_scheduled_post(b, i, id, expected_revision, html, format))
    }
    fn schedule_post(
        &self,
        b: Uuid,
        i: Uuid,
        input: boardcraft_client::SchedulePostInput,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        self.request(move |c| c.schedule_post(b, i, input))
    }
    fn schedule_post_with_progress(
        &self,
        b: Uuid,
        i: Uuid,
        input: boardcraft_client::SchedulePostInput,
        progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        self.request(move |c| c.schedule_post_with_progress(b, i, input, progress))
    }
    fn post_seen(
        &self,
        input: boardcraft_client::PostSeenRequest,
    ) -> BoardFuture<boardcraft_client::PostSeenPage> {
        self.request(move |client| client.post_seen(input))
    }
    fn read_linked_update(
        &self,
        b: Uuid,
        i: Uuid,
        p: Uuid,
    ) -> BoardFuture<boardcraft_client::LinkedUpdate> {
        self.request(move |c| c.read_linked_update(b, i, p))
    }
    fn item_update_email(&self, b: Uuid, i: Uuid) -> BoardFuture<String> {
        self.request(move |c| c.item_update_email(b, i))
    }
    fn save_post(
        &self,
        b: Uuid,
        i: Uuid,
        p: boardcraft_client::SavePost,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        self.request(move |c| c.save_post(b, i, &p))
    }
    fn save_post_with_progress(
        &self,
        b: Uuid,
        i: Uuid,
        p: boardcraft_client::SavePost,
        progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        self.request(move |c| c.save_post_with_progress(b, i, &p, progress))
    }
    fn change_post(
        &self,
        b: Uuid,
        i: Uuid,
        p: boardcraft_client::ChangePost,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        self.request(move |c| c.change_post(b, i, &p))
    }
    fn read_item_files(&self, b: Uuid, i: Uuid, o: u32) -> BoardFuture<FilePage> {
        self.request(move |client| client.read_item_files(b, i, o))
    }
    fn upload_item_file(&self, b: Uuid, i: Uuid, input: UploadItemFile) -> BoardFuture<FileEntry> {
        self.request(move |client| client.upload_item_file(b, i, &input))
    }
    fn read_item_file(&self, b: Uuid, i: Uuid, f: Uuid) -> BoardFuture<Vec<u8>> {
        self.request(move |client| client.read_item_file(b, i, f))
    }
    fn remove_item_file(&self, b: Uuid, i: Uuid, f: Uuid, r: i64) -> BoardFuture<()> {
        self.request(move |client| client.remove_item_file(b, i, f, r))
    }
    fn read_chart_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: VisualQuery,
    ) -> BoardFuture<ChartReport> {
        self.request(move |client| client.read_chart_report(board, view, &query))
    }
    fn save_visual_view(&self, board: Uuid, input: SaveVisualView) -> BoardFuture<SavedView> {
        self.request(move |client| client.save_visual_view(board, &input))
    }
    fn create_kanban_item(
        &self,
        board: Uuid,
        view: Uuid,
        input: CreateKanbanItem,
    ) -> BoardFuture<SavedItem> {
        self.request(move |client| client.create_kanban_item(board, view, &input))
    }
    fn read_label_draft(&self, key: String) -> BoardFuture<Option<String>> {
        let file = self.draft_file(&key);
        let legacy = self.legacy_draft_file(&key);
        let work = self.executor.spawn(async move {
            let file = file?;
            if let Some(legacy) = legacy {
                adopt_legacy_draft(&file, &legacy)?;
            }
            read_draft(&file)
        });
        Box::pin(work)
    }
    fn update_label_draft(
        &self,
        key: String,
        expected: Option<String>,
        wanted: Option<String>,
    ) -> BoardFuture<bool> {
        let file = self.draft_file(&key);
        let work = self
            .executor
            .spawn(async move { update_draft(&file?, expected, wanted) });
        Box::pin(work)
    }
}

impl WorkspaceTransport for NativeSessionTransport {
    fn global_search(&self, input: GlobalSearchInput) -> WorkspaceFuture<GlobalSearchPage> {
        self.request(move |client| client.global_search(&input))
    }
    fn export_global_search(&self, input: GlobalSearchInput) -> WorkspaceFuture<Vec<u8>> {
        self.request(move |client| client.export_global_search(&input))
    }
    fn search_home(&self) -> WorkspaceFuture<SearchHome> {
        self.request(|client| client.search_home())
    }
    fn save_global_search(
        &self,
        id: Uuid,
        name: String,
        input: GlobalSearchInput,
    ) -> WorkspaceFuture<SavedGlobalSearch> {
        self.request(move |client| client.save_global_search(id, &name, &input))
    }
    fn delete_global_search(&self, id: Uuid) -> WorkspaceFuture<()> {
        self.request(move |client| client.delete_global_search(id))
    }
    fn remember_global_search(&self, input: GlobalSearchInput) -> WorkspaceFuture<()> {
        self.request(move |client| client.remember_global_search(&input))
    }
    fn clear_recent_searches(&self) -> WorkspaceFuture<()> {
        self.request(|client| client.clear_recent_searches())
    }
    fn set_quick_search_for_toolbar(&self, value: bool) -> WorkspaceFuture<()> {
        self.request(move |client| client.set_quick_search_for_toolbar(value))
    }
    fn search_suggestions(&self, query: String) -> WorkspaceFuture<Vec<String>> {
        self.request(move |client| client.search_suggestions(&query))
    }
    fn search_workspace_choices(
        &self,
        query: String,
        offset: usize,
    ) -> WorkspaceFuture<SearchScopeChoicePage> {
        self.request(move |client| client.search_workspace_choices(&query, offset))
    }

    /// Only the desktop shell can open secondary windows; Android presents one
    /// activity, so the shared workspace hides the secondary-window actions.
    fn has_secondary_windows(&self) -> bool {
        !cfg!(target_os = "android")
    }
    fn list_boards(&self) -> WorkspaceFuture<Vec<BoardRecord>> {
        self.request(|client| client.list_board_records())
    }
    fn board_record(&self, board: Uuid) -> WorkspaceFuture<BoardRecord> {
        self.request(move |client| client.board_record(board))
    }
    fn integrations(&self, board: Uuid) -> WorkspaceFuture<Vec<BoardIntegration>> {
        self.request(move |client| client.integrations(board))
    }
    fn save_integration(
        &self,
        board: Uuid,
        input: SaveBoardIntegration,
    ) -> WorkspaceFuture<BoardIntegration> {
        self.request(move |client| client.save_integration(board, &input))
    }
    fn rename_board(&self, board: Uuid, input: RenameBoard) -> WorkspaceFuture<BoardRecord> {
        self.request(move |client| client.rename_board(board, &input))
    }
    fn change_board_state(
        &self,
        board: Uuid,
        input: ChangeBoardState,
    ) -> WorkspaceFuture<BoardRecord> {
        self.request(move |client| client.change_board_state(board, &input))
    }
    fn set_board_folder(&self, board: Uuid, input: SetBoardFolder) -> WorkspaceFuture<BoardRecord> {
        self.request(move |client| client.set_board_folder(board, &input))
    }
    fn move_board(&self, board: Uuid, input: MoveBoard) -> WorkspaceFuture<BoardRecord> {
        self.request(move |client| client.move_board(board, &input))
    }
    fn set_board_template(
        &self,
        board: Uuid,
        input: SetBoardTemplate,
    ) -> WorkspaceFuture<BoardRecord> {
        self.request(move |client| client.set_board_template(board, &input))
    }
    fn set_board_access(&self, board: Uuid, input: SetBoardAccess) -> WorkspaceFuture<BoardRecord> {
        self.request(move |client| client.set_board_access(board, &input))
    }
    fn copy_board_structure(
        &self,
        board: Uuid,
        input: CopyBoardStructure,
    ) -> WorkspaceFuture<BoardRecord> {
        self.request(move |client| client.copy_board_structure(board, &input))
    }
    fn archived_boards(&self, workspace: Uuid) -> WorkspaceFuture<Vec<BoardRecord>> {
        self.request(move |client| client.archived_boards(workspace))
    }
    fn workspace_chats(
        &self,
        skip: i32,
        take: i32,
        search: String,
    ) -> WorkspaceFuture<WorkspaceChatPage> {
        self.request(move |client| client.workspace_chats(skip, take, search))
    }
    fn workspace_chat(
        &self,
        workspace: Uuid,
        before: Option<i32>,
        take: i32,
    ) -> WorkspaceFuture<WorkspaceChatDetail> {
        self.request(move |client| client.workspace_chat(workspace, before, take))
    }
    fn send_workspace_chat_message(
        &self,
        workspace: Uuid,
        client_id: Uuid,
        text: String,
    ) -> WorkspaceFuture<WorkspaceChatMessage> {
        self.request(move |client| client.send_workspace_chat_message(workspace, client_id, text))
    }
    fn delete_workspace_chat_message(
        &self,
        workspace: Uuid,
        message: Uuid,
    ) -> WorkspaceFuture<WorkspaceChatMessage> {
        self.request(move |client| client.delete_workspace_chat_message(workspace, message))
    }
    fn workspace_details(&self, workspace: Uuid) -> WorkspaceFuture<WorkspaceDetails> {
        self.request(move |client| client.workspace_details(workspace))
    }
    fn create_board(&self, input: CreateBoard) -> WorkspaceFuture<BoardSummary> {
        self.request(move |client| client.create_board(&input))
    }
    fn quick_search(&self, query: String, offset: usize) -> WorkspaceFuture<QuickSearchPage> {
        self.request(move |client| client.quick_search(&query, offset))
    }
    fn record_quick_search_visit(
        &self,
        kind: QuickSearchKind,
        id: Uuid,
        query: String,
    ) -> WorkspaceFuture<()> {
        self.request(move |client| client.record_quick_search_visit(kind, id, &query))
    }
    fn home(&self, appearance: &str) -> WorkspaceFuture<boardcraft_client::HomeData> {
        let appearance = appearance.to_owned();
        self.request(move |client| client.home_with_appearance(&appearance))
    }
    fn my_work(&self, input: MyWorkInput) -> WorkspaceFuture<MyWorkData> {
        self.request(move |client| client.my_work(&input))
    }
    fn save_my_work_preferences(
        &self,
        input: SaveMyWorkPreferences,
    ) -> WorkspaceFuture<MyWorkPreferences> {
        self.request(move |client| client.save_my_work_preferences(&input))
    }
    fn my_work_create_groups(&self, board: Uuid) -> WorkspaceFuture<Vec<MyWorkGroup>> {
        self.request(move |client| client.my_work_create_groups(board))
    }
    fn create_my_work_item(&self, input: CreateMyWorkItem) -> WorkspaceFuture<CreatedMyWorkItem> {
        self.request(move |client| client.create_my_work_item(&input))
    }
    fn set_board_favorite(&self, board: Uuid, favorite: bool) -> WorkspaceFuture<()> {
        self.request(move |client| client.set_board_favorite(board, favorite))
    }
    fn record_board_visit(&self, board: Uuid) -> WorkspaceFuture<()> {
        self.request(move |client| client.record_board_visit(board))
    }
    fn server_label(&self) -> String {
        let origin = self.client.origin();
        origin
            .split_once("://")
            .map_or(origin.as_str(), |(_, rest)| rest)
            .trim_end_matches('/')
            .to_owned()
    }
    fn can_change_server(&self) -> bool {
        true
    }
    fn theme(
        &self,
        surface: &str,
        appearance: &str,
    ) -> WorkspaceFuture<boardcraft_client::ThemeState> {
        let surface = surface.to_owned();
        let appearance = appearance.to_owned();
        self.request(move |client| client.theme(&surface, &appearance))
    }
    fn set_theme_preference(
        &self,
        surface: &str,
        preference: &str,
        appearance: &str,
    ) -> WorkspaceFuture<boardcraft_client::ThemeState> {
        let surface = surface.to_owned();
        let preference = preference.to_owned();
        let appearance = appearance.to_owned();
        self.request(move |client| client.set_theme_preference(&surface, &preference, &appearance))
    }
    fn pal_settings(
        &self,
        edit: boardcraft_client::PalEdit,
    ) -> WorkspaceFuture<boardcraft_client::PalSettings> {
        self.request(move |client| client.pal_settings(edit))
    }
    fn personal_settings(
        &self,
        edit: Option<boardcraft_client::PersonalEdit>,
    ) -> WorkspaceFuture<boardcraft_client::PersonalSettings> {
        self.request(move |client| client.personal_settings(edit))
    }
    fn personal_profile(&self) -> WorkspaceFuture<PersonalProfile> {
        self.request(|client| client.personal_profile())
    }
    fn save_profile_title(&self, input: SaveProfileTitle) -> WorkspaceFuture<PersonalProfile> {
        self.request(move |client| client.save_profile_title(&input))
    }
    fn notification_settings(&self) -> WorkspaceFuture<boardcraft_client::NotificationSettings> {
        self.request(|client| client.notification_settings())
    }
    fn save_notification_settings(
        &self,
        edit: boardcraft_client::SaveNotificationSettings,
    ) -> WorkspaceFuture<boardcraft_client::NotificationSettings> {
        self.request(move |client| client.save_notification_settings(&edit))
    }
    fn notifications(&self) -> WorkspaceFuture<NotificationInbox> {
        self.request(|client| client.list_notifications(false))
    }
    fn notifications_before(&self, before: Option<Uuid>) -> WorkspaceFuture<NotificationInbox> {
        self.request(move |client| client.list_notifications_before(false, before))
    }
    fn request_device_notification_permission(&self) {
        if let Some(request) = self.notification_permission {
            request();
        }
    }
    fn connected_alert(&self, row: &boardcraft_client::InboxNotification) {
        if let Some(alert) = &self.connected_alert {
            alert(row);
        }
    }
    fn notification_action(&self, action: NotificationAction) -> WorkspaceFuture<()> {
        self.request(move |client| match action {
            NotificationAction::Read { id, read } => {
                client.set_notification_read(id, read).map(drop)
            }
            NotificationAction::Delete(id) => client.delete_notification(id).map(drop),
            NotificationAction::ReadAll => client.mark_all_notifications_read().map(drop),
            NotificationAction::Open { id, .. } => client.set_notification_read(id, true).map(drop),
        })
    }
    fn read_notification_batch(
        &self,
        ids: Vec<Uuid>,
        undo: Option<String>,
    ) -> WorkspaceFuture<String> {
        self.request(move |client| client.read_notification_batch(ids, undo))
    }
    fn mark_seen(&self, ids: Vec<Uuid>) -> WorkspaceFuture<()> {
        self.request(move |client| {
            for batch in ids.chunks(100) {
                client.mark_notifications_seen(batch)?;
            }
            Ok(())
        })
    }
    fn undo_board_log(&self, board: Uuid, id: Uuid) -> WorkspaceFuture<()> {
        self.request(move |client| client.undo_board_log(board, id))
    }
    fn board_log(
        &self,
        board: Uuid,
        query: boardcraft_client::BoardLogQuery,
    ) -> WorkspaceFuture<boardcraft_client::BoardLogPage> {
        self.request(move |client| client.board_log(board, &query))
    }
    fn export_board_log(
        &self,
        board: Uuid,
        query: boardcraft_client::BoardLogQuery,
        cx: &mut gpui_kit::App,
    ) -> WorkspaceFuture<String> {
        let request = self.request(move |client| client.export_board_log(board, &query));
        let app = cx.to_async();
        let saver = self.file_saver;
        Box::pin(async move {
            let bytes = request.await?;
            let Some(saver) = saver else {
                return Err(EditError::HostFault);
            };
            let download = FileDownload::new(
                "Boardcraft-activity-log.xlsx".into(),
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
                bytes,
            );
            let save = app.update(|cx| saver(cx, download));
            save.await.map_err(|_| EditError::HostFault)?;
            Ok("Activity log saved".into())
        })
    }
    fn people(&self, query: String) -> WorkspaceFuture<Vec<DirectoryUser>> {
        self.request(move |client| client.list_users(&query))
    }
    fn directory(
        &self,
        request: boardcraft_client::teams::DirectoryRequest,
    ) -> WorkspaceFuture<boardcraft_client::teams::DirectoryPage> {
        self.request(move |client| client.directory(request))
    }
    fn board_link(&self, board: Uuid) -> String {
        format!("{}/web/boards/{board}", self.client.origin())
    }
    fn my_work_link(&self) -> String {
        format!("{}{MY_WORK_WEB_PATH}", self.client.origin())
    }
    fn parse_board_link(&self, text: &str) -> Option<Uuid> {
        let prefix = format!("{}/web/boards/", self.client.origin());
        let id = Uuid::parse_str(text.strip_prefix(prefix.as_str())?).ok()?;
        (!id.is_nil() && text == self.board_link(id)).then_some(id)
    }
}

const CELL_DRAFT_BYTE_LIMIT: usize = 2 * 1024 * 1024;

fn stored_cell_drafts(
    directory: &Path,
    actor: Uuid,
    board: Uuid,
) -> Result<Vec<StoredCellDraft>, EditError> {
    if actor.is_nil() || board.is_nil() {
        return Err(EditError::InvalidDraft);
    }
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(EditError::Transport),
    };
    let mut drafts = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| EditError::Transport)?;
        if !entry
            .file_type()
            .map_err(|_| EditError::Transport)?
            .is_file()
        {
            continue;
        }
        let name = entry.file_name();
        let Some((item, column)) = name
            .to_str()
            .and_then(|name| super::draft::cell_draft_ids(name, actor, board))
        else {
            continue;
        };
        if let Some(value) = read_draft(&entry.path())? {
            drafts.push(StoredCellDraft {
                item,
                column,
                value,
            });
        }
    }
    drafts.sort_by_key(|draft| (draft.item, draft.column));
    Ok(drafts)
}

fn draft_byte_limit(file: &Path) -> usize {
    if file
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("cell-"))
    {
        // A cell record retains both the new draft and an earlier failed intent.
        CELL_DRAFT_BYTE_LIMIT
    } else {
        1_200_000
    }
}

fn read_draft(file: &Path) -> Result<Option<String>, EditError> {
    let limit = draft_byte_limit(file);
    let input = match fs::File::open(file) {
        Ok(input) => input,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(EditError::Transport),
    };
    let mut value = String::new();
    input
        .take(limit as u64 + 1)
        .read_to_string(&mut value)
        .map_err(|_| EditError::Transport)?;
    if value.len() > limit {
        return Err(EditError::Transport);
    }
    Ok(Some(value))
}

fn adopt_legacy_draft(file: &Path, legacy: &Path) -> Result<(), EditError> {
    if file.exists() || !legacy.exists() {
        return Ok(());
    }
    fs::create_dir_all(file.parent().ok_or(EditError::Transport)?)
        .map_err(|_| EditError::Transport)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(file.with_extension("lock"))
        .map_err(|_| EditError::Transport)?;
    lock.lock().map_err(|_| EditError::Transport)?;
    if !file.exists() && legacy.exists() {
        fs::rename(legacy, file).map_err(|_| EditError::Transport)?;
    }
    Ok(())
}

fn update_draft(
    file: &Path,
    expected: Option<String>,
    wanted: Option<String>,
) -> Result<bool, EditError> {
    let directory = file.parent().ok_or(EditError::Transport)?;
    fs::create_dir_all(directory).map_err(|_| EditError::Transport)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(file.with_extension("lock"))
        .map_err(|_| EditError::Transport)?;
    lock.lock().map_err(|_| EditError::Transport)?;
    if read_draft(file)? != expected {
        return Ok(false);
    }
    if let Some(wanted) = wanted {
        if wanted.len() > draft_byte_limit(file) {
            return Err(EditError::InvalidDraft);
        }
        let pending = file.with_extension(format!("{}.pending", Uuid::new_v4()));
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        // Android honours Unix modes and keeps the draft private even if the
        // directory's mode is broader. Windows files inherit the ACL of the
        // app-private directory supplied by the shell.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let result = (|| -> std::io::Result<()> {
            let mut output = options.open(&pending)?;
            output.write_all(wanted.as_bytes())?;
            output.sync_all()?;
            drop(output);
            fs::rename(&pending, file)
        })();
        if result.is_err() {
            let _ = fs::remove_file(pending);
        }
        result.map_err(|_| EditError::Transport)?;
    } else {
        match fs::remove_file(file) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(EditError::Transport),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn workspace_links_use_canonical_web_routes_and_same_origin(cx: &mut gpui_kit::TestAppContext) {
        let board = Uuid::from_u128(201);
        let transport =
            NativeSessionTransport::new(EditClient::new(5085), cx.background_executor.clone());
        let canonical = format!("http://127.0.0.1:5085/web/boards/{board}");
        assert_eq!(transport.board_link(board), canonical);
        assert_eq!(
            transport.my_work_link(),
            "http://127.0.0.1:5085/web/my-work"
        );
        assert_eq!(transport.parse_board_link(&canonical), Some(board));
        assert_eq!(
            transport.parse_board_link(&format!("http://127.0.0.1:5085/boards/{board}")),
            None
        );
        assert_eq!(
            transport.parse_board_link(&format!("http://127.0.0.1:5086/web/boards/{board}")),
            None
        );
    }

    #[gpui_kit::test]
    fn legacy_status_label_draft_paths_come_from_the_injected_shell_capability(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let directory =
            std::env::temp_dir().join(format!("boardcraft-legacy-draft-{}", Uuid::new_v4()));
        let drafts = directory.join("origin-1234");
        fs::create_dir_all(&drafts).unwrap();
        let legacy_directory = directory.join("legacy");
        fs::create_dir_all(&legacy_directory).unwrap();
        let actor = Uuid::new_v4();
        let board = Uuid::new_v4();
        let column = Uuid::new_v4();
        let key = format!("status-labels:{actor}:{board}:{column}");
        let suffix = format!("{actor}-{board}-{column}");
        let legacy = legacy_directory.join(format!("status-labels-1234-{suffix}.json"));
        fs::write(&legacy, "legacy labels").unwrap();

        let transport =
            NativeSessionTransport::new(EditClient::new(1234), cx.background_executor.clone())
                .draft_directory(drafts.clone())
                .with_legacy_draft_path({
                    let legacy_directory = legacy_directory.clone();
                    move |suffix| {
                        Some(legacy_directory.join(format!("status-labels-1234-{suffix}.json")))
                    }
                });
        assert_eq!(transport.legacy_draft_file(&key), Some(legacy.clone()));
        // Only the status-label family can fall back to a legacy file, even if
        // a shell capability would answer for any suffix.
        assert!(
            transport
                .legacy_draft_file(&format!("cell:{actor}:{board}:{column}:{}", Uuid::new_v4()))
                .is_none()
        );
        let file = transport.draft_file(&key).unwrap();
        adopt_legacy_draft(&file, &transport.legacy_draft_file(&key).unwrap()).unwrap();
        assert!(!legacy.exists());
        assert_eq!(read_draft(&file).unwrap().as_deref(), Some("legacy labels"));

        // Without a shell capability there is no legacy location to read.
        let without =
            NativeSessionTransport::new(EditClient::new(1234), cx.background_executor.clone())
                .draft_directory(drafts);
        assert!(without.legacy_draft_file(&key).is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    #[gpui_kit::test]
    fn cell_drafts_share_connection_store_and_preserve_source_sized_text(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let directory =
            std::env::temp_dir().join(format!("boardcraft-cell-draft-{}", Uuid::new_v4()));
        let transport =
            NativeSessionTransport::new(EditClient::new(1234), cx.background_executor.clone())
                .draft_directory(directory.clone());
        let actor = Uuid::new_v4();
        let board = Uuid::new_v4();
        let item = Uuid::new_v4();
        let column = Uuid::new_v4();
        let key = format!("cell:{actor}:{board}:{item}:{column}");
        let file = transport.draft_file(&key).unwrap();
        let label_key = format!("status-labels:{actor}:{board}:{column}");
        assert_ne!(file, transport.draft_file(&label_key).unwrap());
        let map_key = format!("map-view:{actor}:{board}:{column}");
        let map_file = transport.draft_file(&map_key).unwrap();
        assert_ne!(file, map_file);
        assert_ne!(transport.draft_file(&label_key).unwrap(), map_file);
        assert!(map_file.starts_with(&directory));
        let map_draft = serde_json::json!({"location_column_id": column}).to_string();
        assert!(update_draft(&map_file, None, Some(map_draft.clone())).unwrap());
        assert_eq!(
            read_draft(&transport.draft_file(&map_key).unwrap()).unwrap(),
            Some(map_draft)
        );
        assert!(
            transport
                .draft_file(&format!("map-view:{actor}:{board}"))
                .is_err()
        );
        assert!(transport.draft_file("map-view:../draft").is_err());
        let kanban_key = format!("kanban-view:{actor}:{board}:{column}");
        let kanban_file = transport.draft_file(&kanban_key).unwrap();
        assert!(kanban_file.starts_with(&directory));
        assert_ne!(kanban_file, map_file);
        let kanban_draft =
            serde_json::json!({"status_column_id": column, "group_by_column_id": column})
                .to_string();
        assert!(update_draft(&kanban_file, None, Some(kanban_draft.clone())).unwrap());
        assert_eq!(
            read_draft(&transport.draft_file(&kanban_key).unwrap()).unwrap(),
            Some(kanban_draft.clone())
        );
        assert!(update_draft(&kanban_file, Some(kanban_draft), None).unwrap());
        assert_eq!(read_draft(&kanban_file).unwrap(), None);
        assert!(
            transport
                .draft_file(&format!("kanban-view:{actor}:{board}"))
                .is_err()
        );
        assert!(
            transport
                .draft_file(&format!("kanban-view:{actor}:{board}:{column}:extra"))
                .is_err()
        );
        assert!(transport.draft_file("kanban-view:../draft").is_err());
        let calendar_key = format!("calendar-view:{actor}:{board}:{column}");
        let calendar_file = transport.draft_file(&calendar_key).unwrap();
        assert_ne!(calendar_file, map_file);
        assert_ne!(calendar_file, kanban_file);
        let calendar_draft =
            serde_json::json!({"date_column_id":column,"end_date_column_id":item}).to_string();
        assert!(update_draft(&calendar_file, None, Some(calendar_draft.clone())).unwrap());
        assert_eq!(
            read_draft(&transport.draft_file(&calendar_key).unwrap()).unwrap(),
            Some(calendar_draft.clone())
        );
        assert!(!update_draft(&calendar_file, None, None).unwrap());
        assert!(update_draft(&calendar_file, Some(calendar_draft), None).unwrap());
        assert_eq!(read_draft(&calendar_file).unwrap(), None);
        assert!(
            transport
                .draft_file(&format!("calendar-view:{actor}:{board}"))
                .is_err()
        );
        assert!(
            transport
                .draft_file(&format!("calendar-view:{actor}:{board}:{column}:extra"))
                .is_err()
        );
        assert!(transport.draft_file("calendar-view:../draft").is_err());
        let interval_draft =
            serde_json::json!({"date_column_id":column,"end_date_column_id":item}).to_string();
        let mut interval_files = Vec::new();
        for kind in ["timeline", "gantt"] {
            let interval_key = format!("{kind}-view:{actor}:{board}:{column}");
            let interval_file = transport.draft_file(&interval_key).unwrap();
            assert_ne!(interval_file, calendar_file);
            assert_ne!(interval_file, map_file);
            assert_ne!(interval_file, kanban_file);
            assert!(!interval_files.contains(&interval_file));
            interval_files.push(interval_file.clone());
            assert!(update_draft(&interval_file, None, Some(interval_draft.clone())).unwrap());
            assert_eq!(
                read_draft(&transport.draft_file(&interval_key).unwrap()).unwrap(),
                Some(interval_draft.clone())
            );
            assert!(!update_draft(&interval_file, None, None).unwrap());
            assert!(update_draft(&interval_file, Some(interval_draft.clone()), None).unwrap());
            assert_eq!(read_draft(&interval_file).unwrap(), None);
            assert!(
                transport
                    .draft_file(&format!("{kind}-view:{actor}:{board}"))
                    .is_err()
            );
            assert!(
                transport
                    .draft_file(&format!("{kind}-view:{actor}:{board}:{column}:extra"))
                    .is_err()
            );
            assert!(
                transport
                    .draft_file(&format!("{kind}-view:../draft"))
                    .is_err()
            );
        }

        let view = Uuid::new_v4();
        let charts_key = format!("charts-view:{actor}:{board}:{view}");
        let charts_file = transport.draft_file(&charts_key).unwrap();
        let journal_key = format!("chart-widgets:{actor}:{board}:{view}");
        let journal_file = transport.draft_file(&journal_key).unwrap();
        assert_ne!(journal_file, charts_file);
        let widget_id = format!("{view}-chart");
        let widget = serde_json::json!({"id":widget_id,"name":"Chart","kind":"bar","aggregation":"count","date_bucket":"week","breakdown_column_id":"$name"});
        let dashboard = serde_json::json!({"chart_widgets":[widget.clone()]}).to_string();
        assert!(update_draft(&charts_file, None, Some(dashboard.clone())).unwrap());
        let mut journal = serde_json::json!({});
        journal[&widget_id] = serde_json::json!({"widget":widget,"revision":7});
        let first = journal.to_string();
        assert!(update_draft(&journal_file, None, Some(first.clone())).unwrap());
        journal["imported:chart/second"] = serde_json::json!({"widget":{"id":"imported:chart/second","name":"Keep other widget","kind":"number"},"revision":7});
        let second = journal.to_string();
        assert!(update_draft(&journal_file, Some(first.clone()), Some(second.clone())).unwrap());
        assert!(!update_draft(&journal_file, Some(first), None).unwrap());
        let restored: serde_json::Value = serde_json::from_str(
            &read_draft(&transport.draft_file(&journal_key).unwrap())
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(restored[&widget_id]["widget"]["id"], widget_id);
        assert_eq!(restored[&widget_id]["revision"], 7);
        assert_eq!(
            restored["imported:chart/second"]["widget"]["name"],
            "Keep other widget"
        );
        for other_key in [
            format!("chart-widgets:{}:{board}:{view}", Uuid::new_v4()),
            format!("chart-widgets:{actor}:{}:{view}", Uuid::new_v4()),
            format!("chart-widgets:{actor}:{board}:{}", Uuid::new_v4()),
        ] {
            let other_file = transport.draft_file(&other_key).unwrap();
            assert_ne!(other_file, journal_file);
            assert_eq!(read_draft(&other_file).unwrap(), None);
        }
        journal.as_object_mut().unwrap().remove(&widget_id);
        let removed = journal.to_string();
        assert!(update_draft(&journal_file, Some(second), Some(removed.clone())).unwrap());
        assert_eq!(read_draft(&journal_file).unwrap(), Some(removed.clone()));
        assert_eq!(read_draft(&charts_file).unwrap(), Some(dashboard.clone()));
        assert!(update_draft(&journal_file, Some(removed), None).unwrap());
        assert!(update_draft(&charts_file, Some(dashboard), None).unwrap());
        for kind in ["charts-view", "chart-widgets"] {
            assert!(
                transport
                    .draft_file(&format!("{kind}:{actor}:{board}"))
                    .is_err()
            );
            assert!(
                transport
                    .draft_file(&format!("{kind}:{actor}:{board}:{view}:extra"))
                    .is_err()
            );
            assert!(transport.draft_file(&format!("{kind}:../draft")).is_err());
        }

        // Item conversations keep drafts isolated by signed-in actor, board and item.
        let conversation_key = format!("conversation:{actor}:{board}:{item}");
        let conversation_file = transport.draft_file(&conversation_key).unwrap();
        let first_conversation =
            serde_json::json!({"body":"Retained update", "revision":7}).to_string();
        let changed_conversation =
            serde_json::json!({"body":"Retained reply", "revision":8}).to_string();
        assert!(update_draft(&conversation_file, None, Some(first_conversation.clone())).unwrap());
        assert_eq!(
            read_draft(&transport.draft_file(&conversation_key).unwrap()).unwrap(),
            Some(first_conversation.clone())
        );
        assert!(
            update_draft(
                &conversation_file,
                Some(first_conversation.clone()),
                Some(changed_conversation.clone())
            )
            .unwrap()
        );
        assert!(!update_draft(&conversation_file, Some(first_conversation), None).unwrap());
        assert_eq!(
            read_draft(&conversation_file).unwrap(),
            Some(changed_conversation.clone())
        );
        for other in [
            format!("conversation:{}:{board}:{item}", Uuid::new_v4()),
            format!("conversation:{actor}:{}:{item}", Uuid::new_v4()),
            format!("conversation:{actor}:{board}:{}", Uuid::new_v4()),
        ] {
            let other_file = transport.draft_file(&other).unwrap();
            assert_ne!(other_file, conversation_file);
            assert_eq!(read_draft(&other_file).unwrap(), None);
        }
        assert!(
            transport
                .draft_file(&format!("conversation:{actor}:{board}"))
                .is_err()
        );
        assert!(
            transport
                .draft_file(&format!("conversation:{actor}:{board}:{item}:extra"))
                .is_err()
        );
        assert!(transport.draft_file("conversation:../draft").is_err());
        assert!(update_draft(&conversation_file, Some(changed_conversation), None).unwrap());
        assert_eq!(read_draft(&conversation_file).unwrap(), None);

        let item_files_key = format!("item-files:{actor}:{board}:{item}");
        let item_files_file = transport.draft_file(&item_files_key).unwrap();
        let pending_file =
            serde_json::json!({"pending":[{"name":"retained.txt","content":[97]}],"revision":8})
                .to_string();
        assert!(update_draft(&item_files_file, None, Some(pending_file.clone())).unwrap());
        assert_eq!(
            read_draft(&transport.draft_file(&item_files_key).unwrap()).unwrap(),
            Some(pending_file.clone())
        );
        assert_ne!(item_files_file, conversation_file);
        for other in [
            format!("item-files:{}:{board}:{item}", Uuid::new_v4()),
            format!("item-files:{actor}:{}:{item}", Uuid::new_v4()),
            format!("item-files:{actor}:{board}:{}", Uuid::new_v4()),
        ] {
            let other_file = transport.draft_file(&other).unwrap();
            assert_ne!(other_file, item_files_file);
            assert_eq!(read_draft(&other_file).unwrap(), None);
        }
        for invalid in [
            format!("item-files:{actor}:{board}"),
            format!("item-files:{actor}:{board}:{item}:extra"),
            "item-files:../draft".into(),
        ] {
            assert!(transport.draft_file(&invalid).is_err());
        }
        assert!(!update_draft(&item_files_file, Some("stale".into()), None).unwrap());
        assert_eq!(
            read_draft(&item_files_file).unwrap(),
            Some(pending_file.clone())
        );
        assert!(update_draft(&item_files_file, Some(pending_file), None).unwrap());
        assert_eq!(read_draft(&item_files_file).unwrap(), None);

        let form_draft_key = format!("form-draft:{actor}:{board}:{view}");
        let table_key = format!("table-view:{actor}:{board}:{view}");
        let table_file = transport.draft_file(&table_key).unwrap();
        let table_draft = serde_json::json!({"settings":{"search":"Retained table","group_by_column_id":column,"hidden_column_ids":[column.to_string()]},"revision":7}).to_string();
        assert!(update_draft(&table_file, None, Some(table_draft.clone())).unwrap());
        assert_eq!(read_draft(&table_file).unwrap(), Some(table_draft.clone()));
        assert!(!update_draft(&table_file, Some("stale".into()), None).unwrap());
        assert!(update_draft(&table_file, Some(table_draft), None).unwrap());
        let form_response_key = format!("form-response:{actor}:{board}:{view}");
        let form_draft_file = transport.draft_file(&form_draft_key).unwrap();
        let form_response_file = transport.draft_file(&form_response_key).unwrap();
        assert_ne!(form_draft_file, form_response_file);
        let definition = serde_json::json!({"form":{"title":"Retained intake","questions":[{"column_id":"$name","required":true}]},"revision":7}).to_string();
        let response = serde_json::json!({"id":item,"revision":7,"answers":{"$name":{"column_id":"$name","text":"  Retained response  "}},"attempt":[{"column_id":"$name","text":"  Retained response  "}]}).to_string();
        assert!(update_draft(&form_draft_file, None, Some(definition.clone())).unwrap());
        assert!(update_draft(&form_response_file, None, Some(response.clone())).unwrap());
        assert_eq!(
            read_draft(&form_response_file).unwrap(),
            Some(response.clone())
        );
        assert!(!update_draft(&form_response_file, Some("stale".into()), None).unwrap());
        for prefix in ["form-draft", "form-response", "table-view"] {
            for other in [
                format!("{prefix}:{}:{board}:{view}", Uuid::new_v4()),
                format!("{prefix}:{actor}:{}:{view}", Uuid::new_v4()),
                format!("{prefix}:{actor}:{board}:{}", Uuid::new_v4()),
            ] {
                assert_eq!(
                    read_draft(&transport.draft_file(&other).unwrap()).unwrap(),
                    None
                );
            }
            assert!(
                transport
                    .draft_file(&format!("{prefix}:{actor}:{board}:{view}:extra"))
                    .is_err()
            );
            assert!(transport.draft_file(&format!("{prefix}:../draft")).is_err());
        }
        assert!(update_draft(&form_response_file, Some(response), None).unwrap());
        assert_eq!(
            read_draft(&form_draft_file).unwrap(),
            Some(definition.clone())
        );
        assert!(update_draft(&form_draft_file, Some(definition), None).unwrap());

        let entry_key = format!("item-entry:{actor}:{board}");
        let entry_file = transport.draft_file(&entry_key).unwrap();
        let other_actor = transport
            .draft_file(&format!("item-entry:{}:{board}", Uuid::new_v4()))
            .unwrap();
        let other_board = transport
            .draft_file(&format!("item-entry:{actor}:{}", Uuid::new_v4()))
            .unwrap();
        assert_ne!(entry_file, other_actor);
        assert_ne!(entry_file, other_board);
        assert_ne!(entry_file, kanban_file);
        let lane = format!("kanban:{column}:done");
        let blank = format!("kanban:{column}:");
        let other_column_lane = format!("kanban:{}:done", Uuid::new_v4());
        let mut entries =
            serde_json::json!({"g-a":{"id":Uuid::new_v4(),"title":"Keep table draft"}});
        entries[&lane] = serde_json::json!({"id":item,"title":"  Retained Kanban name  "});
        let initial_entries = entries.to_string();
        assert!(update_draft(&entry_file, None, Some(initial_entries.clone())).unwrap());
        assert_eq!(
            read_draft(&transport.draft_file(&entry_key).unwrap()).unwrap(),
            Some(initial_entries.clone())
        );
        assert_eq!(read_draft(&other_actor).unwrap(), None);
        assert_eq!(read_draft(&other_board).unwrap(), None);
        entries[&blank] = serde_json::json!({"id":Uuid::new_v4(),"title":"Blank lane draft"});
        entries[&other_column_lane] =
            serde_json::json!({"id":Uuid::new_v4(),"title":"Other column draft"});
        entries[&lane]["title"] = serde_json::json!("");
        let cleared_name = entries.to_string();
        assert!(
            update_draft(
                &entry_file,
                Some(initial_entries.clone()),
                Some(cleared_name.clone())
            )
            .unwrap()
        );
        assert!(!update_draft(&entry_file, Some(initial_entries), None).unwrap());
        let restored: serde_json::Value =
            serde_json::from_str(&read_draft(&entry_file).unwrap().unwrap()).unwrap();
        assert_eq!(restored[&lane]["id"], item.to_string());
        assert_eq!(restored[&lane]["title"], "");
        assert_eq!(restored[&blank]["title"], "Blank lane draft");
        assert_eq!(restored[&other_column_lane]["title"], "Other column draft");
        assert_eq!(restored["g-a"]["title"], "Keep table draft");
        assert!(update_draft(&other_actor, None, Some("other actor entries".into())).unwrap());
        assert_eq!(read_draft(&entry_file).unwrap(), Some(cleared_name.clone()));
        assert!(update_draft(&entry_file, Some(cleared_name), None).unwrap());
        assert_eq!(read_draft(&entry_file).unwrap(), None);
        assert_eq!(
            read_draft(&other_actor).unwrap().as_deref(),
            Some("other actor entries")
        );
        assert!(
            transport
                .draft_file(&format!("item-entry:{actor}:{board}:extra"))
                .is_err()
        );
        assert!(transport.draft_file("item-entry:../draft").is_err());

        assert!(
            transport
                .draft_file(&format!("bulk-status:{actor}:{board}"))
                .is_ok()
        );
        assert!(file.starts_with(&directory));
        assert!(transport.legacy_draft_file(&key).is_none());
        assert!(
            transport
                .draft_file(&format!("cell:{actor}:{board}:{column}"))
                .is_err()
        );
        assert!(transport.draft_file("cell:../draft").is_err());
        let source_value = "\u{0001}".repeat(100_000);
        let exact = serde_json::json!({
            "value": source_value,
            "revision": 3,
            "failed": false,
            "previous_failure": {"value": source_value, "revision": 2},
        })
        .to_string();
        assert!(exact.len() > 1_200_000);
        assert!(exact.len() < CELL_DRAFT_BYTE_LIMIT);
        assert!(update_draft(&file, None, Some(exact.clone())).unwrap());
        assert_eq!(read_draft(&file).unwrap(), Some(exact.clone()));
        let orphan_item = Uuid::new_v4();
        let orphan_column = Uuid::new_v4();
        let orphan = transport
            .draft_file(&format!(
                "cell:{actor}:{board}:{orphan_item}:{orphan_column}"
            ))
            .unwrap();
        let orphan_value = r#"{"value":"Removed field intent","revision":1,"failed":true}"#;
        fs::write(&orphan, orphan_value).unwrap();
        fs::write(
            directory.join(format!(
                "cell-{}-{board}-{item}-{column}.json",
                Uuid::new_v4()
            )),
            "other actor",
        )
        .unwrap();
        fs::write(
            directory.join(format!("cell-{actor}-{board}-invalid.json")),
            "invalid identity",
        )
        .unwrap();
        let other_origin = directory.join("other-origin");
        fs::create_dir(&other_origin).unwrap();
        fs::write(other_origin.join(file.file_name().unwrap()), "other origin").unwrap();
        let discovered = stored_cell_drafts(&directory, actor, board).unwrap();
        assert_eq!(discovered.len(), 2);
        assert!(discovered.contains(&StoredCellDraft {
            item,
            column,
            value: exact.clone()
        }));
        assert!(discovered.contains(&StoredCellDraft {
            item: orphan_item,
            column: orphan_column,
            value: orphan_value.into()
        }));
        assert!(!update_draft(&file, None, None).unwrap());
        assert_eq!(
            update_draft(
                &file,
                Some(exact.clone()),
                Some("x".repeat(CELL_DRAFT_BYTE_LIMIT + 1))
            ),
            Err(EditError::InvalidDraft)
        );
        assert_eq!(read_draft(&file).unwrap(), Some(exact.clone()));
        assert!(update_draft(&file, Some(exact), None).unwrap());
        assert_eq!(read_draft(&file).unwrap(), None);
        fs::write(&file, "x".repeat(CELL_DRAFT_BYTE_LIMIT + 1)).unwrap();
        assert_eq!(read_draft(&file), Err(EditError::Transport));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn legacy_journal_keeps_exact_bytes_and_rejects_stale_replacement() {
        let directory = std::env::temp_dir().join(format!("boardcraft-labels-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let legacy = directory.join("legacy.json");
        let current = directory.join("origin/current.json");
        let raw = r##"[["working","  Waiting  ","#ffcb00"]]"##;
        fs::write(&legacy, raw).unwrap();
        adopt_legacy_draft(&current, &legacy).unwrap();
        assert!(!legacy.exists());
        assert_eq!(read_draft(&current).unwrap().as_deref(), Some(raw));
        assert!(!update_draft(&current, None, Some("stale".into())).unwrap());
        assert_eq!(read_draft(&current).unwrap().as_deref(), Some(raw));
        assert!(update_draft(&current, Some(raw.into()), None).unwrap());
        assert_eq!(read_draft(&current).unwrap(), None);
        fs::remove_dir_all(directory).unwrap();
    }
}
