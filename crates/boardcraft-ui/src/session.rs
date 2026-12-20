//! Transport boundary used by the single shared board UI.
use crate::automation::{AutomationFuture, AutomationTransport};
pub use boardcraft_client::ItemImportError;
use boardcraft_client::{
    ArchiveRead, AutomationCatalog, AutomationHistory, AutomationRule, ButtonOutcome, CellEdit,
    CellValue, ChangeTimeSession, ChartReport, ColumnTable, CreateColumn, CreateKanbanItem,
    DirectoryUser, EditError, FileEntry, FilePage, GroupSelection, MainTableRead, MapQuery,
    MapReport, NameEdit, RangeSelection, RecoveryRequest, RemoveColumnFile, ReorderColumns,
    SaveAutomationRule, SaveDropdownOptions, SaveMapView, SaveStatusDefaults, SaveVisualView,
    SavedItem, SavedStatusLabel, SavedView, SetColumnState, StatusCell, StatusDefaults, StatusEdit,
    StatusLabelEdit, StatusLabels, StatusTable, TableCommand, TableWindow, TimeSessionOutcome,
    TrackedHistory, TypedCell, UploadColumnFile, UploadItemFile, UserPresentation, UserTimeFormat,
    ViewFacets, ViewFacetsQuery, ViewFilters, ViewPrincipal, VisualQuery, VisualReport,
};
pub use boardcraft_client::{ColumnSaveError, ExtractionError};
use boardcraft_client::{
    ConnectionBoardPage, ConnectionCell, ConnectionItemPage, ConnectionPreview, MirrorBoardChoice,
    SaveBoardConnections,
};
use boardcraft_client::{
    DeleteView, DuplicateView, ReorderViews, SaveBoardView, TableViewQuery, ViewCatalog,
};
use boardcraft_client::{
    ExtractionAvailability, ExtractionRequest, ExtractionResult, SaveExtractedValue,
};
use boardcraft_client::{ItemImportConfig, ItemImportRecord, MAXIMUM_FILE_BYTES};
use futures::{
    FutureExt,
    future::{LocalBoxFuture, Shared, poll_fn},
};
use gpui_kit::{BackgroundExecutor, ClipboardItem};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    future::Future,
    pin::Pin,
    rc::{Rc, Weak},
    task::{Poll, Waker},
};
use uuid::Uuid;

/// Draft keys and the file names they map to are product policy; shells only
/// provide the per-origin directory and filesystem I/O.
pub mod draft;
#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub use native::{
    NativeSessionTransport, native_file_picker, native_selected_files, selected_path_file,
};

pub type BoardFuture<T> = AutomationFuture<T>;
pub type ColumnSaveFuture = LocalBoxFuture<'static, Result<ColumnTable, ColumnSaveError>>;
pub type ExtractionFuture<T> = LocalBoxFuture<'static, Result<T, ExtractionError>>;
pub type ItemImportFuture<T> = LocalBoxFuture<'static, Result<T, ItemImportError>>;
pub type FormSubmitFuture = LocalBoxFuture<
    'static,
    Result<boardcraft_client::BoardFormResult, boardcraft_client::BoardFormError>,
>;
pub type FormSaveFuture =
    LocalBoxFuture<'static, Result<SavedView, boardcraft_client::BoardFormError>>;
pub type SelectionExportFuture = LocalBoxFuture<'static, Result<Vec<u8>, String>>;

/// The picker starts in the pointer/keyboard gesture; reading bytes stays lazy.
pub type FilePickFuture = LocalBoxFuture<'static, Result<Option<Vec<SelectedFile>>, String>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilePickOptions {
    pub multiple: bool,
    pub accepted_mime_types: &'static [&'static str],
}
/// True once the shell accepts the download. Cancelling a native save dialog
/// returns false so callers can avoid reporting a successful export.
pub type FileSaveFuture = LocalBoxFuture<'static, Result<bool, String>>;
/// A launched external viewer retains an opaque OS cache lease until the
/// shared preview closes. `None` means no installed app can open the file.
pub type FileOpenFuture = LocalBoxFuture<'static, Result<Option<Box<dyn std::any::Any>>, String>>;
/// The shell decodes one still picture to straight-alpha RGBA8. The browser
/// supplies its own AVIF decoder here; native shells leave it unset and the
/// shared preview uses the pure-Rust decoder.
pub type ImageDecodeFuture = LocalBoxFuture<'static, Result<DecodedImage, String>>;
type SelectedFileRead = dyn Fn(u64) -> LocalBoxFuture<'static, Result<Vec<u8>, String>>;
type SelectedFileRangeRead = dyn Fn(u64, usize) -> LocalBoxFuture<'static, Result<Vec<u8>, String>>;

#[derive(Clone)]
pub struct SelectedFile {
    name: String,
    size: u64,
    read: Rc<SelectedFileRead>,
    range: Option<Rc<SelectedFileRangeRead>>,
}
impl SelectedFile {
    pub fn new(
        name: String,
        size: u64,
        read: impl Fn() -> LocalBoxFuture<'static, Result<Vec<u8>, String>> + 'static,
    ) -> Self {
        Self::with_bounded_read(name, size, move |_| read())
    }
    pub fn with_bounded_read(
        name: String,
        size: u64,
        read: impl Fn(u64) -> LocalBoxFuture<'static, Result<Vec<u8>, String>> + 'static,
    ) -> Self {
        Self {
            name,
            size,
            read: Rc::new(read),
            range: None,
        }
    }
    pub fn with_range_reader(
        mut self,
        read: impl Fn(u64, usize) -> LocalBoxFuture<'static, Result<Vec<u8>, String>> + 'static,
    ) -> Self {
        self.range = Some(Rc::new(read));
        self
    }
    pub fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> LocalBoxFuture<'static, Result<Vec<u8>, String>> {
        if let Some(read) = &self.range {
            return read(offset, len);
        }
        let read = self.read.clone();
        let size = self.size;
        Box::pin(async move {
            if size > MAXIMUM_FILE_BYTES {
                return Err("This file cannot be read in ranges. Select it again.".into());
            }
            let bytes = read(MAXIMUM_FILE_BYTES).await?;
            let start = usize::try_from(offset).map_err(|_| "Invalid file offset.".to_owned())?;
            let end = start
                .checked_add(len)
                .filter(|end| *end <= bytes.len())
                .ok_or_else(|| "Invalid file range.".to_owned())?;
            Ok(bytes[start..end].to_vec())
        })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn size(&self) -> u64 {
        self.size
    }
    pub fn read(&self) -> LocalBoxFuture<'static, Result<Vec<u8>, String>> {
        self.read_with_limit(MAXIMUM_FILE_BYTES)
    }
    pub fn read_with_limit(&self, limit: u64) -> LocalBoxFuture<'static, Result<Vec<u8>, String>> {
        (self.read)(limit)
    }
}

/// Raw content from an actual paste gesture. Interpretation and insertion are
/// owned by the shared editor; shells only expose the OS clipboard formats.
#[derive(Clone, Default)]
pub struct ClipboardPaste {
    pub text: String,
    pub html: Option<String>,
    pub files: Vec<SelectedFile>,
    /// Formats such as a Windows DIB need background conversion before the
    /// resulting file has a truthful name and byte length. Reuse the normal
    /// file-selection future; the shared editor retains all insertion state.
    pub deferred_files: Option<Rc<dyn Fn() -> FilePickFuture>>,
}

pub type RichPasteCallback = Rc<dyn Fn(ClipboardPaste) -> bool>;
/// Browser file drags expose file handles only at drop time.
pub type FileDropCallback = Rc<dyn Fn(f32, f32, Option<Vec<SelectedFile>>) -> bool>;

/// `false` prepares the focused selection. `true` commits a cut only after
/// the shell has successfully written the requested clipboard representations.
pub type RichCopyCallback = Rc<dyn Fn(bool) -> Option<ClipboardPaste>>;

/// One accepted file read handed to the shell's save-path adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDownload {
    name: String,
    content_type: String,
    bytes: Vec<u8>,
}
impl FileDownload {
    pub fn new(name: String, content_type: String, bytes: Vec<u8>) -> Self {
        Self {
            name,
            content_type,
            bytes,
        }
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn content_type(&self) -> &str {
        &self.content_type
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn into_parts(self) -> (String, String, Vec<u8>) {
        (self.name, self.content_type, self.bytes)
    }
}

/// Straight-alpha RGBA8 pixels returned by a shell's still-image decoder.
/// The shared Files preview swizzles them to GPUI's BGRA frame itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}
impl DecodedImage {
    /// Rejects a buffer that could not describe the declared pixels.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        (width > 0 && height > 0 && rgba.len() == expected).then_some(Self {
            width,
            height,
            rgba,
        })
    }
    pub fn into_parts(self) -> (u32, u32, Vec<u8>) {
        (self.width, self.height, self.rgba)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredCellDraft {
    pub item: Uuid,
    pub column: Uuid,
    pub value: String,
}

/// Shells implement I/O; screen state, controls and result handling stay shared.
pub trait BoardTransport: AutomationTransport {
    fn web_origin(&self) -> String {
        String::new()
    }

    fn monday_account_details(
        &self,
        _: String,
        _: bool,
        _: String,
        _: i32,
    ) -> ItemImportFuture<boardcraft_client::AccountImportDetails> {
        Box::pin(async {
            Err(boardcraft_client::ItemImportError::Request(
                boardcraft_client::EditError::Transport,
            ))
        })
    }
    fn monday_account_file(&self, _: String, _: String) -> ItemImportFuture<String> {
        Box::pin(async {
            Err(boardcraft_client::ItemImportError::Request(
                boardcraft_client::EditError::Transport,
            ))
        })
    }
    /// Windows export flow that streams the server-side account file into a
    /// shell-chosen destination. The desktop shell owns the save dialog and
    /// destination write behind `NativeSessionTransport::with_account_entry_saver`;
    /// other targets save the downloaded bytes through the shared file saver.
    #[cfg(windows)]
    fn save_account_entry(
        &self,
        _: &mut gpui_kit::App,
        _: String,
        _: String,
        _: String,
    ) -> ItemImportFuture<bool> {
        Box::pin(async { Err(boardcraft_client::EditError::Transport.into()) })
    }
    fn monday_account_catalog(&self) -> ItemImportFuture<boardcraft_client::AccountImportCatalog> {
        Box::pin(async {
            Err(boardcraft_client::ItemImportError::Request(
                boardcraft_client::EditError::Transport,
            ))
        })
    }
    fn upload_monday_account_chunk(
        &self,
        _: Uuid,
        _: String,
        _: u64,
        _: u64,
        _: Vec<u8>,
        _: bool,
    ) -> ItemImportFuture<String> {
        Box::pin(async {
            Err(boardcraft_client::ItemImportError::Request(
                boardcraft_client::EditError::Transport,
            ))
        })
    }
    fn monday_account_progress(&self, _: bool, _: Option<bool>) -> ItemImportFuture<String> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn import_monday_account(&self, _: String, _: String, _: bool) -> ItemImportFuture<String> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn upload_item_import(
        &self,
        _: Uuid,
        _: Uuid,
        _: String,
        _: Vec<u8>,
    ) -> ItemImportFuture<ItemImportRecord> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn read_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        header_row: u32,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.read_item_import_sheet(board, id, header_row, None)
    }
    fn read_item_import_sheet(
        &self,
        _: Uuid,
        _: Uuid,
        _: u32,
        _: Option<String>,
    ) -> ItemImportFuture<ItemImportRecord> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn recent_item_imports(&self, _: Uuid) -> ItemImportFuture<Vec<ItemImportRecord>> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn validate_item_import(
        &self,
        _: Uuid,
        _: Uuid,
        _: i64,
        _: ItemImportConfig,
        _: Option<String>,
    ) -> ItemImportFuture<ItemImportRecord> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn apply_item_import(&self, _: Uuid, _: Uuid, _: i64) -> ItemImportFuture<ItemImportRecord> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn extraction_availability(&self) -> BoardFuture<ExtractionAvailability> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn run_column_extraction(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: ExtractionRequest,
    ) -> ExtractionFuture<ExtractionResult> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn save_extracted_value(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: SaveExtractedValue,
    ) -> ExtractionFuture<TypedCell> {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn time_tracking_history(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: u32,
    ) -> BoardFuture<TrackedHistory> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn change_time_session(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: ChangeTimeSession,
    ) -> BoardFuture<TimeSessionOutcome> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn mirror_choices(&self, _: Uuid, _: Uuid) -> BoardFuture<Vec<MirrorBoardChoice>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn connection_preview(&self, _: Uuid, _: Uuid) -> BoardFuture<ConnectionPreview> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn connection_boards(&self, _: Uuid, _: String, _: u32) -> BoardFuture<ConnectionBoardPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn connection_items(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: String,
        _: u32,
    ) -> BoardFuture<ConnectionItemPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn connection_cell(&self, _: Uuid, _: Uuid, _: Uuid) -> BoardFuture<ConnectionCell> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_connections(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: SaveBoardConnections,
    ) -> BoardFuture<ConnectionCell> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn captured_item_activity(
        &self,
        _: Uuid,
        _: Uuid,
        _: u32,
        _: String,
    ) -> BoardFuture<boardcraft_client::CapturedActivityPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn post_seen(
        &self,
        _: boardcraft_client::PostSeenRequest,
    ) -> BoardFuture<boardcraft_client::PostSeenPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_conversation(
        &self,
        _: Uuid,
        _: Uuid,
        _: u32,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_conversation_replies(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: u32,
    ) -> BoardFuture<boardcraft_client::ConversationReplies> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_scheduled_updates(
        &self,
        _: Uuid,
        _: Uuid,
        _: u32,
    ) -> BoardFuture<boardcraft_client::ScheduledPostPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn cancel_scheduled_post(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: u32,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn retry_scheduled_post(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: u32,
        _: String,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn publish_scheduled_post(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: u32,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn edit_scheduled_post(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: u32,
        _: String,
        _: String,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn schedule_post(
        &self,
        _: Uuid,
        _: Uuid,
        _: boardcraft_client::SchedulePostInput,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn schedule_post_with_progress(
        &self,
        board: Uuid,
        item: Uuid,
        input: boardcraft_client::SchedulePostInput,
        _progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> BoardFuture<boardcraft_client::ScheduledPost> {
        self.schedule_post(board, item, input)
    }
    fn item_update_email(&self, _: Uuid, _: Uuid) -> BoardFuture<String> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_linked_update(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
    ) -> BoardFuture<boardcraft_client::LinkedUpdate> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_post(
        &self,
        _: Uuid,
        _: Uuid,
        _: boardcraft_client::SavePost,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_post_with_progress(
        &self,
        board: Uuid,
        item: Uuid,
        input: boardcraft_client::SavePost,
        _progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        self.save_post(board, item, input)
    }
    fn change_post(
        &self,
        _: Uuid,
        _: Uuid,
        _: boardcraft_client::ChangePost,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_item_files(&self, _: Uuid, _: Uuid, _: u32) -> BoardFuture<FilePage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn upload_item_file(&self, _: Uuid, _: Uuid, _: UploadItemFile) -> BoardFuture<FileEntry> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_item_file(&self, _: Uuid, _: Uuid, _: Uuid) -> BoardFuture<Vec<u8>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn remove_item_file(&self, _: Uuid, _: Uuid, _: Uuid, _: i64) -> BoardFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn submit_board_form(
        &self,
        _: Uuid,
        _: Uuid,
        _: boardcraft_client::SubmitBoardForm,
        _: Vec<boardcraft_client::BoardFormUpload>,
    ) -> FormSubmitFuture {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn save_board_form(&self, _: Uuid, _: SaveVisualView) -> FormSaveFuture {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn read_files(&self, _: Uuid, _: Uuid, _: Uuid, _: u32) -> BoardFuture<FilePage> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn upload_file(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: UploadColumnFile,
    ) -> BoardFuture<FileEntry> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn remove_file(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: RemoveColumnFile,
    ) -> BoardFuture<()> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_file(&self, _: Uuid, _: Uuid, _: Uuid, _: Uuid) -> BoardFuture<Vec<u8>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn export_board_file(&self, _: Uuid, _: bool) -> SelectionExportFuture {
        Box::pin(async { Err("The board could not be exported. Reload and retry.".into()) })
    }
    fn export_selection(&self, _: Uuid, _: Vec<Uuid>) -> SelectionExportFuture {
        Box::pin(async {
            Err(boardcraft_client::SelectionExportError::from(EditError::Transport).into_message())
        })
    }
    fn stored_cell_drafts(&self, _: Uuid, _: Uuid) -> BoardFuture<Vec<StoredCellDraft>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn read_columns(&self, _: Uuid) -> BoardFuture<ColumnTable> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn create_column(&self, _: Uuid, _: CreateColumn) -> ColumnSaveFuture {
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn reorder_columns(&self, _: Uuid, _: ReorderColumns) -> BoardFuture<ColumnTable> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn set_column_state(&self, _: Uuid, _: Uuid, _: SetColumnState) -> BoardFuture<ColumnTable> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_dropdown_options(
        &self,
        _: Uuid,
        _: Uuid,
        _: SaveDropdownOptions,
    ) -> BoardFuture<ColumnTable> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn run_button(&self, _: Uuid, _: Uuid, _: Uuid, _: Uuid) -> BoardFuture<ButtonOutcome> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn list_users(&self, _: String) -> BoardFuture<Vec<DirectoryUser>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn list_tags(&self, _: Uuid, _: String) -> BoardFuture<Vec<String>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_cell(&self, _: Uuid, _: Uuid, _: Uuid, _: CellEdit) -> BoardFuture<TypedCell> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn table(&self, board: Uuid) -> BoardFuture<MainTableRead>;
    fn table_structure(&self, board: Uuid, search: &str) -> BoardFuture<MainTableRead> {
        if search.is_empty() {
            self.table(board)
        } else {
            Box::pin(async { Err(EditError::Transport) })
        }
    }
    fn table_structure_with_filters(
        &self,
        board: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<MainTableRead> {
        if *filters == ViewFilters::default() {
            self.table_structure(board, search)
        } else {
            Box::pin(async { Err(EditError::Transport) })
        }
    }
    fn column_structure(&self, _: Uuid) -> BoardFuture<Option<ColumnTable>> {
        Box::pin(async { Ok(None) })
    }
    fn selection_columns(&self, board: Uuid) -> BoardFuture<Option<ColumnTable>> {
        self.column_structure(board)
    }
    fn table_window(&self, _: Uuid, _: usize, _: usize, _: &str) -> BoardFuture<TableWindow> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn table_window_with_filters(
        &self,
        board: Uuid,
        offset: usize,
        limit: usize,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<TableWindow> {
        if *filters == ViewFilters::default() {
            self.table_window(board, offset, limit, search)
        } else {
            Box::pin(async { Err(EditError::Transport) })
        }
    }
    fn projected_table_item(
        &self,
        _: Uuid,
        _: Uuid,
        _: &str,
        _: &ViewFilters,
    ) -> BoardFuture<TableWindow> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn group_selection(&self, _: Uuid, _: &str, _: &str) -> BoardFuture<GroupSelection> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn range_selection(&self, _: Uuid, _: Uuid, _: Uuid, _: &str) -> BoardFuture<RangeSelection> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn table_item(&self, board: Uuid, item: Uuid) -> BoardFuture<SavedItem> {
        self.name_for_retry(board, item)
    }
    fn command(&self, board: Uuid, command: TableCommand) -> BoardFuture<()>;
    fn recovery(&self, board: Uuid, request: RecoveryRequest) -> BoardFuture<ArchiveRead>;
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
    ) -> BoardFuture<SavedStatusLabel>;
    /// The account template copied into a new Status column. Transports that do
    /// not serve settings leave the form's built-in default labels in place.
    fn read_status_defaults(&self) -> BoardFuture<StatusDefaults> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_status_defaults(&self, _: SaveStatusDefaults) -> BoardFuture<StatusDefaults> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_view_catalog(&self, _: Uuid) -> BoardFuture<ViewCatalog> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_board_view(&self, _: Uuid, _: SaveBoardView) -> BoardFuture<SavedView> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn duplicate_board_view(&self, _: Uuid, _: Uuid, _: DuplicateView) -> BoardFuture<SavedView> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn delete_board_view(&self, _: Uuid, _: Uuid, _: DeleteView) -> BoardFuture<bool> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn select_board_view(&self, _: Uuid, _: Uuid) -> BoardFuture<ViewCatalog> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn reorder_board_views(&self, _: Uuid, _: ReorderViews) -> BoardFuture<ViewCatalog> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_table_structure(&self, _: Uuid, _: TableViewQuery) -> BoardFuture<MainTableRead> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_table_window(
        &self,
        _: Uuid,
        _: TableViewQuery,
        _: usize,
        _: usize,
    ) -> BoardFuture<TableWindow> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_projected_table_item(
        &self,
        _: Uuid,
        _: TableViewQuery,
        _: Uuid,
    ) -> BoardFuture<TableWindow> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_table_group_selection(
        &self,
        _: Uuid,
        _: TableViewQuery,
        _: String,
    ) -> BoardFuture<GroupSelection> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_table_range_selection(
        &self,
        _: Uuid,
        _: TableViewQuery,
        _: Uuid,
        _: Uuid,
    ) -> BoardFuture<RangeSelection> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_view_facets(&self, _: Uuid, _: ViewFacetsQuery) -> BoardFuture<ViewFacets> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_view_principals(&self, _: Uuid, _: Vec<String>) -> BoardFuture<Vec<ViewPrincipal>> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn map_report(&self, _: Uuid, _: Uuid, _: MapQuery) -> BoardFuture<MapReport> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_map_view(&self, _: Uuid, _: SaveMapView) -> BoardFuture<SavedView> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_visual_report(&self, _: Uuid, _: Uuid, _: VisualQuery) -> BoardFuture<VisualReport> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_chart_report(&self, _: Uuid, _: Uuid, _: VisualQuery) -> BoardFuture<ChartReport> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn save_visual_view(&self, _: Uuid, _: SaveVisualView) -> BoardFuture<SavedView> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn create_kanban_item(&self, _: Uuid, _: Uuid, _: CreateKanbanItem) -> BoardFuture<SavedItem> {
        Box::pin(async { Err(EditError::Transport) })
    }
    fn read_label_draft(&self, key: String) -> BoardFuture<Option<String>>;
    fn update_label_draft(
        &self,
        key: String,
        expected: Option<String>,
        wanted: Option<String>,
    ) -> BoardFuture<bool>;
}

type FileDropEvents = dyn Fn(FileDropCallback) -> Option<Box<dyn std::any::Any>>;

#[derive(Clone)]
pub struct Session {
    transport: Rc<dyn BoardTransport>,
    edits: Rc<RefCell<HashMap<Uuid, BoardEdits>>>,
    user_presentation: Rc<RefCell<Option<(Uuid, UserPresentation)>>>,
    local_clock: Option<Rc<LocalClock>>,
    date_field_order: Option<Rc<dyn Fn() -> Option<DateFieldOrder>>>,
    local_offset: Option<Rc<LocalOffset>>,
    local_offset_at: Option<Rc<LocalOffsetAt>>,
    platform_appearance: Option<Rc<PlatformAppearance>>,
    screen_color_picker: Option<Rc<ScreenColorPicker>>,
    external_url_opener: Option<Rc<ExternalUrlOpener>>,
    external_url_launcher: Option<Rc<ExternalUrlLauncher>>,
    file_picker: Option<Rc<FilePicker>>,
    file_saver: Option<Rc<FileSaver>>,
    file_opener: Option<Rc<FileOpener>>,
    virtual_keyboard_request: Option<Rc<dyn Fn()>>,
    text_clipboard_writer: Option<Rc<TextClipboardWriter>>,
    async_text_clipboard_writer: Option<Rc<AsyncTextClipboardWriter>>,
    rich_clipboard_reader: Option<Rc<RichClipboardReader>>,
    rich_paste_events: Option<Rc<RichPasteEvents>>,
    file_drop_events: Option<Rc<FileDropEvents>>,
    rich_clipboard_writer: Option<Rc<RichClipboardWriter>>,
    rich_copy_events: Option<Rc<RichCopyEvents>>,
    image_decoder: Option<Rc<ImageDecoder>>,
    audio_out: Option<Rc<dyn crate::media::AudioOut>>,
}

type LocalClock = dyn Fn() -> Option<(u8, u8, UserTimeFormat)>;

/// The field order reported by the host's native short-date control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateFieldOrder {
    #[default]
    MonthDayYear,
    DayMonthYear,
    YearMonthDay,
}

/// Minutes east of UTC for the device's current zone.
type LocalOffset = dyn Fn() -> Option<i32>;
type LocalOffsetAt = dyn Fn(i64) -> Option<i32>;
/// The platform's current appearance: `Some(true)` is light, `Some(false)` is
/// dark, and `None` means the shell could not read it.
type PlatformAppearance = dyn Fn() -> Option<bool>;
type ScreenColorPicker = dyn Fn() -> LocalBoxFuture<'static, Option<String>>;
type ExternalUrlOpener = dyn Fn(&str, ExternalUrlTarget);
type ExternalUrlLauncher = dyn Fn(String) -> LocalBoxFuture<'static, Result<bool, ()>>;
type FilePicker = dyn Fn(FilePickOptions, &mut gpui_kit::App) -> FilePickFuture;
type FileSaver = dyn Fn(&mut gpui_kit::App, FileDownload) -> FileSaveFuture;
type FileOpener = dyn Fn(FileDownload) -> FileOpenFuture;
type TextClipboardWriter = dyn Fn(&str) -> bool;
type AsyncTextClipboardWriter = dyn Fn(String) -> LocalBoxFuture<'static, bool>;
type RichClipboardReader = dyn Fn() -> Option<ClipboardPaste>;
type RichPasteEvents = dyn Fn(RichPasteCallback) -> Option<Box<dyn std::any::Any>>;
type RichClipboardWriter = dyn Fn(&ClipboardPaste) -> bool;
type RichCopyEvents = dyn Fn(RichCopyCallback) -> Option<Box<dyn std::any::Any>>;
type ImageDecoder = dyn Fn(String, Vec<u8>) -> ImageDecodeFuture;

/// The browser context requested by the shared external-resource control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalUrlTarget {
    NewWindow,
    CurrentContext,
}
type EditBarrier = Shared<LocalBoxFuture<'static, ()>>;
#[derive(Default)]
struct BoardEdits {
    tails: HashMap<Uuid, EditBarrier>,
    active: Vec<EditBarrier>,
    in_flight: usize,
    waiting: Vec<Waker>,
}
type EditState = Weak<RefCell<HashMap<Uuid, BoardEdits>>>;

struct ItemWritePermit {
    state: EditState,
    board: Uuid,
}
impl Drop for ItemWritePermit {
    fn drop(&mut self) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        let waiting = {
            let mut state = state.borrow_mut();
            let edits = state.get_mut(&self.board).expect("admitted board edit");
            edits.in_flight -= 1;
            std::mem::take(&mut edits.waiting)
        };
        for waiter in waiting {
            waiter.wake();
        }
    }
}
struct CancelWaitingEdit(Rc<Cell<bool>>);
impl Drop for CancelWaitingEdit {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

async fn admit_item_write(state: EditState, board: Uuid) -> Result<ItemWritePermit, EditError> {
    poll_fn(move |cx| {
        let Some(shared) = state.upgrade() else {
            return Poll::Ready(Err(EditError::Transport));
        };
        let active = shared
            .borrow()
            .get(&board)
            .expect("registered board edit")
            .active
            .clone();
        // Keep an already submitted write alive when its view stops awaiting it.
        // Its actual completion releases the slot before another item is admitted.
        for mut request in active {
            let _ = Pin::new(&mut request).poll(cx);
        }
        let mut shared = shared.borrow_mut();
        let edits = shared.get_mut(&board).expect("registered board edit");
        edits.active.retain(|request| request.peek().is_none());
        if edits.in_flight < 4 {
            edits.in_flight += 1;
            Poll::Ready(Ok(ItemWritePermit {
                state: state.clone(),
                board,
            }))
        } else {
            if !edits
                .waiting
                .iter()
                .any(|waiter| waiter.will_wake(cx.waker()))
            {
                edits.waiting.push(cx.waker().clone());
            }
            Poll::Pending
        }
    })
    .await
}

#[expect(
    clippy::result_unit_err,
    reason = "Draft-store adapters report an opaque storage failure; callers retain their draft"
)]
impl Session {
    pub(crate) fn post_seen(
        &self,
        input: boardcraft_client::PostSeenRequest,
    ) -> BoardFuture<boardcraft_client::PostSeenPage> {
        self.transport.post_seen(input)
    }
    pub fn map_report(&self, board: Uuid, view: Uuid, query: MapQuery) -> BoardFuture<MapReport> {
        self.transport.map_report(board, view, query)
    }
    pub fn save_map_view(&self, board: Uuid, input: SaveMapView) -> BoardFuture<SavedView> {
        self.transport.save_map_view(board, input)
    }
    pub(crate) fn web_origin(&self) -> String {
        self.transport.web_origin()
    }
    pub(crate) fn workspace_chat_link(&self, id: Uuid) -> String {
        format!("{}/web/chats/workspaces/{id}", self.transport.web_origin())
    }
    pub(crate) fn view_link(&self, board: Uuid, view: Option<Uuid>) -> String {
        format!(
            "{}{}",
            self.transport.web_origin(),
            crate::workspace::BoardDestination::view(board, view).web_path()
        )
    }
    pub(crate) fn item_link(&self, board: Uuid, view: Option<Uuid>, item: Uuid) -> String {
        format!("{}/pulses/{item}", self.view_link(board, view))
    }
    pub fn read_visual_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: VisualQuery,
    ) -> BoardFuture<VisualReport> {
        self.transport.read_visual_report(board, view, query)
    }
    pub fn read_chart_report(
        &self,
        board: Uuid,
        view: Uuid,
        query: VisualQuery,
    ) -> BoardFuture<ChartReport> {
        self.transport.read_chart_report(board, view, query)
    }
    pub fn submit_board_form(
        &self,
        board: Uuid,
        view: Uuid,
        input: boardcraft_client::SubmitBoardForm,
        uploads: Vec<boardcraft_client::BoardFormUpload>,
    ) -> FormSubmitFuture {
        self.transport
            .submit_board_form(board, view, input, uploads)
    }
    pub fn save_board_form(&self, board: Uuid, input: SaveVisualView) -> FormSaveFuture {
        self.transport.save_board_form(board, input)
    }
    pub fn save_visual_view(&self, board: Uuid, input: SaveVisualView) -> BoardFuture<SavedView> {
        self.transport.save_visual_view(board, input)
    }
    pub fn create_kanban_item(
        &self,
        board: Uuid,
        view: Uuid,
        input: CreateKanbanItem,
    ) -> BoardFuture<SavedItem> {
        self.transport.create_kanban_item(board, view, input)
    }

    pub fn status_defaults(&self) -> BoardFuture<StatusDefaults> {
        self.transport.read_status_defaults()
    }
    pub fn save_status_defaults(&self, input: SaveStatusDefaults) -> BoardFuture<StatusDefaults> {
        self.transport.save_status_defaults(input)
    }
    pub fn monday_account_details(
        &self,
        run_id: String,
        team: bool,
        search: String,
        offset: i32,
    ) -> ItemImportFuture<boardcraft_client::AccountImportDetails> {
        self.transport
            .monday_account_details(run_id, team, search, offset)
    }
    pub fn monday_account_file(&self, run_id: String, path: String) -> ItemImportFuture<String> {
        self.transport.monday_account_file(run_id, path)
    }
    #[cfg(windows)]
    pub fn save_account_entry(
        &self,
        cx: &mut gpui_kit::App,
        run_id: String,
        path: String,
        name: String,
    ) -> ItemImportFuture<bool> {
        self.transport.save_account_entry(cx, run_id, path, name)
    }
    pub fn monday_account_catalog(
        &self,
    ) -> ItemImportFuture<boardcraft_client::AccountImportCatalog> {
        self.transport.monday_account_catalog()
    }
    pub fn upload_monday_account_chunk(
        &self,
        upload_id: Uuid,
        file_name: String,
        offset: u64,
        total: u64,
        bytes: Vec<u8>,
        cancel: bool,
    ) -> ItemImportFuture<String> {
        self.transport
            .upload_monday_account_chunk(upload_id, file_name, offset, total, bytes, cancel)
    }
    pub fn monday_account_progress(
        &self,
        cancel: bool,
        paused: Option<bool>,
    ) -> ItemImportFuture<String> {
        self.transport.monday_account_progress(cancel, paused)
    }
    pub fn import_monday_account(
        &self,
        file_name: String,
        subdomain: String,
        skip_existing: bool,
    ) -> ItemImportFuture<String> {
        self.transport
            .import_monday_account(file_name, subdomain, skip_existing)
    }
    pub fn upload_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        name: String,
        bytes: Vec<u8>,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.transport.upload_item_import(board, id, name, bytes)
    }
    pub fn read_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        header_row: u32,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.transport.read_item_import(board, id, header_row)
    }
    pub fn read_item_import_sheet(
        &self,
        board: Uuid,
        id: Uuid,
        header_row: u32,
        sheet: Option<String>,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.transport
            .read_item_import_sheet(board, id, header_row, sheet)
    }
    pub fn recent_item_imports(&self, board: Uuid) -> ItemImportFuture<Vec<ItemImportRecord>> {
        self.transport.recent_item_imports(board)
    }
    pub fn validate_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
        config: ItemImportConfig,
        new_board_name: Option<String>,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.transport
            .validate_item_import(board, id, expected_revision, config, new_board_name)
    }
    pub fn apply_item_import(
        &self,
        board: Uuid,
        id: Uuid,
        expected_revision: i64,
    ) -> ItemImportFuture<ItemImportRecord> {
        self.write_item(board, id, move |transport| {
            transport.apply_item_import(board, id, expected_revision)
        })
    }

    pub fn extraction_availability(&self) -> BoardFuture<ExtractionAvailability> {
        self.transport.extraction_availability()
    }

    pub fn run_column_extraction(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: ExtractionRequest,
    ) -> ExtractionFuture<ExtractionResult> {
        self.transport
            .run_column_extraction(board, item, column, input)
    }

    pub fn save_extracted_value(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: SaveExtractedValue,
    ) -> ExtractionFuture<TypedCell> {
        self.write_item(board, item, move |transport| {
            transport.save_extracted_value(board, item, column, input)
        })
    }
    pub fn time_tracking_history(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        offset: u32,
    ) -> BoardFuture<TrackedHistory> {
        self.transport
            .time_tracking_history(board, item, column, offset)
    }

    pub fn change_time_session(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: ChangeTimeSession,
    ) -> BoardFuture<TimeSessionOutcome> {
        self.transport
            .change_time_session(board, item, column, input)
    }

    pub fn mirror_choices(
        &self,
        board: Uuid,
        connection_column: Uuid,
    ) -> BoardFuture<Vec<MirrorBoardChoice>> {
        self.transport.mirror_choices(board, connection_column)
    }
    pub fn connection_preview(&self, board: Uuid, item: Uuid) -> BoardFuture<ConnectionPreview> {
        let session = self.clone();
        let request = self.transport.connection_preview(board, item);
        Box::pin(async move {
            let preview = request.await?;
            session.accept_user_presentation(
                preview.columns.actor_id,
                preview.columns.user_presentation.clone(),
            );
            Ok(preview)
        })
    }
    pub fn connection_boards(
        &self,
        board: Uuid,
        search: String,
        offset: u32,
    ) -> BoardFuture<ConnectionBoardPage> {
        self.transport.connection_boards(board, search, offset)
    }
    pub fn connection_items(
        &self,
        board: Uuid,
        column: Uuid,
        target_board: Uuid,
        search: String,
        offset: u32,
    ) -> BoardFuture<ConnectionItemPage> {
        self.transport
            .connection_items(board, column, target_board, search, offset)
    }
    pub fn connection_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
    ) -> BoardFuture<ConnectionCell> {
        self.transport.connection_cell(board, column, item)
    }
    pub fn save_connections(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        input: SaveBoardConnections,
    ) -> BoardFuture<ConnectionCell> {
        self.write_item(board, item, move |transport| {
            transport.save_connections(board, column, item, input)
        })
    }
    pub fn new(transport: Rc<dyn BoardTransport>) -> Self {
        Self {
            transport,
            edits: Rc::new(RefCell::new(HashMap::new())),
            user_presentation: Rc::new(RefCell::new(None)),
            local_clock: None,
            date_field_order: None,
            local_offset: None,
            local_offset_at: None,
            platform_appearance: None,
            screen_color_picker: None,
            external_url_opener: None,
            external_url_launcher: None,
            file_picker: None,
            file_saver: None,
            file_opener: None,
            virtual_keyboard_request: None,
            text_clipboard_writer: None,
            async_text_clipboard_writer: None,
            rich_clipboard_reader: None,
            rich_paste_events: None,
            file_drop_events: None,
            rich_clipboard_writer: None,
            rich_copy_events: None,
            image_decoder: None,
            audio_out: None,
        }
    }

    /// Supplies fresh device time and its input clock format to the shared UI.
    /// Shells read the clock; the shared chooser owns its tentative value.
    pub fn with_local_clock(
        mut self,
        read: impl Fn() -> Option<(u8, u8, UserTimeFormat)> + 'static,
    ) -> Self {
        self.local_clock = Some(Rc::new(read));
        self
    }

    /// Supplies the OS/browser short-date field order. The shared date field
    /// owns its segments and value; the shell reports only locale information.
    pub fn with_date_field_order(
        mut self,
        read: impl Fn() -> Option<DateFieldOrder> + 'static,
    ) -> Self {
        self.date_field_order = Some(Rc::new(read));
        self
    }

    pub(crate) fn date_field_order(&self) -> DateFieldOrder {
        self.date_field_order
            .as_ref()
            .and_then(|read| read())
            .unwrap_or_default()
    }

    /// Supplies the device zone's offset from UTC so date sections render in
    /// the person's zone. Boardcraft has no server-side zone preference, so
    /// the shell reports the device's current offset.
    pub fn with_local_offset(mut self, read: impl Fn() -> Option<i32> + 'static) -> Self {
        self.local_offset = Some(Rc::new(read));
        self
    }

    /// Supplies the device offset for an instant expressed in Unix milliseconds.
    pub fn with_local_offset_at(mut self, read: impl Fn(i64) -> Option<i32> + 'static) -> Self {
        self.local_offset_at = Some(Rc::new(read));
        self
    }

    pub(crate) fn utc_offset_minutes(&self) -> Option<i32> {
        (self.local_offset.as_ref()?)().filter(|minutes| (-14 * 60..=14 * 60).contains(minutes))
    }

    pub(crate) fn utc_offset_minutes_at(&self, instant_ms: i64) -> Option<i32> {
        self.local_offset_at
            .as_ref()
            .and_then(|read| read(instant_ms))
            .filter(|minutes| (-14 * 60..=14 * 60).contains(minutes))
            .or_else(|| self.utc_offset_minutes())
    }

    /// Supplies the platform's light/dark setting so the account's `system`
    /// theme choice follows the device instead of a server default. Shells that
    /// cannot read it report nothing, and the server keeps the dark palette.
    pub fn with_platform_appearance(mut self, read: impl Fn() -> Option<bool> + 'static) -> Self {
        self.platform_appearance = Some(Rc::new(read));
        self
    }

    /// `light` or `dark`, the two values the host resolves `system` against.
    /// An unreadable or unreported appearance is dark, the phone's original
    /// default.
    pub(crate) fn platform_appearance(&self) -> &'static str {
        match self.platform_appearance.as_ref().and_then(|read| read()) {
            Some(true) => "light",
            _ => "dark",
        }
    }

    pub fn with_file_picker(
        mut self,
        pick: impl Fn(FilePickOptions, &mut gpui_kit::App) -> FilePickFuture + 'static,
    ) -> Self {
        self.file_picker = Some(Rc::new(pick));
        self
    }
    pub(crate) fn pick_account_zip(&self, cx: &mut gpui_kit::App) -> FilePickFuture {
        self.pick_files(
            FilePickOptions {
                multiple: false,
                accepted_mime_types: &["application/zip"],
            },
            cx,
        )
    }
    pub(crate) fn pick_column_files(&self, cx: &mut gpui_kit::App) -> FilePickFuture {
        self.pick_files(
            FilePickOptions {
                multiple: true,
                accepted_mime_types: &[],
            },
            cx,
        )
    }
    pub(crate) fn pick_item_file(&self, cx: &mut gpui_kit::App) -> FilePickFuture {
        self.pick_files(
            FilePickOptions {
                multiple: false,
                accepted_mime_types: &[],
            },
            cx,
        )
    }
    pub(crate) fn pick_team_avatar(&self, cx: &mut gpui_kit::App) -> FilePickFuture {
        self.pick_files(
            FilePickOptions {
                multiple: false,
                accepted_mime_types: &["image/png", "image/jpeg", "image/webp"],
            },
            cx,
        )
    }
    pub(crate) fn pick_signature_file(&self, cx: &mut gpui_kit::App) -> FilePickFuture {
        self.pick_files(
            FilePickOptions {
                multiple: false,
                accepted_mime_types: &["image/png", "image/jpeg"],
            },
            cx,
        )
    }
    fn pick_files(&self, options: FilePickOptions, cx: &mut gpui_kit::App) -> FilePickFuture {
        match &self.file_picker {
            Some(pick) => pick(options, cx),
            None => Box::pin(async { Err("File selection is unavailable on this device.".into()) }),
        }
    }

    /// Supplies the shell's save-path adapter for one accepted file download.
    pub fn with_file_saver(
        mut self,
        save: impl Fn(&mut gpui_kit::App, FileDownload) -> FileSaveFuture + 'static,
    ) -> Self {
        self.file_saver = Some(Rc::new(save));
        self
    }

    /// Supplies the OS's external-file chooser. The shared preview owns the
    /// command and retains the returned cache lease for its lifetime.
    pub fn with_file_opener(
        mut self,
        open: impl Fn(FileDownload) -> FileOpenFuture + 'static,
    ) -> Self {
        self.file_opener = Some(Rc::new(open));
        self
    }

    pub(crate) fn has_file_opener(&self) -> bool {
        self.file_opener.is_some()
    }

    pub(crate) fn open_file(&self, download: FileDownload) -> FileOpenFuture {
        match &self.file_opener {
            Some(open) => open(download),
            None => Box::pin(async { Err("Opening files is unavailable on this device.".into()) }),
        }
    }
    pub fn export_board_file(&self, board: Uuid, excel: bool) -> SelectionExportFuture {
        self.transport.export_board_file(board, excel)
    }

    pub(crate) fn export_selection(&self, board: Uuid, ids: Vec<Uuid>) -> SelectionExportFuture {
        self.transport.export_selection(board, ids)
    }

    pub(crate) fn selection_columns(&self, board: Uuid) -> BoardFuture<Option<ColumnTable>> {
        self.transport.selection_columns(board)
    }

    pub(crate) fn save_download(
        &self,
        cx: &mut gpui_kit::App,
        download: FileDownload,
    ) -> FileSaveFuture {
        match &self.file_saver {
            Some(save) => save(cx, download),
            None => Box::pin(async { Err("Saving is unavailable on this device.".into()) }),
        }
    }

    /// Supplies an OS keyboard request for a real gesture on an existing input.
    pub fn with_virtual_keyboard_request(mut self, request: impl Fn() + 'static) -> Self {
        self.virtual_keyboard_request = Some(Rc::new(request));
        self
    }

    pub(crate) fn request_virtual_keyboard(&self, window: &gpui_kit::Window) {
        if let Some(request) = &self.virtual_keyboard_request {
            request();
        } else {
            window.request_virtual_keyboard();
        }
    }

    /// Supplies the system text clipboard where GPUI only keeps a local copy.
    pub fn with_text_clipboard_writer(mut self, write: impl Fn(&str) -> bool + 'static) -> Self {
        self.text_clipboard_writer = Some(Rc::new(write));
        self
    }

    pub fn with_async_text_clipboard_writer(
        mut self,
        write: impl Fn(String) -> LocalBoxFuture<'static, bool> + 'static,
    ) -> Self {
        self.async_text_clipboard_writer = Some(Rc::new(write));
        self
    }

    pub(crate) fn copy_text_to_clipboard(
        &self,
        text: String,
        cx: &mut gpui_kit::App,
    ) -> LocalBoxFuture<'static, bool> {
        match &self.async_text_clipboard_writer {
            Some(write) => write(text),
            None => {
                let written = self.write_text_to_clipboard(text, cx);
                Box::pin(async move { written })
            }
        }
    }

    pub fn with_rich_clipboard_reader(
        mut self,
        read: impl Fn() -> Option<ClipboardPaste> + 'static,
    ) -> Self {
        self.rich_clipboard_reader = Some(Rc::new(read));
        self
    }

    /// Browser paste events carry HTML and lazy file handles during the actual
    /// user gesture. Dropping the returned guard unregisters the OS listener.
    pub fn with_rich_paste_events(
        mut self,
        subscribe: impl Fn(RichPasteCallback) -> Option<Box<dyn std::any::Any>> + 'static,
    ) -> Self {
        self.rich_paste_events = Some(Rc::new(subscribe));
        self
    }

    pub(crate) fn read_rich_clipboard(&self, _: &BackgroundExecutor) -> Option<ClipboardPaste> {
        self.rich_clipboard_reader.as_ref().and_then(|read| read())
    }

    pub fn with_rich_clipboard_writer(
        mut self,
        write: impl Fn(&ClipboardPaste) -> bool + 'static,
    ) -> Self {
        self.rich_clipboard_writer = Some(Rc::new(write));
        self
    }

    /// Actual browser copy/cut events provide synchronous clipboard writes.
    /// The guard unregisters them when the shared editor is dropped.
    pub fn with_rich_copy_events(
        mut self,
        subscribe: impl Fn(RichCopyCallback) -> Option<Box<dyn std::any::Any>> + 'static,
    ) -> Self {
        self.rich_copy_events = Some(Rc::new(subscribe));
        self
    }

    pub(crate) fn subscribe_rich_copy(
        &self,
        callback: RichCopyCallback,
    ) -> Option<Box<dyn std::any::Any>> {
        self.rich_copy_events
            .as_ref()
            .and_then(|subscribe| subscribe(callback))
    }

    pub(crate) fn write_rich_clipboard(
        &self,
        content: &ClipboardPaste,
        cx: &mut gpui_kit::App,
    ) -> bool {
        if let Some(write) = &self.rich_clipboard_writer {
            return write(content);
        }
        if content.html.is_some() {
            return false;
        }
        self.write_text_to_clipboard(content.text.clone(), cx)
    }

    pub(crate) async fn item_update_email(
        &self,
        board: Uuid,
        item: Uuid,
    ) -> Result<String, EditError> {
        self.transport.item_update_email(board, item).await
    }

    pub(crate) fn subscribe_rich_paste(
        &self,
        callback: RichPasteCallback,
    ) -> Option<Box<dyn std::any::Any>> {
        self.rich_paste_events
            .as_ref()
            .and_then(|subscribe| subscribe(callback))
    }

    pub fn with_file_drop_events(
        mut self,
        subscribe: impl Fn(FileDropCallback) -> Option<Box<dyn std::any::Any>> + 'static,
    ) -> Self {
        self.file_drop_events = Some(Rc::new(subscribe));
        self
    }

    pub(crate) fn subscribe_file_drop(
        &self,
        callback: FileDropCallback,
    ) -> Option<Box<dyn std::any::Any>> {
        self.file_drop_events
            .as_ref()
            .and_then(|subscribe| subscribe(callback))
    }

    pub(crate) fn write_text_to_clipboard(&self, text: String, cx: &mut gpui_kit::App) -> bool {
        if let Some(write) = &self.text_clipboard_writer {
            return write(&text);
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    /// Supplies the shell's still-image decoder. The browser registers the
    /// platform image decoder; requesting one without a shell decoder is
    /// `None` so the shared preview can choose its own native decoder.
    pub fn with_image_decoder(
        mut self,
        decode: impl Fn(String, Vec<u8>) -> ImageDecodeFuture + 'static,
    ) -> Self {
        self.image_decoder = Some(Rc::new(decode));
        self
    }
    pub(crate) fn decode_image(
        &self,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Option<ImageDecodeFuture> {
        self.image_decoder
            .as_ref()
            .map(|decode| decode(content_type.to_owned(), bytes))
    }

    /// Supplies the shell's audio output adapter. The shared transport owns
    /// decoding, play/pause, seeking and volume; the shell only opens a device.
    pub fn with_audio_out(mut self, out: Rc<dyn crate::media::AudioOut>) -> Self {
        self.audio_out = Some(out);
        self
    }
    pub(crate) fn audio_out(&self) -> Option<Rc<dyn crate::media::AudioOut>> {
        self.audio_out.clone()
    }

    pub(crate) fn has_local_clock(&self) -> bool {
        self.local_clock.is_some()
    }

    pub(crate) fn local_clock(&self) -> Option<(u8, u8, UserTimeFormat)> {
        self.local_clock.as_ref()?().filter(|(hour, minute, _)| *hour < 24 && *minute < 60)
    }

    /// Supplies the shell's screen-color facility to the shared chooser.
    /// The callback starts synchronously to preserve browser user activation;
    /// its future returns the selected hex color, or None on cancellation.
    pub fn with_screen_color_picker(
        mut self,
        pick: impl Fn() -> LocalBoxFuture<'static, Option<String>> + 'static,
    ) -> Self {
        self.screen_color_picker = Some(Rc::new(pick));
        self
    }

    pub(crate) fn has_screen_color_picker(&self) -> bool {
        self.screen_color_picker.is_some()
    }

    /// Supplies browser/OS URL opening while shared controls own the allowed destination.
    pub fn with_external_url_opener(
        mut self,
        open: impl Fn(&str, ExternalUrlTarget) + 'static,
    ) -> Self {
        self.external_url_opener = Some(Rc::new(open));
        self
    }

    /// Supplies the native OS operation after the shared UI confirms opening.
    /// A false result means no application is available; an error means launch failed.
    pub fn with_external_url_launcher(
        mut self,
        launch: impl Fn(String) -> LocalBoxFuture<'static, Result<bool, ()>> + 'static,
    ) -> Self {
        self.external_url_launcher = Some(Rc::new(launch));
        self
    }

    pub(crate) fn has_external_url_opener(&self) -> bool {
        self.external_url_opener.is_some()
    }

    pub(crate) fn has_external_url_launcher(&self) -> bool {
        self.external_url_launcher.is_some()
    }

    pub(crate) fn launch_external_url(
        &self,
        url: String,
    ) -> LocalBoxFuture<'static, Result<bool, ()>> {
        match &self.external_url_launcher {
            Some(launch) => launch(url),
            None => async { Ok(false) }.boxed_local(),
        }
    }

    pub(crate) fn open_external_url(
        &self,
        url: &str,
        target: ExternalUrlTarget,
        cx: &mut gpui_kit::App,
    ) {
        if let Some(open) = &self.external_url_opener {
            open(url, target);
        } else if target != ExternalUrlTarget::CurrentContext || !url.starts_with("mailto:") {
            cx.open_url(url);
        }
        // The external URL opener handles mail links, including the encoded
        // address and '@'.
    }

    pub(crate) fn pick_screen_color(&self) -> Option<LocalBoxFuture<'static, Option<String>>> {
        let selected = self.screen_color_picker.as_ref()?();
        Some(
            async move {
                let value = CellValue::ColorPicker(selected.await);
                value.color_hex().map(str::to_owned)
            }
            .boxed_local(),
        )
    }

    /// A personal revision belongs to one actor, independently of board/item revisions.
    pub(crate) fn accept_user_presentation(&self, actor: Uuid, snapshot: UserPresentation) {
        if actor.is_nil() || !(0..=i64::from(i32::MAX)).contains(&snapshot.revision) {
            return;
        }
        let mut accepted = self.user_presentation.borrow_mut();
        if accepted
            .as_ref()
            .is_none_or(|(owner, current)| *owner != actor || snapshot.revision >= current.revision)
        {
            *accepted = Some((actor, snapshot));
        }
    }

    pub(crate) fn user_presentation(&self) -> UserPresentation {
        self.user_presentation
            .borrow()
            .as_ref()
            .map_or_else(UserPresentation::default, |(_, value)| value.clone())
    }

    /// Scalar user intent stays ordered per item, with four items in flight per board.
    fn write_item<T: Clone + 'static, E: From<EditError> + Clone + 'static>(
        &self,
        board: Uuid,
        item: Uuid,
        call: impl FnOnce(Rc<dyn BoardTransport>) -> LocalBoxFuture<'static, Result<T, E>> + 'static,
    ) -> LocalBoxFuture<'static, Result<T, E>> {
        let previous = self
            .edits
            .borrow_mut()
            .entry(board)
            .or_default()
            .tails
            .get(&item)
            .cloned();
        let state = Rc::downgrade(&self.edits);
        let transport = self.transport.clone();
        let canceled = Rc::new(Cell::new(false));
        let cancellation = CancelWaitingEdit(canceled.clone());
        let write = async move {
            // Even a canceled waiting intent keeps its predecessor in this barrier.
            if let Some(previous) = previous {
                previous.await;
            }
            if canceled.get() {
                return Err(EditError::Transport.into());
            }
            let permit = admit_item_write(state.clone(), board).await?;
            if canceled.get() {
                return Err(EditError::Transport.into());
            }
            let request = async move {
                let result = call(transport).await;
                drop(permit);
                result
            }
            .boxed_local()
            .shared();
            let active = request.clone().map(|_| ()).boxed_local().shared();
            let shared = state.upgrade().ok_or(EditError::Transport)?;
            shared
                .borrow_mut()
                .get_mut(&board)
                .expect("registered board edit")
                .active
                .push(active);
            drop(shared);
            request.await
        }
        .boxed_local()
        .shared();
        self.edits
            .borrow_mut()
            .get_mut(&board)
            .expect("registered board edit")
            .tails
            .insert(item, write.clone().map(|_| ()).boxed_local().shared());
        Box::pin(async move {
            let result = write.await;
            drop(cancellation);
            result
        })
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
    pub async fn read_cell_draft(&self, key: String) -> Result<Option<String>, ()> {
        self.read_label_draft(key).await
    }
    pub async fn update_cell_draft(
        &self,
        key: String,
        expected: Option<String>,
        wanted: Option<String>,
    ) -> Result<bool, ()> {
        self.update_label_draft(key, expected, wanted).await
    }
    pub async fn stored_cell_drafts(
        &self,
        actor: Uuid,
        board: Uuid,
    ) -> Result<Vec<StoredCellDraft>, ()> {
        self.transport
            .stored_cell_drafts(actor, board)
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
    fn resolve(
        &self,
        board: Uuid,
        input: boardcraft_client::ResolveAutomationRule,
    ) -> AutomationFuture<AutomationRule> {
        self.transport.resolve(board, input)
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

pub(crate) async fn read_view_catalog(
    binding: &Session,
    board: Uuid,
    _: &BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    binding.transport.read_view_catalog(board).await
}
pub(crate) async fn save_board_view(
    binding: &Session,
    board: Uuid,
    input: &SaveBoardView,
    _: &BackgroundExecutor,
) -> Result<SavedView, EditError> {
    binding
        .transport
        .save_board_view(board, input.clone())
        .await
}
pub(crate) async fn duplicate_board_view(
    binding: &Session,
    board: Uuid,
    view: Uuid,
    input: &DuplicateView,
    _: &BackgroundExecutor,
) -> Result<SavedView, EditError> {
    binding
        .transport
        .duplicate_board_view(board, view, input.clone())
        .await
}
pub(crate) async fn delete_board_view(
    binding: &Session,
    board: Uuid,
    view: Uuid,
    input: &DeleteView,
    _: &BackgroundExecutor,
) -> Result<bool, EditError> {
    binding
        .transport
        .delete_board_view(board, view, input.clone())
        .await
}
pub(crate) async fn select_board_view(
    binding: &Session,
    board: Uuid,
    view: Uuid,
    _: &BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    binding.transport.select_board_view(board, view).await
}
pub(crate) async fn reorder_board_views(
    binding: &Session,
    board: Uuid,
    input: &ReorderViews,
    _: &BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    binding
        .transport
        .reorder_board_views(board, input.clone())
        .await
}
pub(crate) async fn read_table_structure(
    binding: &Session,
    board: Uuid,
    query: &TableViewQuery,
) -> Result<(MainTableRead, Option<ColumnTable>), EditError> {
    let (read, columns) = futures::join!(
        binding.transport.read_table_structure(board, query.clone()),
        binding.transport.column_structure(board)
    );
    let read = read?;
    let columns = columns?;
    if columns
        .as_ref()
        .is_some_and(|columns| columns.board_revision != read.revision())
    {
        return Err(EditError::Conflict);
    }
    if read.is_structure() && columns.is_none() {
        return Err(EditError::PermissionDenied);
    }
    Ok((read, columns))
}
pub(crate) async fn read_table_window(
    binding: &Session,
    board: Uuid,
    query: &TableViewQuery,
    offset: usize,
    limit: usize,
) -> Result<TableWindow, EditError> {
    binding
        .transport
        .read_table_window(board, query.clone(), offset, limit)
        .await
}
pub(crate) async fn read_projected_table_item(
    binding: &Session,
    board: Uuid,
    query: &TableViewQuery,
    item: Uuid,
) -> Result<TableWindow, EditError> {
    binding
        .transport
        .read_projected_table_item(board, query.clone(), item)
        .await
}
pub(crate) async fn read_table_group_selection(
    binding: &Session,
    board: Uuid,
    query: &TableViewQuery,
    group: &str,
) -> Result<GroupSelection, EditError> {
    binding
        .transport
        .read_table_group_selection(board, query.clone(), group.into())
        .await
}
pub(crate) async fn read_table_range_selection(
    binding: &Session,
    board: Uuid,
    query: &TableViewQuery,
    anchor: Uuid,
    target: Uuid,
) -> Result<RangeSelection, EditError> {
    binding
        .transport
        .read_table_range_selection(board, query.clone(), anchor, target)
        .await
}
pub(crate) async fn table(
    binding: &Session,
    board: Uuid,
    _: &BackgroundExecutor,
) -> Result<MainTableRead, EditError> {
    binding.transport.table(board).await
}
pub(crate) async fn table_structure(
    binding: &Session,
    board: Uuid,
    search: &str,
) -> Result<(MainTableRead, Option<ColumnTable>), EditError> {
    table_structure_with_filters(binding, board, search, &ViewFilters::default()).await
}
pub(crate) async fn table_structure_with_filters(
    binding: &Session,
    board: Uuid,
    search: &str,
    filters: &ViewFilters,
) -> Result<(MainTableRead, Option<ColumnTable>), EditError> {
    let (table, columns) = futures::join!(
        binding
            .transport
            .table_structure_with_filters(board, search, filters),
        binding.transport.column_structure(board),
    );
    let table = table?;
    let columns = if table.is_name_only() { None } else { columns? };
    Ok((table, columns))
}
pub(crate) async fn table_window(
    binding: &Session,
    board: Uuid,
    offset: usize,
    limit: usize,
    search: &str,
) -> Result<TableWindow, EditError> {
    table_window_with_filters(
        binding,
        board,
        offset,
        limit,
        search,
        &ViewFilters::default(),
    )
    .await
}
pub(crate) async fn table_window_with_filters(
    binding: &Session,
    board: Uuid,
    offset: usize,
    limit: usize,
    search: &str,
    filters: &ViewFilters,
) -> Result<TableWindow, EditError> {
    binding
        .transport
        .table_window_with_filters(board, offset, limit, search, filters)
        .await
}
pub(crate) async fn projected_table_item(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    search: &str,
    filters: &ViewFilters,
) -> Result<TableWindow, EditError> {
    binding
        .transport
        .projected_table_item(board, item, search, filters)
        .await
}
pub(crate) async fn table_item(
    binding: &Session,
    board: Uuid,
    item: Uuid,
) -> Result<SavedItem, EditError> {
    binding.transport.table_item(board, item).await
}
pub(crate) async fn group_selection(
    binding: &Session,
    board: Uuid,
    group: &str,
    search: &str,
) -> Result<GroupSelection, EditError> {
    binding
        .transport
        .group_selection(board, group, search)
        .await
}
pub(crate) async fn range_selection(
    binding: &Session,
    board: Uuid,
    anchor: Uuid,
    target: Uuid,
    search: &str,
) -> Result<RangeSelection, EditError> {
    binding
        .transport
        .range_selection(board, anchor, target, search)
        .await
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
    request: RecoveryRequest,
    _: &BackgroundExecutor,
) -> Result<ArchiveRead, EditError> {
    binding.transport.recovery(board, request).await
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
    let edit = edit.clone();
    binding
        .write_item(board, item, move |transport| {
            transport.rename(board, item, edit)
        })
        .await
}
pub(crate) async fn read_status(
    binding: &Session,
    board: Uuid,
    _: &BackgroundExecutor,
) -> Result<StatusTable, EditError> {
    binding.transport.read_status(board).await
}
pub(crate) async fn read_columns(
    binding: &Session,
    board: Uuid,
    _: &BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    binding.transport.read_columns(board).await
}
pub(crate) async fn captured_item_activity(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    offset: u32,
    search: String,
) -> Result<boardcraft_client::CapturedActivityPage, EditError> {
    binding
        .transport
        .captured_item_activity(board, item, offset, search)
        .await
}

pub(crate) async fn read_conversation(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    offset: u32,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::ConversationPage, EditError> {
    binding
        .transport
        .read_conversation(board, item, offset)
        .await
}
pub(crate) async fn read_conversation_replies(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    root: Uuid,
    offset: u32,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::ConversationReplies, EditError> {
    binding
        .transport
        .read_conversation_replies(board, item, root, offset)
        .await
}
pub(crate) async fn read_scheduled_updates(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    offset: u32,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::ScheduledPostPage, EditError> {
    binding
        .transport
        .read_scheduled_updates(board, item, offset)
        .await
}
pub(crate) async fn cancel_scheduled_post(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: u32,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::ScheduledPost, EditError> {
    binding
        .transport
        .cancel_scheduled_post(board, item, id, revision)
        .await
}
pub(crate) async fn retry_scheduled_post(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: u32,
    scheduled_at: String,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::ScheduledPost, EditError> {
    binding
        .transport
        .retry_scheduled_post(board, item, id, revision, scheduled_at)
        .await
}
pub(crate) async fn publish_scheduled_post(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    revision: u32,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::ScheduledPost, EditError> {
    binding
        .transport
        .publish_scheduled_post(board, item, id, revision)
        .await
}
#[expect(
    clippy::too_many_arguments,
    reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
)]
pub(crate) async fn edit_scheduled_post(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    id: Uuid,
    expected_revision: u32,
    html: String,
    format: String,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::ScheduledPost, EditError> {
    binding
        .transport
        .edit_scheduled_post(board, item, id, expected_revision, html, format)
        .await
}
pub(crate) async fn schedule_post(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    input: boardcraft_client::SchedulePostInput,
    progress: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
) -> Result<boardcraft_client::ScheduledPost, EditError> {
    match progress {
        Some(progress) => {
            binding
                .transport
                .schedule_post_with_progress(board, item, input, progress)
                .await
        }
        None => binding.transport.schedule_post(board, item, input).await,
    }
}
pub(crate) async fn read_linked_update(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    post: Uuid,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::LinkedUpdate, EditError> {
    binding
        .transport
        .read_linked_update(board, item, post)
        .await
}

pub(crate) async fn save_post(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    input: boardcraft_client::SavePost,
    progress: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
) -> Result<boardcraft_client::ConversationPage, EditError> {
    match progress {
        Some(progress) => {
            binding
                .transport
                .save_post_with_progress(board, item, input, progress)
                .await
        }
        None => binding.transport.save_post(board, item, input).await,
    }
}
pub(crate) async fn change_post(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    input: boardcraft_client::ChangePost,
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::ConversationPage, EditError> {
    binding.transport.change_post(board, item, input).await
}
pub(crate) async fn read_item_files(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    offset: u32,
    _: &BackgroundExecutor,
) -> Result<FilePage, EditError> {
    binding.transport.read_item_files(board, item, offset).await
}
pub(crate) async fn read_item_file(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    file: Uuid,
    _: &BackgroundExecutor,
) -> Result<Vec<u8>, EditError> {
    binding.transport.read_item_file(board, item, file).await
}
pub(crate) async fn upload_item_file(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    input: UploadItemFile,
    _: &BackgroundExecutor,
) -> Result<FileEntry, EditError> {
    binding
        .write_item(board, item, move |transport| {
            transport.upload_item_file(board, item, input)
        })
        .await
}
pub(crate) async fn remove_item_file(
    binding: &Session,
    board: Uuid,
    item: Uuid,
    file: Uuid,
    item_revision: i64,
    _: &BackgroundExecutor,
) -> Result<(), EditError> {
    binding
        .transport
        .remove_item_file(board, item, file, item_revision)
        .await
}
pub(crate) async fn submit_board_form(
    binding: &Session,
    board: Uuid,
    view: Uuid,
    input: &boardcraft_client::SubmitBoardForm,
    uploads: &[boardcraft_client::BoardFormUpload],
    _: &BackgroundExecutor,
) -> Result<boardcraft_client::BoardFormResult, boardcraft_client::BoardFormError> {
    binding
        .submit_board_form(board, view, input.clone(), uploads.to_vec())
        .await
}
pub(crate) async fn save_board_form(
    binding: &Session,
    board: Uuid,
    input: &SaveVisualView,
    _: &BackgroundExecutor,
) -> Result<SavedView, boardcraft_client::BoardFormError> {
    binding.save_board_form(board, input.clone()).await
}
pub(crate) async fn read_files(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    offset: u32,
    _: &BackgroundExecutor,
) -> Result<FilePage, EditError> {
    binding
        .transport
        .read_files(board, column, item, offset)
        .await
}
pub(crate) async fn upload_file(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    input: UploadColumnFile,
    _: &BackgroundExecutor,
) -> Result<FileEntry, EditError> {
    binding
        .write_item(board, item, move |transport| {
            transport.upload_file(board, column, item, input)
        })
        .await
}
pub(crate) async fn remove_file(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    file: Uuid,
    input: RemoveColumnFile,
    _: &BackgroundExecutor,
) -> Result<(), EditError> {
    binding
        .write_item(board, item, move |transport| {
            transport.remove_file(board, column, item, file, input)
        })
        .await
}
pub(crate) async fn read_file(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    file: Uuid,
    _: &BackgroundExecutor,
) -> Result<Vec<u8>, EditError> {
    binding.transport.read_file(board, column, item, file).await
}
pub(crate) async fn create_column(
    binding: &Session,
    board: Uuid,
    input: &CreateColumn,
    _: &BackgroundExecutor,
) -> Result<ColumnTable, ColumnSaveError> {
    binding.transport.create_column(board, input.clone()).await
}
pub(crate) async fn reorder_columns(
    binding: &Session,
    board: Uuid,
    input: &ReorderColumns,
    _: &BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    binding
        .transport
        .reorder_columns(board, input.clone())
        .await
}
pub(crate) async fn set_column_state(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    input: &SetColumnState,
    _: &BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    binding
        .transport
        .set_column_state(board, column, input.clone())
        .await
}
pub(crate) async fn save_dropdown_options(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    input: &SaveDropdownOptions,
    _: &BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    binding
        .transport
        .save_dropdown_options(board, column, input.clone())
        .await
}
pub(crate) async fn list_users(
    binding: &Session,
    query: &str,
    _: &BackgroundExecutor,
) -> Result<Vec<DirectoryUser>, EditError> {
    binding.transport.list_users(query.to_owned()).await
}
pub(crate) async fn list_tags(
    binding: &Session,
    board: Uuid,
    query: &str,
    _: &BackgroundExecutor,
) -> Result<Vec<String>, EditError> {
    binding.transport.list_tags(board, query.to_owned()).await
}
pub(crate) async fn run_button(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    click_id: Uuid,
    _: &BackgroundExecutor,
) -> Result<ButtonOutcome, EditError> {
    binding
        .transport
        .run_button(board, column, item, click_id)
        .await
}
pub(crate) async fn save_cell(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    edit: &CellEdit,
    _: &BackgroundExecutor,
) -> Result<TypedCell, EditError> {
    let edit = edit.clone();
    binding
        .write_item(board, item, move |transport| {
            transport.save_cell(board, column, item, edit)
        })
        .await
}
pub(crate) async fn set_status(
    binding: &Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    edit: &StatusEdit,
    _: &BackgroundExecutor,
) -> Result<StatusCell, EditError> {
    let edit = edit.clone();
    binding
        .write_item(board, item, move |transport| {
            transport.set_status(board, column, item, edit)
        })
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
) -> Result<SavedStatusLabel, EditError> {
    binding
        .transport
        .save_status_label(board, column, key.into(), edit.clone())
        .await
}
pub(crate) async fn read_status_defaults(
    binding: &Session,
    _: &BackgroundExecutor,
) -> Result<StatusDefaults, EditError> {
    binding.transport.read_status_defaults().await
}
pub(crate) async fn map_report(
    binding: &Session,
    board: Uuid,
    view: Uuid,
    query: &MapQuery,
    _: &BackgroundExecutor,
) -> Result<MapReport, EditError> {
    binding.map_report(board, view, query.clone()).await
}
pub(crate) async fn read_visual_report(
    binding: &Session,
    board: Uuid,
    view: Uuid,
    query: &VisualQuery,
    _: &BackgroundExecutor,
) -> Result<VisualReport, EditError> {
    binding.read_visual_report(board, view, query.clone()).await
}
pub(crate) async fn read_chart_report(
    binding: &Session,
    board: Uuid,
    view: Uuid,
    query: &VisualQuery,
    _: &BackgroundExecutor,
) -> Result<ChartReport, EditError> {
    binding.read_chart_report(board, view, query.clone()).await
}
pub(crate) async fn read_view_facets(
    binding: &Session,
    board: Uuid,
    query: &ViewFacetsQuery,
    _: &BackgroundExecutor,
) -> Result<ViewFacets, EditError> {
    binding
        .transport
        .read_view_facets(board, query.clone())
        .await
}
pub(crate) async fn read_view_principals(
    binding: &Session,
    board: Uuid,
    retained: &[String],
    _: &BackgroundExecutor,
) -> Result<Vec<ViewPrincipal>, EditError> {
    binding
        .transport
        .read_view_principals(board, retained.to_vec())
        .await
}
pub(crate) async fn save_map_view(
    binding: &Session,
    board: Uuid,
    input: &SaveMapView,
    _: &BackgroundExecutor,
) -> Result<SavedView, EditError> {
    binding.save_map_view(board, input.clone()).await
}
pub(crate) async fn save_visual_view(
    binding: &Session,
    board: Uuid,
    input: &SaveVisualView,
    _: &BackgroundExecutor,
) -> Result<SavedView, EditError> {
    binding.save_visual_view(board, input.clone()).await
}
pub(crate) async fn create_kanban_item(
    binding: &Session,
    board: Uuid,
    view: Uuid,
    input: &CreateKanbanItem,
    _: &BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    binding.create_kanban_item(board, view, input.clone()).await
}
#[cfg(test)]
mod synthetic;
#[cfg(test)]
pub(crate) use synthetic::ButtonTestState;

#[cfg(test)]
impl Session {
    /// A test transport for exercising the real shared Files controls.
    pub(crate) fn with_file_fixture_for_tests(
        read: MainTableRead,
        page: FilePage,
        writes: Rc<Cell<usize>>,
    ) -> Self {
        Self::new(Rc::new(FileFixtureTransport {
            fallback: Self::with_snapshot_for_tests(read).transport,
            page,
            writes,
        }))
    }
}
#[cfg(test)]
struct FileFixtureTransport {
    fallback: Rc<dyn BoardTransport>,
    page: FilePage,
    writes: Rc<Cell<usize>>,
}
#[cfg(test)]
impl AutomationTransport for FileFixtureTransport {
    fn catalog(&self, b: Uuid) -> AutomationFuture<AutomationCatalog> {
        self.fallback.catalog(b)
    }
    fn rules(&self, b: Uuid, a: bool, o: i64) -> AutomationFuture<Vec<AutomationRule>> {
        self.fallback.rules(b, a, o)
    }
    fn history(&self, b: Uuid, r: Option<String>, o: i64) -> AutomationFuture<AutomationHistory> {
        self.fallback.history(b, r, o)
    }
    fn save(&self, b: Uuid, i: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
        self.fallback.save(b, i)
    }
    fn resolve(
        &self,
        board: Uuid,
        input: boardcraft_client::ResolveAutomationRule,
    ) -> AutomationFuture<AutomationRule> {
        self.fallback.resolve(board, input)
    }
    fn set_enabled(&self, b: Uuid, i: String, r: i64, e: bool) -> AutomationFuture<AutomationRule> {
        self.fallback.set_enabled(b, i, r, e)
    }
    fn set_archived(
        &self,
        b: Uuid,
        i: String,
        r: i64,
        a: bool,
    ) -> AutomationFuture<AutomationRule> {
        self.fallback.set_archived(b, i, r, a)
    }
}
#[cfg(test)]
impl BoardTransport for FileFixtureTransport {
    fn web_origin(&self) -> String {
        self.fallback.web_origin()
    }
    fn read_conversation(
        &self,
        b: Uuid,
        i: Uuid,
        o: u32,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        self.fallback.read_conversation(b, i, o)
    }
    fn read_conversation_replies(
        &self,
        b: Uuid,
        i: Uuid,
        root: Uuid,
        o: u32,
    ) -> BoardFuture<boardcraft_client::ConversationReplies> {
        self.fallback.read_conversation_replies(b, i, root, o)
    }
    fn post_seen(
        &self,
        input: boardcraft_client::PostSeenRequest,
    ) -> BoardFuture<boardcraft_client::PostSeenPage> {
        self.fallback.post_seen(input)
    }
    fn item_update_email(&self, b: Uuid, i: Uuid) -> BoardFuture<String> {
        self.fallback.item_update_email(b, i)
    }
    fn read_linked_update(
        &self,
        b: Uuid,
        i: Uuid,
        post: Uuid,
    ) -> BoardFuture<boardcraft_client::LinkedUpdate> {
        self.fallback.read_linked_update(b, i, post)
    }
    fn save_post(
        &self,
        b: Uuid,
        i: Uuid,
        p: boardcraft_client::SavePost,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        self.fallback.save_post(b, i, p)
    }
    fn change_post(
        &self,
        b: Uuid,
        i: Uuid,
        p: boardcraft_client::ChangePost,
    ) -> BoardFuture<boardcraft_client::ConversationPage> {
        self.fallback.change_post(b, i, p)
    }
    fn read_item_files(&self, b: Uuid, i: Uuid, o: u32) -> BoardFuture<FilePage> {
        self.fallback.read_item_files(b, i, o)
    }
    fn upload_item_file(&self, b: Uuid, i: Uuid, input: UploadItemFile) -> BoardFuture<FileEntry> {
        self.fallback.upload_item_file(b, i, input)
    }
    fn read_item_file(&self, b: Uuid, i: Uuid, f: Uuid) -> BoardFuture<Vec<u8>> {
        self.fallback.read_item_file(b, i, f)
    }
    fn remove_item_file(&self, b: Uuid, i: Uuid, f: Uuid, r: i64) -> BoardFuture<()> {
        self.fallback.remove_item_file(b, i, f, r)
    }
    fn submit_board_form(
        &self,
        b: Uuid,
        v: Uuid,
        i: boardcraft_client::SubmitBoardForm,
        u: Vec<boardcraft_client::BoardFormUpload>,
    ) -> FormSubmitFuture {
        self.fallback.submit_board_form(b, v, i, u)
    }
    fn save_board_form(&self, b: Uuid, i: SaveVisualView) -> FormSaveFuture {
        self.fallback.save_board_form(b, i)
    }
    fn read_files(&self, b: Uuid, c: Uuid, i: Uuid, o: u32) -> BoardFuture<FilePage> {
        let p = self.page.clone();
        Box::pin(async move { p.checked(b, c, i, o) })
    }
    fn upload_file(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: UploadColumnFile,
    ) -> BoardFuture<FileEntry> {
        self.writes.set(self.writes.get() + 1);
        Box::pin(async { Err(EditError::Conflict) })
    }
    fn remove_file(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: RemoveColumnFile,
    ) -> BoardFuture<()> {
        self.writes.set(self.writes.get() + 1);
        Box::pin(async { Err(EditError::Conflict) })
    }
    fn read_file(&self, _: Uuid, _: Uuid, _: Uuid, _: Uuid) -> BoardFuture<Vec<u8>> {
        Box::pin(async { Ok(vec![1, 2, 3]) })
    }
    fn table(&self, b: Uuid) -> BoardFuture<MainTableRead> {
        self.fallback.table(b)
    }
    fn table_item(&self, b: Uuid, i: Uuid) -> BoardFuture<SavedItem> {
        self.fallback.table_item(b, i)
    }
    fn command(&self, b: Uuid, c: TableCommand) -> BoardFuture<()> {
        self.fallback.command(b, c)
    }
    fn recovery(&self, b: Uuid, request: RecoveryRequest) -> BoardFuture<ArchiveRead> {
        self.fallback.recovery(b, request)
    }
    fn name_for_retry(&self, b: Uuid, i: Uuid) -> BoardFuture<SavedItem> {
        self.fallback.name_for_retry(b, i)
    }
    fn rename(&self, b: Uuid, i: Uuid, e: NameEdit) -> BoardFuture<SavedItem> {
        self.fallback.rename(b, i, e)
    }
    fn read_status(&self, b: Uuid) -> BoardFuture<StatusTable> {
        self.fallback.read_status(b)
    }
    fn set_status(&self, b: Uuid, c: Uuid, i: Uuid, e: StatusEdit) -> BoardFuture<StatusCell> {
        self.fallback.set_status(b, c, i, e)
    }
    fn read_status_labels(&self, b: Uuid, c: Uuid) -> BoardFuture<StatusLabels> {
        self.fallback.read_status_labels(b, c)
    }
    fn save_status_label(
        &self,
        b: Uuid,
        c: Uuid,
        k: String,
        e: StatusLabelEdit,
    ) -> BoardFuture<SavedStatusLabel> {
        self.fallback.save_status_label(b, c, k, e)
    }
    fn read_status_defaults(&self) -> BoardFuture<StatusDefaults> {
        self.fallback.read_status_defaults()
    }
    fn save_status_defaults(&self, input: SaveStatusDefaults) -> BoardFuture<StatusDefaults> {
        self.fallback.save_status_defaults(input)
    }
    fn read_view_catalog(&self, board: Uuid) -> BoardFuture<ViewCatalog> {
        self.fallback.read_view_catalog(board)
    }
    fn save_board_view(&self, board: Uuid, input: SaveBoardView) -> BoardFuture<SavedView> {
        self.fallback.save_board_view(board, input)
    }
    fn duplicate_board_view(
        &self,
        board: Uuid,
        view: Uuid,
        input: DuplicateView,
    ) -> BoardFuture<SavedView> {
        self.fallback.duplicate_board_view(board, view, input)
    }
    fn delete_board_view(&self, board: Uuid, view: Uuid, input: DeleteView) -> BoardFuture<bool> {
        self.fallback.delete_board_view(board, view, input)
    }
    fn select_board_view(&self, board: Uuid, view: Uuid) -> BoardFuture<ViewCatalog> {
        self.fallback.select_board_view(board, view)
    }
    fn reorder_board_views(&self, board: Uuid, input: ReorderViews) -> BoardFuture<ViewCatalog> {
        self.fallback.reorder_board_views(board, input)
    }
    fn read_table_structure(
        &self,
        board: Uuid,
        query: TableViewQuery,
    ) -> BoardFuture<MainTableRead> {
        self.fallback.read_table_structure(board, query)
    }
    fn read_table_window(
        &self,
        board: Uuid,
        query: TableViewQuery,
        offset: usize,
        limit: usize,
    ) -> BoardFuture<TableWindow> {
        self.fallback.read_table_window(board, query, offset, limit)
    }
    fn read_projected_table_item(
        &self,
        board: Uuid,
        query: TableViewQuery,
        item: Uuid,
    ) -> BoardFuture<TableWindow> {
        self.fallback.read_projected_table_item(board, query, item)
    }
    fn read_table_group_selection(
        &self,
        board: Uuid,
        query: TableViewQuery,
        group: String,
    ) -> BoardFuture<GroupSelection> {
        self.fallback
            .read_table_group_selection(board, query, group)
    }
    fn read_table_range_selection(
        &self,
        board: Uuid,
        query: TableViewQuery,
        anchor: Uuid,
        target: Uuid,
    ) -> BoardFuture<RangeSelection> {
        self.fallback
            .read_table_range_selection(board, query, anchor, target)
    }
    fn read_view_facets(&self, b: Uuid, query: ViewFacetsQuery) -> BoardFuture<ViewFacets> {
        self.fallback.read_view_facets(b, query)
    }
    fn read_view_principals(
        &self,
        b: Uuid,
        retained: Vec<String>,
    ) -> BoardFuture<Vec<ViewPrincipal>> {
        self.fallback.read_view_principals(b, retained)
    }
    fn map_report(&self, b: Uuid, v: Uuid, query: MapQuery) -> BoardFuture<MapReport> {
        self.fallback.map_report(b, v, query)
    }
    fn save_map_view(&self, b: Uuid, input: SaveMapView) -> BoardFuture<SavedView> {
        self.fallback.save_map_view(b, input)
    }
    fn read_visual_report(
        &self,
        b: Uuid,
        v: Uuid,
        query: VisualQuery,
    ) -> BoardFuture<VisualReport> {
        self.fallback.read_visual_report(b, v, query)
    }
    fn read_chart_report(&self, b: Uuid, v: Uuid, query: VisualQuery) -> BoardFuture<ChartReport> {
        self.fallback.read_chart_report(b, v, query)
    }
    fn save_visual_view(&self, b: Uuid, input: SaveVisualView) -> BoardFuture<SavedView> {
        self.fallback.save_visual_view(b, input)
    }
    fn create_kanban_item(
        &self,
        b: Uuid,
        v: Uuid,
        input: CreateKanbanItem,
    ) -> BoardFuture<SavedItem> {
        self.fallback.create_kanban_item(b, v, input)
    }
    fn read_label_draft(&self, k: String) -> BoardFuture<Option<String>> {
        self.fallback.read_label_draft(k)
    }
    fn update_label_draft(
        &self,
        k: String,
        e: Option<String>,
        w: Option<String>,
    ) -> BoardFuture<bool> {
        self.fallback.update_label_draft(k, e, w)
    }
}

#[cfg(test)]
mod write_tests {
    use super::*;
    use futures::{channel::oneshot, task::noop_waker_ref};

    #[gpui_kit::test]
    fn file_picker_receives_signature_and_files_options_during_the_gesture(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let observed = calls.clone();
        let session = Session::unavailable().with_file_picker(move |options, _| {
            observed.borrow_mut().push(options);
            Box::pin(async { Ok(None) })
        });
        cx.update(|cx| {
            let signature = session.pick_signature_file(cx);
            assert_eq!(
                calls.borrow().as_slice(),
                &[FilePickOptions {
                    multiple: false,
                    accepted_mime_types: &["image/png", "image/jpeg"]
                }]
            );
            assert!(matches!(signature.now_or_never(), Some(Ok(None))));
            let files = session.pick_column_files(cx);
            assert_eq!(
                calls.borrow()[1],
                FilePickOptions {
                    multiple: true,
                    accepted_mime_types: &[]
                }
            );
            assert!(matches!(files.now_or_never(), Some(Ok(None))));
            let item_file = session.pick_item_file(cx);
            assert_eq!(
                calls.borrow()[2],
                FilePickOptions {
                    multiple: false,
                    accepted_mime_types: &[]
                }
            );
            assert!(matches!(item_file.now_or_never(), Some(Ok(None))));
        });
    }

    #[test]
    fn selected_files_keep_metadata_without_eagerly_reading_batches() {
        let reads = Rc::new(Cell::new(0));
        let observed = reads.clone();
        let file = SelectedFile::new("original.txt".into(), 3, move || {
            observed.set(observed.get() + 1);
            Box::pin(async { Ok(vec![1, 2, 3]) })
        });
        let retained = file.clone();
        assert_eq!((retained.name(), retained.size()), ("original.txt", 3));
        assert_eq!(reads.get(), 0);
        assert_eq!(retained.read().now_or_never(), Some(Ok(vec![1, 2, 3])));
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn screen_color_starts_during_the_gesture_and_validates_optional_results() {
        let session = Session::unavailable();
        assert!(!session.has_screen_color_picker());
        assert!(session.pick_screen_color().is_none());
        let calls = Rc::new(Cell::new(0));
        let result = Rc::new(RefCell::new(Some("#aBcD09".to_owned())));
        let invoked = calls.clone();
        let selected = result.clone();
        let session = session.with_screen_color_picker(move || {
            invoked.set(invoked.get() + 1);
            futures::future::ready(selected.borrow().clone()).boxed_local()
        });
        let same_session = session.clone();
        assert!(same_session.has_screen_color_picker());
        let pending = same_session.pick_screen_color().unwrap();
        assert_eq!(
            calls.get(),
            1,
            "the OS operation starts before the future is polled"
        );
        assert_eq!(pending.now_or_never(), Some(Some("#aBcD09".into())));
        for invalid in [
            Some(""),
            Some("#abc"),
            Some("#abcdef00"),
            Some(" #abcdef"),
            None,
        ] {
            *result.borrow_mut() = invalid.map(str::to_owned);
            assert_eq!(
                session.pick_screen_color().unwrap().now_or_never(),
                Some(None)
            );
        }
        *result.borrow_mut() = Some("#00ffff".into());
        assert_eq!(
            same_session.pick_screen_color().unwrap().now_or_never(),
            Some(Some("#00ffff".into()))
        );
    }

    #[test]
    fn local_clock_is_fresh_across_session_clones_and_rejects_invalid_readings() {
        let session = Session::unavailable();
        assert!(!session.has_local_clock());
        assert_eq!(session.local_clock(), None);
        let reading = Rc::new(Cell::new(Some((23, 59, UserTimeFormat::TwelveHour))));
        let clock = reading.clone();
        let session = session.with_local_clock(move || clock.get());
        let same_session = session.clone();
        assert!(same_session.has_local_clock());
        assert_eq!(same_session.local_clock(), reading.get());
        reading.set(Some((0, 1, UserTimeFormat::TwentyFourHour)));
        assert_eq!(same_session.local_clock(), reading.get());
        for invalid in [
            Some((24, 0, UserTimeFormat::TwelveHour)),
            Some((0, 60, UserTimeFormat::TwentyFourHour)),
            None,
        ] {
            reading.set(invalid);
            assert_eq!(same_session.local_clock(), None);
        }
        assert!(same_session.has_local_clock());
    }

    #[test]
    fn date_field_order_reads_current_host_order_across_clones_and_defaults_when_absent() {
        let session = Session::unavailable();
        assert_eq!(session.date_field_order(), DateFieldOrder::MonthDayYear);
        let reading = Rc::new(Cell::new(Some(DateFieldOrder::DayMonthYear)));
        let order = reading.clone();
        let session = session.with_date_field_order(move || order.get());
        let same_session = session.clone();
        assert_eq!(
            same_session.date_field_order(),
            DateFieldOrder::DayMonthYear
        );
        reading.set(Some(DateFieldOrder::YearMonthDay));
        assert_eq!(
            same_session.date_field_order(),
            DateFieldOrder::YearMonthDay
        );
        reading.set(Some(DateFieldOrder::MonthDayYear));
        assert_eq!(session.date_field_order(), DateFieldOrder::MonthDayYear);
        reading.set(None);
        assert_eq!(
            same_session.date_field_order(),
            DateFieldOrder::MonthDayYear
        );
    }

    #[test]
    fn local_offset_is_fresh_across_session_clones_and_rejects_out_of_range_readings() {
        let session = Session::unavailable();
        assert_eq!(session.utc_offset_minutes(), None);
        let reading = Rc::new(Cell::new(Some(600)));
        let offset = reading.clone();
        let session = session.with_local_offset(move || offset.get());
        let same_session = session.clone();
        assert_eq!(same_session.utc_offset_minutes(), Some(600));
        reading.set(Some(-330));
        assert_eq!(same_session.utc_offset_minutes(), Some(-330));
        reading.set(Some(14 * 60 + 1));
        assert_eq!(same_session.utc_offset_minutes(), None);
        reading.set(Some(-14 * 60 - 1));
        assert_eq!(same_session.utc_offset_minutes(), None);
        reading.set(None);
        assert_eq!(same_session.utc_offset_minutes(), None);
    }

    #[test]
    fn personal_presentation_keeps_newer_revision_across_clones_and_resets_for_another_actor() {
        use boardcraft_client::{UserDateFormat, UserTimeFormat};
        let session = Session::unavailable();
        let same_session = session.clone();
        let first = Uuid::from_u128(700);
        let second = Uuid::from_u128(701);
        let changed =
            UserPresentation::new(3, UserDateFormat::MonthFirst, UserTimeFormat::TwelveHour);
        assert_eq!(session.user_presentation(), UserPresentation::default());
        session.accept_user_presentation(first, changed.clone());
        same_session.accept_user_presentation(first, UserPresentation::default());
        assert_eq!(same_session.user_presentation(), changed);
        for revision in [-1, i64::from(i32::MAX) + 1] {
            session.accept_user_presentation(
                first,
                UserPresentation::new(
                    revision,
                    UserDateFormat::DayFirst,
                    UserTimeFormat::TwentyFourHour,
                ),
            );
        }
        session.accept_user_presentation(Uuid::nil(), UserPresentation::default());
        assert_eq!(session.user_presentation(), changed);
        same_session.accept_user_presentation(second, UserPresentation::default());
        assert_eq!(session.user_presentation(), UserPresentation::default());
    }

    fn pending(write: &mut BoardFuture<()>) {
        assert!(
            write
                .as_mut()
                .poll(&mut std::task::Context::from_waker(noop_waker_ref()))
                .is_pending()
        );
    }
    fn done(write: &mut BoardFuture<()>) {
        assert_eq!(
            write
                .as_mut()
                .poll(&mut std::task::Context::from_waker(noop_waker_ref())),
            Poll::Ready(Ok(()))
        );
    }
    fn intent(
        session: &Session,
        board: Uuid,
        item: Uuid,
        label: &'static str,
        events: &Rc<RefCell<Vec<&'static str>>>,
    ) -> (BoardFuture<()>, oneshot::Sender<()>) {
        let events = events.clone();
        let (release, wait) = oneshot::channel();
        let write = session.write_item(board, item, move |_| {
            // Native transports start their work when this method is invoked.
            events.borrow_mut().push(label);
            Box::pin(async move { wait.await.map_err(|_| EditError::Transport) })
        });
        (write, release)
    }

    #[test]
    fn scalar_writes_keep_item_order_and_other_items_progress() {
        let session = Session::unavailable();
        let events = Rc::new(RefCell::new(Vec::new()));
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let (mut first, release_first) = intent(&session, board, item, "name", &events);
        let (mut second, release_second) = intent(&session, board, item, "status", &events);
        let (mut third, release_third) = intent(&session, board, item, "text", &events);
        let (mut other, release_other) =
            intent(&session, board, Uuid::from_u128(3), "other", &events);
        pending(&mut first);
        pending(&mut second);
        pending(&mut third);
        pending(&mut other);
        assert_eq!(&*events.borrow(), &["name", "other"]);
        release_other.send(()).unwrap();
        done(&mut other);
        release_first.send(()).unwrap();
        done(&mut first);
        pending(&mut third);
        assert_eq!(&*events.borrow(), &["name", "other", "status"]);
        release_second.send(()).unwrap();
        done(&mut second);
        pending(&mut third);
        assert_eq!(&*events.borrow(), &["name", "other", "status", "text"]);
        release_third.send(()).unwrap();
        done(&mut third);
    }

    #[test]
    fn scalar_writes_bound_four_items_per_board_and_finish_abandoned_requests() {
        let session = Session::unavailable();
        let events = Rc::new(RefCell::new(Vec::new()));
        let board = Uuid::from_u128(1);
        let mut writes = Vec::new();
        let mut releases = Vec::new();
        for (item, label) in [(1, "a"), (2, "b"), (3, "c"), (4, "d"), (5, "e")] {
            let (write, release) = intent(&session, board, Uuid::from_u128(item), label, &events);
            writes.push(write);
            releases.push(Some(release));
        }
        for write in &mut writes {
            pending(write);
        }
        assert_eq!(&*events.borrow(), &["a", "b", "c", "d"]);
        let (mut other_board, release_other) = intent(
            &session,
            Uuid::from_u128(9),
            Uuid::from_u128(1),
            "other board",
            &events,
        );
        pending(&mut other_board);
        assert_eq!(events.borrow().last(), Some(&"other board"));
        // Dropping the caller does not release its still-running transport slot.
        drop(writes.remove(0));
        pending(writes.last_mut().unwrap());
        assert!(!events.borrow().contains(&"e"));
        releases[0].take().unwrap().send(()).unwrap();
        pending(writes.last_mut().unwrap());
        assert_eq!(events.borrow().last(), Some(&"e"));
        for release in releases.into_iter().flatten() {
            release.send(()).unwrap();
        }
        for write in &mut writes {
            done(write);
        }
        release_other.send(()).unwrap();
        done(&mut other_board);
    }

    #[test]
    fn canceled_waiting_intent_keeps_the_prior_writer_barrier() {
        let session = Session::unavailable();
        let events = Rc::new(RefCell::new(Vec::new()));
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let (mut first, release_first) = intent(&session, board, item, "a", &events);
        let (mut canceled, _release_canceled) = intent(&session, board, item, "b", &events);
        pending(&mut first);
        pending(&mut canceled);
        drop(canceled);
        let (mut last, release_last) = intent(&session, board, item, "c", &events);
        pending(&mut last);
        assert_eq!(&*events.borrow(), &["a"]);
        release_first.send(()).unwrap();
        done(&mut first);
        pending(&mut last);
        assert_eq!(&*events.borrow(), &["a", "c"]);
        release_last.send(()).unwrap();
        done(&mut last);
    }
}
