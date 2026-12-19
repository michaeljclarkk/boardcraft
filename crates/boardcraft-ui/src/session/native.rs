//! Native transport and draft storage for the single shared application UI.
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

#[cfg(windows)]
fn html_clipboard_bytes(fragment: &str) -> Vec<u8> {
    let prefix = "<html><body><!--StartFragment-->";
    let suffix = "<!--EndFragment--></body></html>";
    let template = "Version:1.0\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let start_html = template.len();
    let start_fragment = start_html + prefix.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + suffix.len();
    let header = format!(
        "Version:1.0\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
    );
    let mut bytes = format!("{header}{prefix}{fragment}{suffix}").into_bytes();
    bytes.push(0);
    bytes
}

/// Write both rich and plain representations during an explicit copy gesture.
#[cfg(windows)]
pub fn write_rich_clipboard(payload: &super::ClipboardPaste) -> bool {
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> *mut c_void;
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
        fn SetClipboardData(format: u32, memory: *mut c_void) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(memory: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
        fn GlobalFree(memory: *mut c_void) -> *mut c_void;
    }
    struct Memory(*mut c_void);
    impl Drop for Memory {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    GlobalFree(self.0);
                }
            }
        }
    }
    fn allocate(bytes: &[u8]) -> Option<Memory> {
        unsafe {
            let memory = Memory(GlobalAlloc(2, bytes.len()));
            if memory.0.is_null() {
                return None;
            }
            let ptr = GlobalLock(memory.0);
            if ptr.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
            GlobalUnlock(memory.0);
            Some(memory)
        }
    }
    let wide: Vec<u16> = payload
        .text
        .replace('\0', " ")
        .replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let text: Vec<u8> = wide.iter().flat_map(|x| x.to_ne_bytes()).collect();
    let Some(mut plain) = allocate(&text) else {
        return false;
    };
    let mut rich = match payload.html.as_deref() {
        Some(html) => match allocate(&html_clipboard_bytes(html)) {
            Some(memory) => Some(memory),
            None => return false,
        },
        None => None,
    };
    let name: Vec<u16> = "HTML Format".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let format = if rich.is_some() {
            RegisterClipboardFormatW(name.as_ptr())
        } else {
            0
        };
        let owner = GetActiveWindow();
        if (rich.is_some() && format == 0) || owner.is_null() || OpenClipboard(owner) == 0 {
            return false;
        }
        struct Open;
        impl Drop for Open {
            fn drop(&mut self) {
                unsafe {
                    CloseClipboard();
                }
            }
        }
        let _open = Open;
        if EmptyClipboard() == 0 {
            return false;
        }
        if SetClipboardData(13, plain.0).is_null() {
            return false;
        }
        plain.0 = std::ptr::null_mut();
        if let Some(memory) = rich.as_mut() {
            if SetClipboardData(format, memory.0).is_null() {
                return false;
            }
            memory.0 = std::ptr::null_mut();
        }
        true
    }
}

/// Windows clipboard formats, read only in the editor's paste gesture.
#[cfg(windows)]
pub fn read_rich_clipboard(executor: &BackgroundExecutor) -> Option<super::ClipboardPaste> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn DragQueryFileW(drop: *mut c_void, index: u32, path: *mut u16, length: u32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(memory: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
        fn GlobalSize(memory: *mut c_void) -> usize;
    }
    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    fn bytes(format: u32, max: usize) -> Option<Vec<u8>> {
        if format == 0 {
            return None;
        }
        unsafe {
            let memory = GetClipboardData(format);
            if memory.is_null() {
                return None;
            }
            let length = GlobalSize(memory);
            // Clipboard HTML can contain the surrounding document. Do not copy
            // arbitrarily large buffers into the screen's retained draft.
            if length == 0 || length > max {
                return None;
            }
            let pointer = GlobalLock(memory);
            if pointer.is_null() {
                return None;
            }
            let result = std::slice::from_raw_parts(pointer.cast::<u8>(), length).to_vec();
            GlobalUnlock(memory);
            Some(result)
        }
    }
    if unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
        return None;
    }
    let _open = Open;
    let mut files = Vec::new();
    let drop = unsafe { GetClipboardData(15) }; // CF_HDROP
    if !drop.is_null() {
        let count = unsafe { DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0) };
        for index in 0..count.min(21) {
            let length = unsafe { DragQueryFileW(drop, index, std::ptr::null_mut(), 0) };
            if length == 0 || length > 32767 {
                continue;
            }
            let mut path = vec![0u16; length as usize + 1];
            if unsafe { DragQueryFileW(drop, index, path.as_mut_ptr(), length + 1) } != length {
                continue;
            }
            let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize]));
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "clipboard file".into());
            let size = fs::metadata(&path)
                .ok()
                .filter(|metadata| metadata.is_file())
                .map_or(0, |metadata| metadata.len());
            files.push(selected_path_file(path, name, size, executor.clone()));
        }
    }
    if files.is_empty() {
        let png: Vec<u16> = "PNG\0".encode_utf16().collect();
        let format = unsafe { RegisterClipboardFormatW(png.as_ptr()) };
        let memory = unsafe { GetClipboardData(format) };
        if !memory.is_null() {
            let allocation = unsafe { GlobalSize(memory) } as u64;
            // Allow allocation padding, then use the actual IEND byte offset.
            // An oversize/unreadable image remains a rejected file selection;
            // it must not silently fall through to HTML or clipboard text.
            let data = bytes(format, 50 * 1024 * 1024 + 65536).and_then(|mut data| {
                let length = clipboard_png_length(&data)?;
                data.truncate(length);
                Some(data)
            });
            let size = data.as_ref().map_or(allocation, |data| data.len() as u64);
            let data = std::rc::Rc::new(data);
            files.push(SelectedFile::with_bounded_read(
                "image.png".into(),
                size,
                move |limit| {
                    let data = data.clone();
                    Box::pin(async move {
                        if size > limit {
                            return Err("Clipboard image is too large. Select it again.".into());
                        }
                        let data = data
                            .as_ref()
                            .as_ref()
                            .filter(|data| !data.is_empty())
                            .ok_or_else(|| {
                                "Could not read the clipboard image. Select it again.".to_owned()
                            })?;
                        Ok(data.clone())
                    })
                },
            ));
        }
    }
    let deferred_files: Option<std::rc::Rc<dyn Fn() -> super::FilePickFuture>> = if files.is_empty()
        && !unsafe { GetClipboardData(8) }.is_null()
    // CF_DIB
    {
        let data = std::sync::Arc::new(bytes(8, 512 * 1024 * 1024));
        let executor = executor.clone();
        Some(std::rc::Rc::new(move || {
            let data = data.clone();
            let work = executor.spawn(async move {
                let data = data.as_ref().as_ref().ok_or_else(|| {
                    "Could not read the clipboard image, or it is too large. Select it again."
                        .to_owned()
                })?;
                clipboard_dib_to_png(data)
            });
            Box::pin(async move {
                let png = work.await?;
                let size = png.len() as u64;
                let png = std::rc::Rc::new(png);
                Ok(Some(vec![SelectedFile::with_bounded_read(
                    "image.png".into(),
                    size,
                    move |limit| {
                        let png = png.clone();
                        Box::pin(async move {
                            if size > limit {
                                return Err("Clipboard image is too large. Select it again.".into());
                            }
                            Ok(png.as_ref().clone())
                        })
                    },
                )]))
            })
        }))
    } else {
        None
    };
    let format: Vec<u16> = "HTML Format\0".encode_utf16().collect();
    let html = bytes(
        unsafe { RegisterClipboardFormatW(format.as_ptr()) },
        8 * 1024 * 1024,
    )
    .and_then(|data| clipboard_html_fragment(&data));
    let text = bytes(13, 8 * 1024 * 1024).map(|data| {
        let units: Vec<u16> = data
            .chunks_exact(2)
            .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
            .take_while(|unit| *unit != 0)
            .collect();
        String::from_utf16_lossy(&units)
    });
    if html.is_none() && text.is_none() && files.is_empty() && deferred_files.is_none() {
        return None;
    }
    Some(super::ClipboardPaste {
        text: text.unwrap_or_default(),
        html,
        files,
        deferred_files,
    })
}

#[cfg(windows)]
fn clipboard_dib_to_png(data: &[u8]) -> Result<Vec<u8>, String> {
    use image::{ImageDecoder, ImageEncoder};
    let failure = || "Could not read the clipboard image. Select it again.".to_owned();
    let mut decoder =
        image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(data))
            .map_err(|_| failure())?;
    decoder
        .set_limits(image::Limits::default())
        .map_err(|_| failure())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || decoder.total_bytes() > 512 * 1024 * 1024 {
        return Err("Clipboard image is too large. Select it again.".into());
    }
    let color = decoder.color_type();
    let mut pixels = vec![0; usize::try_from(decoder.total_bytes()).map_err(|_| failure())?];
    decoder.read_image(&mut pixels).map_err(|_| failure())?;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&pixels, width, height, color.into())
        .map_err(|_| failure())?;
    if png.len() > 50 * 1024 * 1024 {
        return Err("Clipboard image is too large. Select it again.".into());
    }
    Ok(png)
}

#[cfg(windows)]
fn clipboard_png_length(bytes: &[u8]) -> Option<usize> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut offset = 8usize;
    loop {
        let length = u32::from_be_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?)
            as usize;
        let kind = bytes.get(offset.checked_add(4)?..offset.checked_add(8)?)?;
        let end = offset.checked_add(12)?.checked_add(length)?;
        if end > bytes.len() {
            return None;
        }
        if kind == b"IEND" {
            return (length == 0).then_some(end);
        }
        offset = end;
    }
}

#[cfg(windows)]
fn clipboard_html_fragment(data: &[u8]) -> Option<String> {
    // CF_HTML's offsets count UTF-8 bytes from the beginning of the payload.
    let header = String::from_utf8_lossy(&data[..data.len().min(4096)]);
    let offset = |key: &str| -> Option<usize> {
        header
            .lines()
            .find_map(|line| line.strip_prefix(key))?
            .trim()
            .parse()
            .ok()
    };
    if let (Some(start), Some(end)) = (offset("StartFragment:"), offset("EndFragment:")) {
        if let Some(fragment) = data.get(start..end) {
            return String::from_utf8(fragment.to_vec()).ok();
        }
    }
    let document = std::str::from_utf8(data.split(|byte| *byte == 0).next()?).ok()?;
    let start = document.find("<!--StartFragment-->")? + "<!--StartFragment-->".len();
    let end = document[start..].find("<!--EndFragment-->")? + start;
    Some(document[start..end].to_owned())
}

/// One OS adapter shared by Windows and Android. Only names and lengths are
/// collected after selection; each file's bytes are read when its upload starts.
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

/// Converts paths returned by a shell's filtered OS picker to lazy, bounded file
/// reads. The shared Forms and Files commands still own validation and upload.
pub fn native_selected_files(paths: Vec<PathBuf>, cx: &mut gpui_kit::App) -> FilePickFuture {
    Box::pin(selected_files(paths, cx.background_executor().clone()))
}

/// The one native save-path adapter. The dialog starts in the click gesture;
/// the accepted bytes are written once the person chooses a destination.
pub fn native_file_saver(cx: &mut gpui_kit::App, download: FileDownload) -> FileSaveFuture {
    let name = download.name().to_owned();
    let prompt = cx.prompt_for_new_path(&download_directory(), Some(&name));
    let executor = cx.background_executor().clone();
    Box::pin(async move {
        let path = prompt
            .await
            .map_err(|_| "The save dialog was interrupted.".to_owned())?
            .map_err(|_| "Could not open the save dialog.".to_owned())?;
        let Some(path) = path else {
            return Ok(false);
        };
        let (_, _, bytes) = download.into_parts();
        executor
            .spawn(async move {
                fs::write(&path, &bytes)
                    .map(|_| true)
                    .map_err(|_| "The file could not be saved. Choose another location.".to_owned())
            })
            .await
    })
}

fn download_directory() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    home.map(PathBuf::from)
        .map(|home| home.join("Downloads"))
        .filter(|downloads| downloads.is_dir())
        .unwrap_or_else(std::env::temp_dir)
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

fn selected_path_file(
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

pub struct NativeSessionTransport {
    client: EditClient,
    executor: BackgroundExecutor,
    automation: NativeAutomationTransport,
    drafts: Option<PathBuf>,
    notification_permission: Option<fn()>,
    connected_alert: Option<std::rc::Rc<dyn Fn(&boardcraft_client::InboxNotification)>>,
    file_saver: fn(&mut gpui_kit::App, FileDownload) -> FileSaveFuture,
}

impl NativeSessionTransport {
    pub fn new(client: EditClient, executor: BackgroundExecutor) -> Self {
        Self {
            automation: NativeAutomationTransport::new(client.clone(), executor.clone()),
            client,
            executor,
            drafts: None,
            notification_permission: None,
            connected_alert: None,
            file_saver: native_file_saver,
        }
    }

    pub fn with_file_saver(
        mut self,
        save: fn(&mut gpui_kit::App, FileDownload) -> FileSaveFuture,
    ) -> Self {
        self.file_saver = save;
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

    fn request<T: Send + 'static, E: Send + 'static>(
        &self,
        call: impl FnOnce(EditClient) -> Result<T, E> + Send + 'static,
    ) -> LocalBoxFuture<'static, Result<T, E>> {
        let client = self.client.clone();
        let work = self.executor.spawn(async move { call(client) });
        Box::pin(async move { work.await })
    }

    fn draft_file(&self, key: &str) -> Result<PathBuf, EditError> {
        let (suffix, count) = if let Some(suffix) = key
            .strip_prefix("status-labels:")
            .or_else(|| key.strip_prefix("map-view:"))
            .or_else(|| key.strip_prefix("kanban-view:"))
            .or_else(|| key.strip_prefix("calendar-view:"))
            .or_else(|| key.strip_prefix("timeline-view:"))
            .or_else(|| key.strip_prefix("gantt-view:"))
            .or_else(|| key.strip_prefix("charts-view:"))
            .or_else(|| key.strip_prefix("chart-widgets:"))
            .or_else(|| key.strip_prefix("table-view:"))
            .or_else(|| key.strip_prefix("form-draft:"))
            .or_else(|| key.strip_prefix("form-response:"))
            .or_else(|| key.strip_prefix("conversation:"))
            .or_else(|| key.strip_prefix("item-files:"))
        {
            (suffix, 3)
        } else if let Some(suffix) = key
            .strip_prefix("cell:")
            .or_else(|| key.strip_prefix("extraction:"))
            .or_else(|| key.strip_prefix("dont-miss:"))
        {
            (suffix, 4)
        } else if let Some(suffix) = key.strip_prefix("column-files:") {
            (suffix, 4)
        } else if let Some(suffix) = key
            .strip_prefix("item-import:")
            .or_else(|| key.strip_prefix("item-entry:"))
            .or_else(|| key.strip_prefix("automation:"))
            .or_else(|| key.strip_prefix("workspace-chat:"))
            .or_else(|| key.strip_prefix("bulk-status:"))
        {
            (suffix, 2)
        } else if let Some(actor) = key
            .strip_prefix("profile-title:")
            .or_else(|| key.strip_prefix("personal:"))
            .or_else(|| key.strip_prefix("sidekick-personal:"))
            .or_else(|| key.strip_prefix("teams:"))
        {
            let id = Uuid::parse_str(actor).map_err(|_| EditError::InvalidDraft)?;
            if id.is_nil() || actor != id.to_string() {
                return Err(EditError::InvalidDraft);
            }
            (actor, 1)
        } else {
            return Err(EditError::InvalidDraft);
        };
        let parts: Vec<_> = suffix.split(':').collect();
        if parts.len() != count || parts.iter().any(|part| Uuid::parse_str(part).is_err()) {
            return Err(EditError::InvalidDraft);
        }
        Ok(self
            .drafts
            .as_ref()
            .ok_or(EditError::Transport)?
            .join(format!("{}.json", key.replace(':', "-"))))
    }

    fn legacy_draft_file(&self, key: &str) -> Option<PathBuf> {
        if self.client.address().host() != std::net::Ipv4Addr::LOCALHOST {
            return None;
        }
        let suffix = key.strip_prefix("status-labels:")?.replace(':', "-");
        #[cfg(target_os = "android")]
        {
            Some(self.drafts.as_ref()?.parent()?.join(format!(
                "status-labels-{}-{suffix}.json",
                self.client.port()
            )))
        }
        #[cfg(not(target_os = "android"))]
        {
            Some(
                PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                    .join(crate::DATA_DIRECTORY)
                    .join("status-label-drafts")
                    .join(format!("{}-{suffix}.json", self.client.port())),
            )
        }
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
        let selected = cx.prompt_for_new_path(&download_directory(), Some(&name));
        let client = self.client.clone();
        let executor = self.executor.clone();
        Box::pin(async move {
            let destination = selected
                .await
                .map_err(|_| boardcraft_client::EditError::Transport)?
                .map_err(|_| boardcraft_client::EditError::Transport)?;
            let Some(destination) = destination else {
                return Ok(false);
            };
            executor
                .spawn(async move {
                    client
                        .save_account_entry(run_id, path, destination)
                        .map(|_| true)
                })
                .await
        })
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
        Box::pin(async move { work.await })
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
        Box::pin(async move { work.await })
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
        Box::pin(async move { work.await })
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
    let prefix = format!("cell-{actor}-{board}-");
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
        let Some(suffix) = name
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix))
            .and_then(|name| name.strip_suffix(".json"))
        else {
            continue;
        };
        let (Some(item), Some(column)) = (suffix.get(..36), suffix.get(37..)) else {
            continue;
        };
        if suffix.get(36..37) != Some("-") {
            continue;
        }
        let (Ok(item), Ok(column)) = (Uuid::parse_str(item), Uuid::parse_str(column)) else {
            continue;
        };
        if item.is_nil() || column.is_nil() || suffix != format!("{item}-{column}") {
            continue;
        }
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

    #[cfg(windows)]
    #[test]
    fn clipboard_html_offsets_address_utf8_fragment() {
        let fragment = "<b>é❤️</b>";
        let bytes = html_clipboard_bytes(fragment);
        let payload = std::str::from_utf8(&bytes).unwrap();
        let offset = |key: &str| -> usize {
            let start = payload.find(key).unwrap() + key.len();
            payload[start..start + 10].parse().unwrap()
        };
        let start = offset("StartFragment:");
        let end = offset("EndFragment:");
        assert_eq!(&bytes[start..end], fragment.as_bytes());
        assert_eq!(offset("EndHTML:"), bytes.len() - 1);
    }

    #[cfg(windows)]
    #[test]
    fn clipboard_dib_converts_a_pixel_and_rejects_invalid_data() {
        let mut dib = vec![0u8; 44];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&24u16.to_le_bytes());
        dib[40..44].copy_from_slice(&[0, 0, 255, 0]);
        let png = clipboard_dib_to_png(&dib).expect("valid one-pixel DIB");
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert!(clipboard_dib_to_png(b"invalid").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn clipboard_payloads_use_exact_lengths_and_reject_broken_fragments() {
        let png = include_bytes!("../../../web/assets/boardcraft-icon.png");
        let mut padded = png.to_vec();
        padded.extend_from_slice(&[0; 32]);
        assert_eq!(clipboard_png_length(&padded), Some(png.len()));
        assert!(clipboard_png_length(&png[..png.len() - 1]).is_none());
        assert!(clipboard_png_length(b"not a PNG").is_none());
        let prefix = "<html>é<body><!--StartFragment-->";
        let fragment = "<strong>Bold ❤️</strong> normal";
        let suffix = "<!--EndFragment--></body></html>\0";
        let template = "Version:0.9\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
        let start = template.len() + prefix.len();
        let header = format!(
            "Version:0.9\r\nStartFragment:{start:010}\r\nEndFragment:{:010}\r\n",
            start + fragment.len()
        );
        let payload = format!("{header}{prefix}{fragment}{suffix}");
        assert_eq!(
            clipboard_html_fragment(payload.as_bytes()).as_deref(),
            Some(fragment)
        );
        assert_eq!(
            clipboard_html_fragment(format!("{prefix}{fragment}{suffix}").as_bytes()).as_deref(),
            Some(fragment)
        );
        assert!(
            clipboard_html_fragment(
                b"StartFragment:99999\r\nEndFragment:999999\r\n<html>missing markers"
            )
            .is_none()
        );
        assert!(clipboard_html_fragment(b"StartFragment:9\r\nEndFragment:2\r\n").is_none());
    }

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
