//! Files are attachments, not editable scalar counts. This owner is shared by all shells.
use super::*;
use boardcraft_mobile_edit_client::{
    CellValue, ColumnKind, ColumnTable, FileEntry, FilePage, RemoveColumnFile, TypedCell,
    UploadColumnFile,
};
use gpui_kit::{
    AnyElement, Image, ImageFormat, ObjectFit, ScrollHandle, StyledImage, SvgRenderer,
    component::{Icon, button::ButtonVariants},
    img, rems,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const PAGE_SIZE: u32 = 50;
const MAX_PENDING: usize = 50;
const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
const STORAGE_ERROR: &str =
    "Keep this dialog open until the selected files are uploaded; draft storage is unavailable.";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingFile {
    id: Uuid,
    name: String,
    size: u64,
    // Only metadata crosses the draft-storage seam; never bytes, handles or paths.
    #[serde(skip)]
    selected: Option<session::SelectedFile>,
}

fn reselect(
    pending: &[PendingFile],
    files: Vec<session::SelectedFile>,
) -> Result<Vec<PendingFile>, &'static str> {
    if files.len() > MAX_PENDING {
        return Err("Select up to 50 files at a time. Your existing selection is retained.");
    }
    let mut reused = std::collections::HashSet::new();
    Ok(files
        .into_iter()
        .map(|file| {
            let id = pending
                .iter()
                .find(|entry| {
                    !reused.contains(&entry.id)
                        && entry.name == file.name()
                        && entry.size == file.size()
                })
                .map_or_else(Uuid::new_v4, |entry| entry.id);
            reused.insert(id);
            PendingFile {
                id,
                name: file.name().to_owned(),
                size: file.size(),
                selected: Some(file),
            }
        })
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Idle,
    Picking,
    Uploading,
    Removing,
    Preview,
}

/// The browser previews inert content only. This mirrors
/// `filePreviewPolicy.ts`: the content type wins, and because the wire keeps
/// most files as `application/octet-stream` the filename extension is the
/// normal fallback for text, databases and media.
const MAX_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
const TEXT_PREVIEW_BYTES: u64 = 1024 * 1024;
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 3.;
const ZOOM_STEP: f32 = 0.25;
const DATABASE_NOTE: &str = "Interactive database preview is available for board attachments. Download this private file to open it.";
const UNAVAILABLE_NOTE: &str =
    "Preview is unavailable for this file type. Download the original to open it.";
const TOO_LARGE_NOTE: &str =
    "This file is larger than the 20 MiB preview limit. Download the original to open it.";
const TEXT_LIMIT_NOTE: &str =
    "Text preview is limited to 1 MiB. Download the original to read the complete file.";
const NOT_UTF8_NOTE: &str = "This file is not UTF-8 text. Download the original to open it.";
const IMAGE_FAILED_NOTE: &str =
    "This image could not be displayed. Download the original to open it in another app.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreviewKind {
    Image,
    Pdf,
    Audio,
    Video,
    Database,
    Text,
    None,
}

/// What the preview needs before it can read bytes. Notes short-circuit the
/// read entirely; only text and images fetch the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadPlan {
    Note(&'static str),
    Read(PreviewKind),
}

/// One small preview body. The retained fetch/transport error stays on the
/// cell so an empty note is the only body while an error banner is shown.
#[derive(Clone, Debug, PartialEq)]
enum PreviewState {
    Loading,
    Image(Arc<Image>),
    Text(String),
    Note(String),
}

struct Preview {
    file: FileEntry,
    state: PreviewState,
}

fn normalize_content_type(value: &str) -> String {
    value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn is_preview_image(content_type: &str) -> bool {
    matches!(
        content_type,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/avif"
    )
}

fn is_preview_media(value: &str) -> Option<PreviewKind> {
    let kind = if value.starts_with("audio/") {
        PreviewKind::Audio
    } else if value.starts_with("video/") {
        PreviewKind::Video
    } else {
        return None;
    };
    let rest = value
        .split_once('/')
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    (!rest.is_empty()
        && rest
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '+' | '-')))
    .then_some(kind)
}

fn extension(name: &str) -> String {
    name.rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn preview_kind(content_type: &str, name: &str) -> PreviewKind {
    let kind = normalize_content_type(content_type);
    if is_preview_image(&kind) {
        return PreviewKind::Image;
    }
    if kind == "application/pdf" {
        return PreviewKind::Pdf;
    }
    if let Some(media) = is_preview_media(&kind) {
        return media;
    }
    let extension = extension(name);
    if matches!(
        kind.as_str(),
        "application/x-litedb" | "application/vnd.litedb"
    ) {
        return PreviewKind::Database;
    }
    if matches!(
        kind.as_str(),
        "text/plain"
            | "text/csv"
            | "text/tab-separated-values"
            | "text/markdown"
            | "text/x-markdown"
            | "application/json"
            | "application/xml"
            | "text/xml"
    ) {
        return PreviewKind::Text;
    }
    if !kind.is_empty() && kind != "application/octet-stream" {
        return PreviewKind::None;
    }
    if matches!(extension.as_str(), "db" | "litedb" | "lite" | "db3") {
        return PreviewKind::Database;
    }
    if matches!(
        extension.as_str(),
        "txt" | "csv" | "tsv" | "json" | "log" | "md" | "markdown" | "xml"
    ) {
        return PreviewKind::Text;
    }
    match extension.as_str() {
        "mp3" | "wav" | "ogg" | "m4a" => PreviewKind::Audio,
        "mp4" | "webm" | "mov" => PreviewKind::Video,
        "pdf" => PreviewKind::Pdf,
        _ => PreviewKind::None,
    }
}

/// Apply the size limits from metadata before any bytes are read.
fn preview_plan(content_type: &str, name: &str, size: u64) -> LoadPlan {
    if size > MAX_PREVIEW_BYTES {
        return LoadPlan::Note(TOO_LARGE_NOTE);
    }
    match preview_kind(content_type, name) {
        PreviewKind::Database => LoadPlan::Note(DATABASE_NOTE),
        PreviewKind::Pdf | PreviewKind::Audio | PreviewKind::Video | PreviewKind::None => {
            LoadPlan::Note(UNAVAILABLE_NOTE)
        }
        PreviewKind::Text if size > TEXT_PREVIEW_BYTES => LoadPlan::Note(TEXT_LIMIT_NOTE),
        kind @ (PreviewKind::Image | PreviewKind::Text) => LoadPlan::Read(kind),
    }
}

/// Only the gated image types with a local decoder are constructed.
fn image_format(content_type: &str) -> Option<ImageFormat> {
    match content_type {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" => Some(ImageFormat::Jpeg),
        "image/gif" => Some(ImageFormat::Gif),
        "image/webp" => Some(ImageFormat::Webp),
        "image/bmp" => Some(ImageFormat::Bmp),
        // `ImageFormat` has no AVIF decoder; the image failure note is shown.
        _ => None,
    }
}

fn loaded_preview(
    kind: PreviewKind,
    content_type: &str,
    bytes: Vec<u8>,
    svg: SvgRenderer,
) -> PreviewState {
    match kind {
        PreviewKind::Text => {
            if bytes.len() as u64 > TEXT_PREVIEW_BYTES {
                return PreviewState::Note(TEXT_LIMIT_NOTE.into());
            }
            match String::from_utf8(bytes) {
                Ok(text) => PreviewState::Text(text),
                Err(_) => PreviewState::Note(NOT_UTF8_NOTE.into()),
            }
        }
        PreviewKind::Image => {
            if bytes.len() as u64 > MAX_PREVIEW_BYTES {
                return PreviewState::Note(TOO_LARGE_NOTE.into());
            }
            let Some(format) = image_format(content_type) else {
                return PreviewState::Note(IMAGE_FAILED_NOTE.into());
            };
            let image = Image::from_bytes(format, bytes);
            if image.to_image_data(svg).is_ok() {
                PreviewState::Image(Arc::new(image))
            } else {
                PreviewState::Note(IMAGE_FAILED_NOTE.into())
            }
        }
        _ => PreviewState::Note(UNAVAILABLE_NOTE.into()),
    }
}

fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    }
}

fn zoom_out(zoom: f32) -> f32 {
    (zoom - ZOOM_STEP).max(MIN_ZOOM)
}

fn zoom_in(zoom: f32) -> f32 {
    (zoom + ZOOM_STEP).min(MAX_ZOOM)
}

fn format_zoom(zoom: f32) -> String {
    format!("{}%", (zoom * 100.).round() as u32)
}

pub(super) enum FilesEvent {
    Changed,
    AccessLost(EditError),
}
impl EventEmitter<FilesEvent> for FilesCell {}

pub(super) struct FilesCell {
    binding: session::Session,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    title: String,
    name: String,
    count: u64,
    available: bool,
    editable: bool,
    blocked: bool,
    presentation: UiPresentation,
    focus: FocusHandle,
    open: bool,
    work: Work,
    loading: bool,
    generation: u64,
    offset: u32,
    page: Option<FilePage>,
    preview: Option<Preview>,
    zoom: f32,
    downloading: bool,
    error: Option<String>,
    pending_files: Vec<PendingFile>,
    key: String,
    loaded: bool,
    stored: Option<String>,
    wanted: Option<String>,
    storing: bool,
    storage_failed: bool,
    scroll: ScrollHandle,
    request: Option<Task<()>>,
    reader: Option<Task<()>>,
    download_request: Option<Task<()>>,
    storage: Option<Task<()>>,
    _focus_events: Vec<Subscription>,
}

impl FilesCell {
    #[expect(
        clippy::too_many_arguments,
        reason = "Initializes explicit cell identity, display context and GPUI focus ownership"
    )]
    pub(super) fn new(
        binding: session::Session,
        actor: Uuid,
        board: Uuid,
        accepted: &TypedCell,
        title: &str,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let owner = cx.weak_entity();
        let focused = w.on_focus_in(&focus, cx, move |_, cx| {
            let _ = owner.update(cx, |_, cx| cx.notify());
        });
        let owner = cx.weak_entity();
        let blurred = w.on_focus_out(&focus, cx, move |_, _, cx| {
            let _ = owner.update(cx, |_, cx| cx.notify());
        });
        Self {
            binding,
            board,
            column: accepted.column_id,
            item: accepted.item_id,
            title: title.into(),
            name: name.into(),
            count: match accepted.value {
                CellValue::Files(count) => count,
                _ => 0,
            },
            available: true,
            editable: false,
            blocked: false,
            presentation: UiPresentation::default(),
            focus,
            open: false,
            work: Work::Idle,
            loading: false,
            generation: 0,
            offset: 0,
            page: None,
            preview: None,
            zoom: 1.,
            downloading: false,
            error: None,
            pending_files: Vec::new(),
            key: format!(
                "column-files:{actor}:{board}:{}:{}",
                accepted.column_id, accepted.item_id
            ),
            loaded: false,
            stored: None,
            wanted: None,
            storing: false,
            storage_failed: false,
            scroll: ScrollHandle::new(),
            request: None,
            reader: None,
            download_request: None,
            storage: None,
            _focus_events: vec![focused, blurred],
        }
    }
    pub(super) fn sync(
        &mut self,
        accepted: &TypedCell,
        title: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        if let CellValue::Files(count) = accepted.value {
            self.count = count;
        }
        self.available = true;
        self.title = title.into();
        self.name = name.into();
        cx.notify();
    }
    pub(super) fn configure(
        &mut self,
        presentation: UiPresentation,
        editable: bool,
        blocked: bool,
        cx: &mut Context<Self>,
    ) {
        self.presentation = presentation;
        self.editable = editable;
        self.blocked = blocked;
        cx.notify();
    }
    pub(super) fn pending(&self) -> bool {
        self.work != Work::Idle || self.storing
    }
    pub(super) fn has_work(&self) -> bool {
        self.open || self.pending()
    }
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
    fn fail(&mut self, error: EditError, cx: &mut Context<Self>) {
        self.error = Some(
            match error {
                EditError::Conflict => {
                    "This item or column changed. Reload files, then retry your retained selection."
                }
                EditError::InvalidDraft => {
                    "The file was rejected. Use a file of up to 10 MiB and try again."
                }
                EditError::Missing => {
                    "This file, item or column is unavailable. Your pending selection is retained."
                }
                EditError::PermissionDenied => {
                    "You no longer have permission to change these files."
                }
                EditError::SessionRejected => {
                    "Your session has ended. Your pending selection is retained."
                }
                EditError::Transport => {
                    "The server could not be reached. Retry when the connection is restored."
                }
                _ => "The files could not be loaded or changed. Check your connection and retry.",
            }
            .into(),
        );
        if matches!(
            error,
            EditError::PermissionDenied | EditError::SessionRejected
        ) {
            cx.emit(FilesEvent::AccessLost(error));
        }
    }
    fn open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.open || self.blocked || !self.available {
            return;
        }
        self.open = true;
        self.offset = 0;
        self.preview = None;
        self.error = None;
        self.load(w, cx);
        if !self.loaded {
            self.recover(w, cx);
        }
        let owner = cx.weak_entity();
        w.open_dialog(cx, move |dialog, w, cx| {
            let close = owner.clone();
            let cancel = owner.clone();
            let Some((title, busy, content)) = owner
                .update(cx, |cell, cx| {
                    let title = cell.preview.as_ref().map_or_else(
                        || format!("{} · Files", cell.title),
                        |preview| preview.file.name.clone(),
                    );
                    (title, cell.pending(), cell.render_manager(w, cx))
                })
                .ok()
            else {
                return dialog;
            };
            let touch = owner
                .read_with(cx, |cell, _| cell.presentation.is_touch())
                .unwrap_or(false);
            let width = (w.viewport_size().width - w.rem_size() * if touch { 2. } else { 6.25 })
                .min(w.rem_size() * 73.75)
                .max(w.rem_size() * 16.);
            dialog
                .title(
                    div()
                        .w_full()
                        .pb_4()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(title),
                )
                .width(width)
                .centered()
                .p_6()
                .close_button(!busy)
                .overlay_closable(false)
                .keyboard(!busy)
                .child(content)
                .on_cancel(move |_, w, cx| {
                    let _ = cancel.update(cx, |cell, cx| cell.cancel(w, cx));
                    false
                })
                .on_close(move |_, w, cx| {
                    let _ = close.update(cx, |cell, cx| {
                        cell.open = false;
                        cell.preview = None;
                        cell.zoom = 1.;
                        cell.focus.focus(w, cx);
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }
    pub(super) fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return false;
        }
        if self.pending() {
            return true;
        }
        if self.preview.take().is_some() {
            cx.notify();
            return true;
        }
        self.open = false;
        self.reader = None;
        self.generation += 1;
        w.close_dialog(cx);
        self.focus.focus(w, cx);
        cx.notify();
        true
    }
    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.work != Work::Idle {
            return;
        }
        self.loading = true;
        self.generation += 1;
        let generation = self.generation;
        let (binding, board, column, item, offset, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            self.offset,
            cx.background_executor().clone(),
        );
        self.reader = Some(cx.spawn_in(w, async move |cell, cx| {
            let result =
                session::read_files(&binding, board, column, item, offset, &executor).await;
            let _ = cell.update_in(cx, |cell, _, cx| {
                if cell.generation != generation {
                    return;
                }
                cell.loading = false;
                match result {
                    Ok(page) => {
                        cell.count = page.total_count;
                        cell.page = Some(page);
                        cell.error = None;
                    }
                    Err(error) => cell.fail(error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn recover(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (binding, key) = (self.binding.clone(), self.key.clone());
        self.storage = Some(cx.spawn_in(w, async move |cell, cx| {
            let read = binding.read_cell_draft(key).await;
            let _ = cell.update_in(cx, |cell, _, cx| {
                cell.loaded = true;
                match read {
                    Ok(raw) => {
                        cell.stored = raw.clone(); cell.wanted = raw.clone();
                        match raw.as_deref().map(serde_json::from_str::<Vec<PendingFile>>).transpose() {
                            Ok(Some(mut pending)) => { pending.truncate(MAX_PENDING); cell.pending_files = pending; }
                            Ok(None) => (),
                            Err(_) => { cell.storage_failed = true; cell.error = Some("The saved file selection could not be read. Its stored contents have been kept.".into()); }
                        }
                    }
                    Err(()) => { cell.storage_failed = true; cell.error = Some(STORAGE_ERROR.into()); }
                }
                cx.notify();
            });
        }));
    }
    fn retain(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.wanted = if self.pending_files.is_empty() {
            None
        } else {
            serde_json::to_string(&self.pending_files).ok()
        };
        self.pump_storage(w, cx);
        if self.storage_failed {
            self.error = Some(STORAGE_ERROR.into());
        }
    }
    fn pump_storage(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.loaded || self.storing || self.storage_failed || self.stored == self.wanted {
            return;
        }
        self.storing = true;
        let (binding, key, expected, wanted) = (
            self.binding.clone(),
            self.key.clone(),
            self.stored.clone(),
            self.wanted.clone(),
        );
        self.storage = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = binding
                .update_cell_draft(key, expected, wanted.clone())
                .await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.storing = false;
                if result == Ok(true) {
                    cell.stored = wanted;
                    cell.pump_storage(w, cx);
                } else {
                    cell.storage_failed = true;
                    cell.error = Some(STORAGE_ERROR.into());
                }
                cx.notify();
            });
        }));
    }
    fn pick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending() || !self.editable || !self.loaded || !self.available {
            return;
        }
        // Start synchronously in the activation callback: browsers require user activation.
        let picked = self.binding.pick_column_files(cx);
        self.work = Work::Picking;
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let picked = picked.await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.work = Work::Idle;
                match picked {
                    Ok(Some(files)) => match reselect(&cell.pending_files, files) {
                        Ok(next) => {
                            cell.pending_files = next;
                            cell.error = None;
                            cell.retain(w, cx);
                        }
                        Err(error) => cell.error = Some(error.into()),
                    },
                    Ok(None) => (),
                    Err(error) => cell.error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn upload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending()
            || !self.editable
            || !self.available
            || self.pending_files.is_empty()
            || self
                .pending_files
                .iter()
                .any(|file| file.selected.is_none())
        {
            return;
        }
        self.work = Work::Uploading;
        self.error = None;
        self.reader = None;
        self.generation += 1;
        self.loading = false;
        let files = self.pending_files.clone();
        let (binding, board, column, item, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            for selected in files {
                if selected.size > MAX_FILE_BYTES {
                    let _ = cell.update_in(cx, |cell, _, cx| { cell.error = Some(format!("{} exceeds the 10 MiB file limit. Your remaining selection is retained.", selected.name)); cx.notify(); });
                    break;
                }
                // Read current revisions before *each* independent upload, including retries.
                let current = match session::read_files(&binding, board, column, item, 0, &executor).await {
                    Ok(current) => current,
                    Err(error) => { let _ = cell.update_in(cx, |cell, _, cx| cell.fail(error, cx)); break; }
                };
                let bytes = match selected.selected.as_ref().expect("ready selection").read().await {
                    Ok(bytes) if bytes.len() as u64 == selected.size && bytes.len() as u64 <= MAX_FILE_BYTES => bytes,
                    Ok(_) => { let _ = cell.update_in(cx, |cell, _, cx| { cell.error = Some("A selected file changed or exceeds 10 MiB. Reselect it before uploading.".into()); cx.notify(); }); break; }
                    Err(error) => { let _ = cell.update_in(cx, |cell, _, cx| { cell.error = Some(error); cx.notify(); }); break; }
                };
                let input = UploadColumnFile::new(selected.id, selected.name, bytes, current.item_revision, current.column_revision);
                match session::upload_file(&binding, board, column, item, input, &executor).await {
                    Ok(_) => {
                        if cell.update_in(cx, |cell, w, cx| {
                            cell.pending_files.retain(|file| file.id != selected.id);
                            cell.retain(w, cx);
                            cx.emit(FilesEvent::Changed);
                            cx.notify();
                        }).is_err() { return; }
                    }
                    Err(error) => { let _ = cell.update_in(cx, |cell, _, cx| cell.fail(error, cx)); break; }
                }
            }
            // A failed file must not erase earlier commits or the remaining selection.
            let refreshed = session::read_files(&binding, board, column, item, 0, &executor).await;
            let _ = cell.update_in(cx, |cell, _, cx| {
                cell.work = Work::Idle; cell.offset = 0;
                match refreshed {
                    Ok(page) => { cell.count = page.total_count; cell.page = Some(page); }
                    Err(error) if cell.error.is_none() => cell.fail(error, cx),
                    Err(_) => (),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn remove(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending()
            || !self.editable
            || !self.available
            || !self.page.as_ref().is_some_and(|page| {
                page.files
                    .iter()
                    .any(|file| file.id == id && file.can_remove)
            })
        {
            return;
        }
        self.work = Work::Removing;
        self.error = None;
        self.reader = None;
        self.loading = false;
        self.generation += 1;
        let (binding, board, column, item, offset, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            self.offset,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = async {
                let page =
                    session::read_files(&binding, board, column, item, offset, &executor).await?;
                let input = RemoveColumnFile::new(page.item_revision, page.column_revision);
                session::remove_file(&binding, board, column, item, id, input, &executor).await
            }
            .await;
            let refreshed =
                session::read_files(&binding, board, column, item, offset, &executor).await;
            let _ = cell.update_in(cx, |cell, _, cx| {
                cell.work = Work::Idle;
                match result {
                    Ok(()) => cx.emit(FilesEvent::Changed),
                    Err(error) => cell.fail(error, cx),
                }
                match refreshed {
                    Ok(page) => {
                        cell.count = page.total_count;
                        cell.page = Some(page);
                    }
                    Err(error) if cell.error.is_none() => cell.fail(error, cx),
                    Err(_) => (),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn preview(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending() {
            return;
        }
        let Some(file) = self
            .page
            .as_ref()
            .and_then(|page| page.files.iter().find(|file| file.id == id))
            .cloned()
        else {
            return;
        };
        self.error = None;
        self.zoom = 1.;
        let kind = match preview_plan(&file.content_type, &file.name, file.size) {
            LoadPlan::Note(note) => {
                self.preview = Some(Preview {
                    file,
                    state: PreviewState::Note(note.into()),
                });
                self.work = Work::Idle;
                cx.notify();
                return;
            }
            LoadPlan::Read(kind) => kind,
        };
        let content_type = normalize_content_type(&file.content_type);
        self.preview = Some(Preview {
            file,
            state: PreviewState::Loading,
        });
        self.work = Work::Preview;
        let svg = cx.svg_renderer();
        let (binding, board, column, item, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let bytes = session::read_file(&binding, board, column, item, id, &executor).await;
            let _ = cell.update_in(cx, |cell, _, cx| {
                cell.work = Work::Idle;
                if !cell
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.file.id == id)
                {
                    cx.notify();
                    return;
                }
                match bytes {
                    Ok(bytes) => {
                        let state = loaded_preview(kind, &content_type, bytes, svg);
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = state;
                        }
                    }
                    Err(error) => {
                        // The reference clears the loaded body and keeps the
                        // error banner plus Retry; an empty note is no body.
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = PreviewState::Note(String::new());
                        }
                        cell.fail(error, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn download(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.downloading {
            return;
        }
        let Some(file) = self.preview.as_ref().map(|preview| preview.file.clone()) else {
            return;
        };
        self.downloading = true;
        self.error = None;
        let (binding, board, column, item, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            cx.background_executor().clone(),
        );
        self.download_request = Some(cx.spawn_in(w, async move |cell, cx| {
            let bytes = session::read_file(&binding, board, column, item, file.id, &executor).await;
            let download = match bytes {
                Ok(bytes) => {
                    session::FileDownload::new(file.name.clone(), file.content_type.clone(), bytes)
                }
                Err(error) => {
                    let _ = cell.update_in(cx, |cell, _, cx| {
                        cell.downloading = false;
                        cell.fail(error, cx);
                        cx.notify();
                    });
                    return;
                }
            };
            let saving = cell
                .update_in(cx, |cell, _, cx| cell.binding.save_download(cx, download))
                .ok();
            let Some(saving) = saving else {
                return;
            };
            let result = saving.await;
            let _ = cell.update_in(cx, |cell, _, cx| {
                cell.downloading = false;
                if let Err(error) = result {
                    cell.error = Some(error);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn render_manager(&self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.pending();
        let touch = self.presentation.is_touch();
        let mut body = div()
            .id("column-files-dialog")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w_0()
            .max_h((w.viewport_size().height - w.rem_size() * 10.).max(w.rem_size() * 8.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.name.clone()),
            );
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .id("column-files-error")
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .test_support()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if let Some(preview) = &self.preview {
            let id = preview.file.id;
            let files = self
                .page
                .as_ref()
                .map_or(&[][..], |page| page.files.as_slice());
            let ix = files.iter().position(|file| file.id == id).unwrap_or(0);
            let previous = ix
                .checked_sub(1)
                .and_then(|ix| files.get(ix))
                .map(|file| file.id);
            let next = files.get(ix + 1).map(|file| file.id);
            let image = matches!(preview.state, PreviewState::Image(_));
            let text = matches!(preview.state, PreviewState::Text(_));
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("column-file-preview-position")
                            .role(Role::Status)
                            .aria_label(format!(
                                "{} of {} · {}",
                                ix + 1,
                                files.len(),
                                format_file_size(preview.file.size)
                            ))
                            .test_support()
                            .flex_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} of {} · {}",
                                ix + 1,
                                files.len(),
                                format_file_size(preview.file.size)
                            )),
                    )
                    .child(
                        Button::new("column-file-preview-download")
                            .label("Download")
                            .icon(gpui_kit::assets::IconName::Download)
                            .disabled(self.downloading)
                            .on_click(cx.listener(|cell, _, w, cx| cell.download(w, cx))),
                    )
                    .when(image, |toolbar| {
                        toolbar
                            .child(
                                Button::new("column-file-preview-zoom-out")
                                    .label("−")
                                    .accessibility_label("Zoom out")
                                    .disabled(busy || self.zoom <= MIN_ZOOM)
                                    .on_click(cx.listener(|cell, _, _, cx| {
                                        cell.zoom = zoom_out(cell.zoom);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("column-file-preview-zoom-reset")
                                    .label(format_zoom(self.zoom))
                                    .accessibility_label("Reset image zoom")
                                    .disabled(busy)
                                    .on_click(cx.listener(|cell, _, _, cx| {
                                        cell.zoom = 1.;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("column-file-preview-zoom-in")
                                    .label("+")
                                    .accessibility_label("Zoom in")
                                    .disabled(busy || self.zoom >= MAX_ZOOM)
                                    .on_click(cx.listener(|cell, _, _, cx| {
                                        cell.zoom = zoom_in(cell.zoom);
                                        cx.notify();
                                    })),
                            )
                    })
                    .when(files.len() > 1, |toolbar| {
                        toolbar
                            .child(
                                Button::new("column-file-preview-previous")
                                    .label("Previous file")
                                    .disabled(busy || previous.is_none())
                                    .on_click(cx.listener(move |cell, _, w, cx| {
                                        if let Some(id) = previous {
                                            cell.preview(id, w, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("column-file-preview-next")
                                    .label("Next file")
                                    .disabled(busy || next.is_none())
                                    .on_click(cx.listener(move |cell, _, w, cx| {
                                        if let Some(id) = next {
                                            cell.preview(id, w, cx);
                                        }
                                    })),
                            )
                    })
                    .child(
                        Button::new("column-file-preview-retry")
                            .label("Reload preview")
                            .disabled(busy)
                            .on_click(cx.listener(move |cell, _, w, cx| cell.preview(id, w, cx))),
                    )
                    .child(
                        Button::new("column-files-back")
                            .label("Back to files")
                            .disabled(busy)
                            .on_click(cx.listener(|cell, _, _, cx| {
                                cell.preview = None;
                                cell.error = None;
                                cell.zoom = 1.;
                                cx.notify();
                            })),
                    ),
            );
            let content = match &preview.state {
                PreviewState::Loading => div()
                    .id("column-file-preview-loading")
                    .role(Role::Status)
                    .test_support()
                    .child("Loading file preview…")
                    .into_any_element(),
                PreviewState::Text(text) => div()
                    .id("column-file-preview-text")
                    .test_support()
                    .w_full()
                    .whitespace_normal()
                    .child(text.clone())
                    .into_any_element(),
                // An empty note is the reference's cleared body next to an
                // error banner, so it renders no extra element.
                PreviewState::Note(note) if note.is_empty() => div().into_any_element(),
                PreviewState::Note(note) => div()
                    .id("column-file-preview-note")
                    .role(Role::Status)
                    .aria_label(note.clone())
                    .test_support()
                    .child(note.clone())
                    .into_any_element(),
                PreviewState::Image(image) => {
                    let zoom = self.zoom;
                    let image = img(image.clone()).object_fit(ObjectFit::Contain);
                    let image = if (zoom - 1.).abs() < f32::EPSILON {
                        image.max_w_full().max_h_full()
                    } else {
                        // A container-relative box in both axes: `Contain` then
                        // scales the picture and the dialog scrolls, like the
                        // reference's `width: <zoom>%` with no max size.
                        image
                            .w(gpui_kit::relative(zoom))
                            .h(gpui_kit::relative(zoom))
                    };
                    image
                        .id("column-file-preview-image")
                        .test_support()
                        // A column flex item shrinks to the content height by
                        // default, which clamped 150%+ back to 125% on desktop.
                        .flex_shrink_0()
                        .into_any_element()
                }
            };
            body = body.child(
                div()
                    .id("column-file-preview-content")
                    .test_support()
                    .w_full()
                    .h((w.viewport_size().height * 0.65)
                        .min(gpui_kit::px(620.))
                        .max(gpui_kit::px(220.)))
                    .p_4()
                    .overflow_y_scroll()
                    .overflow_x_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .when(text, |content| content.items_stretch().justify_start())
                    .child(content),
            );
            return body.into_any_element();
        }
        if self.loading {
            body = body.child(
                div()
                    .id("column-files-loading")
                    .role(Role::Status)
                    .test_support()
                    .child("Loading files…"),
            );
        }
        if let Some(page) = &self.page {
            body = body.child(
                div()
                    .id("column-files-total")
                    .role(Role::Status)
                    .aria_label(format!("{} files in this column", page.total_count))
                    .test_support()
                    .child(format!("{} files in this column", page.total_count)),
            );
            for file in &page.files {
                let id = file.id;
                body = body.child(
                    div()
                        .id(key(format!("column-file-{id}")))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_3()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .when(touch, |row| row.flex_wrap())
                        .child(Icon::new(IconName::File).text_color(cx.theme().muted_foreground))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    Button::new(key(format!("column-file-preview-{id}")))
                                        .label(file.name.clone())
                                        .disabled(busy)
                                        .self_start()
                                        .max_w_full()
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(move |cell, _, w, cx| {
                                            cell.preview(id, w, cx)
                                        })),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} KiB",
                                            ((file.size as f64 / 1024.).round() as u64).max(1)
                                        )),
                                ),
                        )
                        .child(
                            Button::new(key(format!("column-file-remove-{id}")))
                                .label(if file.post_id.is_some() {
                                    "Remove from column"
                                } else {
                                    "Delete file"
                                })
                                .disabled(
                                    busy || !self.editable || !file.can_remove || !self.available,
                                )
                                .when(touch, |button| button.min_h(rems(2.75)))
                                .on_click(
                                    cx.listener(move |cell, _, w, cx| cell.remove(id, w, cx)),
                                ),
                        ),
                );
            }
            if page.total_count == 0 {
                body = body.child(
                    div()
                        .id("column-files-empty")
                        .role(Role::Status)
                        .test_support()
                        .py_4()
                        .child("No files in this cell. Upload files to this column."),
                );
            }
        }
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .mt_1()
                .child(
                    Button::new("column-files-previous")
                        .label("Previous files")
                        .disabled(self.offset == 0 || self.loading || busy)
                        .when(touch, |button| button.min_h(rems(2.75)))
                        .on_click(cx.listener(|cell, _, w, cx| {
                            cell.offset = cell.offset.saturating_sub(PAGE_SIZE);
                            cell.load(w, cx);
                        })),
                )
                .child(
                    Button::new("column-files-next")
                        .label("Next files")
                        .disabled(
                            !self.page.as_ref().is_some_and(|page| page.has_more)
                                || self.loading
                                || busy,
                        )
                        .when(touch, |button| button.min_h(rems(2.75)))
                        .on_click(cx.listener(|cell, _, w, cx| {
                            cell.offset = cell.offset.saturating_add(PAGE_SIZE);
                            cell.load(w, cx);
                        })),
                )
                .child(
                    Button::new("column-files-reload")
                        .label("Reload files")
                        .disabled(busy)
                        .when(touch, |button| button.min_h(rems(2.75)))
                        .on_click(cx.listener(|cell, _, w, cx| cell.load(w, cx))),
                ),
        );
        if self.editable && self.available {
            let mut upload = div().id("column-files-upload").test_support().mt_3().p_4().flex().flex_col().gap_2().border_1().border_dashed().border_color(cx.theme().border).rounded_md().bg(cx.theme().muted)
                .child(Button::new("column-files-select").label(if self.work == Work::Picking { "Selecting files…" } else { "Select files for this column" }).accessibility_label("Select files for this column").disabled(busy || !self.loaded)
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(|cell, _, w, cx| cell.pick(w, cx))))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Up to 10 MiB per file. Each completed file is saved independently; remaining selections are retained for retry."));
            for file in &self.pending_files {
                upload = upload.child(
                    div()
                        .id(key(format!("column-file-pending-{}", file.id)))
                        .test_support()
                        .text_xs()
                        .child(format!(
                            "{} · {}",
                            file.name,
                            if file.selected.is_some() {
                                "Ready to upload"
                            } else {
                                "Reselect this file after reload"
                            }
                        )),
                );
            }
            upload = upload.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("column-files-upload-selected")
                            .label(if self.work == Work::Uploading {
                                "Uploading…"
                            } else {
                                "Upload selected files"
                            })
                            .disabled(
                                busy || self.pending_files.is_empty()
                                    || self
                                        .pending_files
                                        .iter()
                                        .any(|file| file.selected.is_none()),
                            )
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.upload(w, cx))),
                    )
                    .child(
                        Button::new("column-files-discard")
                            .label("Discard pending selection")
                            .disabled(busy || self.pending_files.is_empty())
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| {
                                cell.pending_files.clear();
                                cell.retain(w, cx);
                                cx.notify();
                            })),
                    ),
            );
            body = body.child(upload);
        }
        body.into_any_element()
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, test::TestWindowExt};
    use std::cell::Cell;

    fn selected(name: &str, size: u64) -> session::SelectedFile {
        session::SelectedFile::new(name.into(), size, move || {
            Box::pin(async move { Ok(vec![b'x'; size as usize]) })
        })
    }
    fn snapshot() -> ColumnTable {
        let mut read = super::super::columns::tests::snapshot(240);
        read.columns[1].kind = ColumnKind::Files;
        read.columns[1].title = "Files".into();
        for cell in &mut read.cells {
            cell.value = CellValue::Files(0);
        }
        read
    }
    fn ids() -> (Uuid, Uuid) {
        (Uuid::from_u128(501), Uuid::from_u128(59))
    }
    fn trigger() -> String {
        format!("files-cell-{}-{}", ids().0, ids().1)
    }
    fn page(total: u64, removable: bool) -> FilePage {
        FilePage::new(
            Uuid::from_u128(201),
            ids().0,
            ids().1,
            1,
            1,
            total,
            vec![FileEntry::new(
                Uuid::from_u128(901),
                "proof.txt".into(),
                96,
                "application/octet-stream".into(),
                Uuid::from_u128(700),
                "2026-11-30T00:00:00Z".into(),
                None,
                removable,
            )],
            total > 50,
            0,
        )
    }
    fn page_of(name: &str, size: u64, content_type: &str) -> FilePage {
        FilePage::new(
            Uuid::from_u128(201),
            ids().0,
            ids().1,
            1,
            1,
            1,
            vec![FileEntry::new(
                Uuid::from_u128(901),
                name.into(),
                size,
                content_type.into(),
                Uuid::from_u128(700),
                "2026-11-30T00:00:00Z".into(),
                None,
                true,
            )],
            false,
            0,
        )
    }

    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0x60, 0xf8, 0x5f, 0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn files_selection_reuses_each_metadata_id_once_and_never_journals_bytes() {
        let first = reselect(&[], vec![selected("same.txt", 3), selected("same.txt", 3)]).unwrap();
        assert_ne!(first[0].id, first[1].id);
        let raw = serde_json::to_string(&first).unwrap();
        let wire: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(wire[0].as_object().unwrap().len(), 3);
        assert!(wire[0].get("selected").is_none());
        let recovered: Vec<PendingFile> = serde_json::from_str(&raw).unwrap();
        assert!(recovered.iter().all(|entry| entry.selected.is_none()));
        let reselected = reselect(
            &recovered,
            vec![
                selected("same.txt", 3),
                selected("same.txt", 3),
                selected("same.txt", 3),
            ],
        )
        .unwrap();
        assert_eq!(reselected[0].id, first[0].id);
        assert_eq!(reselected[1].id, first[1].id);
        assert!(!first.iter().any(|entry| entry.id == reselected[2].id));
        assert!(reselected.iter().all(|entry| entry.selected.is_some()));
        let changed = reselect(&recovered, vec![selected("same.txt", 4)]).unwrap();
        assert!(!first.iter().any(|entry| entry.id == changed[0].id));
    }

    #[test]
    fn files_selection_over_fifty_retains_previous_selection() {
        let retained = reselect(&[], vec![selected("keep.txt", 3)]).unwrap();
        let id = retained[0].id;
        assert!(
            reselect(
                &retained,
                (0..51).map(|_| selected("too-many.txt", 3)).collect()
            )
            .is_err()
        );
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[0].id, id);
    }

    #[gpui_kit::test]
    fn files_reloaded_metadata_requires_reselection_and_never_reads_or_uploads_automatically(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let reads = Rc::new(Cell::new(0));
        let read_count = reads.clone();
        let selected = session::SelectedFile::new("proof.txt".into(), 96, move || {
            read_count.set(read_count.get() + 1);
            Box::pin(async { Ok(vec![b'x'; 96]) })
        });
        let staged = reselect(&[], vec![selected]).unwrap();
        let id = staged[0].id;
        let metadata = serde_json::to_string(&staged).unwrap();
        let recovered: Vec<PendingFile> = serde_json::from_str(&metadata).unwrap();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut read = snapshot();
                read.cells[0].value = CellValue::Files(1);
                table.accept_columns(read, w, cx);
            });
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.loaded = true;
                cell.stored = Some(metadata.clone());
                cell.wanted = Some(metadata.clone());
                cell.pending_files = recovered;
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(trigger()).label(), Some("Files for Ink: 1 files"));
            w.click(trigger(), cx);
            assert_eq!(
                w.find("column-files-upload-selected").disabled(),
                Some(true)
            );
            assert_eq!(cell.read(cx).pending_files[0].id, id);
            assert!(cell.read(cx).pending_files[0].selected.is_none());
            w.click("column-files-upload-selected", cx);
            assert_eq!(cell.read(cx).work, Work::Idle);
            assert_eq!(reads.get(), 0);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            assert_eq!(reads.get(), 0);
            assert_eq!(cell.read(cx).count, 1);
            assert_eq!(cell.read(cx).pending_files[0].id, id);
            w.click("column-files-discard", cx);
            assert!(cell.read(cx).pending_files.is_empty());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_picker_paths_apply_files_name_and_standard_width(cx: &mut TestAppContext) {
        let (window, _) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("add-column-g-a", cx);
            w.input("files", cx);
            w.click("choose-files-column", cx);
            assert_eq!(w.find("column-name").value(), Some("Files"));
            assert_eq!(w.find("column-width").value(), Some("160"));
            w.click("column-change-type", cx);
            w.click("column-search", cx);
            w.input("files", cx);
            w.click("choose-files-column", cx);
            assert_eq!(
                w.find("column-change-type").label(),
                Some("Files · Change type")
            );
            w.click("column-cancel", cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_readonly_count_opens_manager_without_upload_controls_and_reload_recovers(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::tests::visit_titles(cx, false, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            w.activate_window();
            let mut read = snapshot();
            read.cells[0].value = CellValue::Files(2);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            assert_eq!(w.find(trigger()).label(), Some("Files for Ink: 2 files"));
            w.click(trigger(), cx);
            assert!(w.find("column-files-dialog").visible());
            assert!(w.try_find("column-files-upload").is_none());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("column-files-error").visible());
            w.click("column-files-reload", cx);
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.reader = None;
                cell.loading = false;
                cell.page = Some(page(1, true));
                cell.error = None;
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("column-files-total").label(),
                Some("1 files in this column")
            );
            assert_eq!(
                w.find(format!("column-file-remove-{}", Uuid::from_u128(901)))
                    .disabled(),
                Some(true)
            );
            assert!(w.try_find("column-files-upload").is_none());
            w.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("column-files-dialog").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_picker_starts_on_click_reads_lazily_locks_close_and_retains_failed_upload(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let picks = Rc::new(Cell::new(0));
        let reads = Rc::new(Cell::new(0));
        let (send, receive) = futures::channel::oneshot::channel();
        let receive = Rc::new(RefCell::new(Some(receive)));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let calls = picks.clone();
                table.binding = session::Session::unavailable().with_file_picker(move |_| {
                    calls.set(calls.get() + 1);
                    let receive = receive.borrow_mut().take().expect("one picker gesture");
                    Box::pin(async move { receive.await.map_err(|_| "Picker closed".to_owned())? })
                });
                table.accept_columns(snapshot(), w, cx);
            });
            w.render_frame(cx);
            assert!(
                w.find(trigger()).visible(),
                "The empty cell keeps its hit target before hover"
            );
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("column-files-select", cx);
            assert_eq!(picks.get(), 1);
            w.click("column-files-select", cx);
            assert_eq!(picks.get(), 1);
            w.press("escape", cx);
            assert!(w.find("column-files-dialog").visible());
            assert_eq!(
                w.find("column-files-upload-selected").disabled(),
                Some(true)
            );
        })
        .unwrap();
        let read_count = reads.clone();
        send.send(Ok(Some(vec![session::SelectedFile::new(
            "retained.txt".into(),
            3,
            move || {
                read_count.set(read_count.get() + 1);
                Box::pin(async { Ok(b"abc".to_vec()) })
            },
        )])))
        .unwrap_or_else(|_| panic!("picker receiver must be retained"));
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.files[&ids()].clone());
        let id = cx.update(|cx| cell.read(cx).pending_files[0].id);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(reads.get(), 0);
            assert_eq!(cell.read(cx).pending_files[0].id, id);
            w.click("column-files-upload-selected", cx);
            w.click("column-files-upload-selected", cx);
            assert_eq!(cell.read(cx).work, Work::Uploading);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("column-files-error").visible());
            assert_eq!(cell.read(cx).pending_files[0].id, id);
            // No bytes read when the required revision read failed.
            assert_eq!(reads.get(), 0);
            assert_eq!(cell.read(cx).pending_files.len(), 1);
            w.click("column-files-discard", cx);
            assert!(cell.read(cx).pending_files.is_empty());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_failed_post_retains_ready_selection_and_retries_only_on_explicit_upload(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let writes = Rc::new(Cell::new(0));
        let reads = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let read_count = reads.clone();
                table.binding = session::Session::with_file_fixture_for_tests(
                    table.read.clone(),
                    page(1, true),
                    writes.clone(),
                )
                .with_file_picker(move |_| {
                    let read_count = read_count.clone();
                    Box::pin(async move {
                        Ok(Some(vec![session::SelectedFile::new(
                            "retry.txt".into(),
                            3,
                            move || {
                                read_count.set(read_count.get() + 1);
                                Box::pin(async { Ok(b"abc".to_vec()) })
                            },
                        )]))
                    })
                });
                let mut read = snapshot();
                read.cells[0].value = CellValue::Files(1);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("column-files-total").label(),
                Some("1 files in this column")
            );
            w.click("column-files-select", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.files[&ids()].clone());
        let id = cx.update(|cx| cell.read(cx).pending_files[0].id);
        assert_eq!(reads.get(), 0);
        assert_eq!(writes.get(), 0);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("column-files-upload-selected", cx);
            w.click("column-files-upload-selected", cx);
            assert_eq!(cell.read(cx).work, Work::Uploading);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(reads.get(), 1);
        assert_eq!(
            writes.get(),
            1,
            "The real upload transport was reached exactly once"
        );
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("column-files-error").label(),
                Some(
                    "This item or column changed. Reload files, then retry your retained selection."
                )
            );
            assert_eq!(
                w.find("column-files-total").label(),
                Some("1 files in this column")
            );
            assert_eq!(
                cell.read(cx).page.as_ref().unwrap().files[0].id,
                Uuid::from_u128(901)
            );
            assert_eq!(cell.read(cx).pending_files.len(), 1);
            assert_eq!(cell.read(cx).pending_files[0].id, id);
            assert!(cell.read(cx).pending_files[0].selected.is_some());
            let retained: Vec<PendingFile> =
                serde_json::from_str(cell.read(cx).stored.as_deref().unwrap()).unwrap();
            assert_eq!(retained[0].id, id);
            assert!(
                retained[0].selected.is_none(),
                "The journal contains no file handle or bytes"
            );
            // A reload reads metadata only; it must not replay the failed POST.
            w.click("column-files-reload", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 1);
        assert_eq!(reads.get(), 1);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(cell.read(cx).pending_files[0].id, id);
            w.click("column-files-upload-selected", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(writes.get(), 2);
        assert_eq!(
            reads.get(),
            2,
            "An explicit retry rereads the selected file lazily"
        );
        cx.update(|cx| {
            assert_eq!(cell.read(cx).pending_files[0].id, id);
            assert_eq!(cell.read(cx).count, 1);
        });
    }

    #[gpui_kit::test]
    fn files_mobile_paging_and_owner_remove_policy_use_same_retained_manager(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(snapshot(), w, cx);
            });
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.page = Some(page(51, false));
                cell.error = None;
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.find("column-files-select").bounds().size.height >= gpui_kit::px(44.));
            assert_eq!(w.find("column-files-previous").disabled(), Some(true));
            assert_eq!(
                w.find(format!("column-file-remove-{}", Uuid::from_u128(901)))
                    .disabled(),
                Some(true)
            );
            w.click("column-files-next", cx);
            assert_eq!(cell.read(cx).offset, 50);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            w.click("column-files-previous", cx);
            assert_eq!(cell.read(cx).offset, 0);
        })
        .unwrap();
    }

    #[test]
    fn files_preview_kind_uses_content_type_then_the_reference_extension_fallback() {
        assert_eq!(preview_kind("image/png", "photo"), PreviewKind::Image);
        assert_eq!(
            preview_kind("IMAGE/PNG; charset=binary", "photo"),
            PreviewKind::Image
        );
        assert_eq!(preview_kind("image/avif", "photo"), PreviewKind::Image);
        assert_eq!(preview_kind("image/svg+xml", "logo.svg"), PreviewKind::None);
        assert_eq!(preview_kind("text/csv", "data"), PreviewKind::Text);
        assert_eq!(preview_kind("text/html", "page.html"), PreviewKind::None);
        assert_eq!(
            preview_kind("application/octet-stream", "notes.md"),
            PreviewKind::Text
        );
        assert_eq!(
            preview_kind("application/octet-stream", "readme"),
            PreviewKind::None
        );
        assert_eq!(
            preview_kind("application/octet-stream", "store.db"),
            PreviewKind::Database
        );
        assert_eq!(
            preview_kind("application/x-litedb", "store"),
            PreviewKind::Database
        );
        assert_eq!(
            preview_kind("application/octet-stream", "clip.mp3"),
            PreviewKind::Audio
        );
        assert_eq!(preview_kind("video/mp4", "clip"), PreviewKind::Video);
        assert_eq!(
            preview_kind("application/octet-stream", "sheet.pdf"),
            PreviewKind::Pdf
        );
        assert_eq!(
            preview_kind("application/octet-stream", "archive.zip"),
            PreviewKind::None
        );
    }

    #[test]
    fn files_preview_limits_rule_out_reading_oversize_and_text_over_one_mib() {
        assert_eq!(
            preview_plan("image/png", "photo.png", MAX_PREVIEW_BYTES),
            LoadPlan::Read(PreviewKind::Image)
        );
        assert_eq!(
            preview_plan("image/png", "photo.png", MAX_PREVIEW_BYTES + 1),
            LoadPlan::Note(TOO_LARGE_NOTE)
        );
        assert_eq!(
            preview_plan("application/octet-stream", "notes.txt", TEXT_PREVIEW_BYTES),
            LoadPlan::Read(PreviewKind::Text)
        );
        assert_eq!(
            preview_plan(
                "application/octet-stream",
                "notes.txt",
                TEXT_PREVIEW_BYTES + 1
            ),
            LoadPlan::Note(TEXT_LIMIT_NOTE)
        );
        assert_eq!(
            preview_plan("application/octet-stream", "store.db", 5),
            LoadPlan::Note(DATABASE_NOTE)
        );
        assert_eq!(
            preview_plan("application/octet-stream", "archive.zip", 5),
            LoadPlan::Note(UNAVAILABLE_NOTE)
        );
    }

    #[test]
    fn files_preview_size_format_matches_reference_b_kb_mb() {
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(999), "999 B");
        assert_eq!(format_file_size(1024), "1.0 KB");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_file_size(MAX_PREVIEW_BYTES), "20.0 MB");
    }

    #[test]
    fn files_preview_zoom_steps_clamp_and_reset() {
        assert_eq!(zoom_out(1.), 0.75);
        assert_eq!(zoom_out(0.75), 0.5);
        assert_eq!(zoom_out(0.5), 0.5);
        assert_eq!(zoom_in(1.), 1.25);
        assert_eq!(zoom_in(2.75), 3.0);
        assert_eq!(zoom_in(3.), 3.0);
        assert_eq!(format_zoom(1.), "100%");
        assert_eq!(format_zoom(0.5), "50%");
        assert_eq!(format_zoom(1.25), "125%");
    }

    #[test]
    fn files_preview_decodes_text_and_reports_non_utf8_and_failed_images() {
        let svg = || SvgRenderer::new(Arc::new(()));
        assert_eq!(
            loaded_preview(PreviewKind::Text, "text/plain", b"hello".to_vec(), svg()),
            PreviewState::Text("hello".into())
        );
        assert_eq!(
            loaded_preview(PreviewKind::Text, "text/plain", vec![0xff, 0xfe], svg()),
            PreviewState::Note(NOT_UTF8_NOTE.into())
        );
        assert_eq!(
            loaded_preview(
                PreviewKind::Text,
                "text/plain",
                vec![b'a'; TEXT_PREVIEW_BYTES as usize + 1],
                svg()
            ),
            PreviewState::Note(TEXT_LIMIT_NOTE.into())
        );
        assert!(matches!(
            loaded_preview(PreviewKind::Image, "image/png", PNG_1X1.to_vec(), svg()),
            PreviewState::Image(_)
        ));
        assert_eq!(
            loaded_preview(PreviewKind::Image, "image/png", vec![0, 1, 2], svg()),
            PreviewState::Note(IMAGE_FAILED_NOTE.into())
        );
        assert_eq!(
            loaded_preview(PreviewKind::Image, "image/avif", PNG_1X1.to_vec(), svg()),
            PreviewState::Note(IMAGE_FAILED_NOTE.into())
        );
        assert_eq!(
            loaded_preview(
                PreviewKind::Image,
                "image/png",
                vec![0u8; MAX_PREVIEW_BYTES as usize + 1],
                svg()
            ),
            PreviewState::Note(TOO_LARGE_NOTE.into())
        );
    }

    #[gpui_kit::test]
    fn files_preview_shows_the_oversize_note_without_reading(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            let mut read = snapshot();
            read.cells[0].value = CellValue::Files(1);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.page = Some(page_of("huge.png", MAX_PREVIEW_BYTES + 1, "image/png"));
                cell.loading = false;
                cell.error = None;
                cx.notify();
            });
            w.render_frame(cx);
            let preview = format!("column-file-preview-{}", Uuid::from_u128(901));
            w.click(preview, cx);
            w.render_frame(cx);
            let cell = cell.read(cx);
            assert_eq!(cell.work, Work::Idle, "no read starts for an oversize file");
            assert!(cell.request.is_none());
            let preview = cell
                .preview
                .as_ref()
                .expect("the selected file is retained");
            match &preview.state {
                PreviewState::Note(note) => assert_eq!(note, TOO_LARGE_NOTE),
                other => panic!("{other:?}"),
            }
            assert_eq!(
                w.find("column-file-preview-note").label(),
                Some(TOO_LARGE_NOTE)
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_preview_download_hands_the_original_file_to_the_shell(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let saved = Rc::new(RefCell::new(Vec::new()));
        let calls = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let saved = saved.clone();
                let calls = calls.clone();
                table.binding = session::Session::with_file_fixture_for_tests(
                    table.read.clone(),
                    page(1, true),
                    Rc::new(Cell::new(0)),
                )
                .with_file_saver(move |_, download| {
                    calls.set(calls.get() + 1);
                    saved.borrow_mut().push(download);
                    Box::pin(async { Ok(()) })
                });
                let mut read = snapshot();
                read.cells[0].value = CellValue::Files(1);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let preview = format!("column-file-preview-{}", Uuid::from_u128(901));
            w.click(preview, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("column-file-preview-download").label(),
                Some("Download")
            );
            w.click("column-file-preview-download", cx);
            // The in-flight save keeps one destination request and one write.
            w.click("column-file-preview-download", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(calls.get(), 1);
        let saved = saved.borrow();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name(), "proof.txt");
        assert_eq!(saved[0].content_type(), "application/octet-stream");
        assert_eq!(saved[0].bytes(), [1, 2, 3]);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("column-files-error").is_none());
            let cell = table.read(cx).columns.files[&ids()].clone();
            assert!(!cell.read(cx).downloading);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_preview_download_failure_uses_the_shared_banner_and_can_retry(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let calls = Rc::new(Cell::new(0));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let calls = calls.clone();
                table.binding = session::Session::with_file_fixture_for_tests(
                    table.read.clone(),
                    page(1, true),
                    Rc::new(Cell::new(0)),
                )
                .with_file_saver(move |_, _| {
                    calls.set(calls.get() + 1);
                    Box::pin(async {
                        Err("The file could not be saved. Choose another location.".into())
                    })
                });
                let mut read = snapshot();
                read.cells[0].value = CellValue::Files(1);
                table.accept_columns(read, w, cx);
            });
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let preview = format!("column-file-preview-{}", Uuid::from_u128(901));
            w.click(preview, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click("column-file-preview-download", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("column-files-error").label(),
                Some("The file could not be saved. Choose another location.")
            );
            w.click("column-file-preview-download", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(calls.get(), 2);
    }

    #[gpui_kit::test]
    fn files_preview_renders_a_png_with_zoom_controls(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, PNG_1X1.to_vec()));
        cx.update_window(window, |_, w, cx| {
            let mut read = snapshot();
            read.cells[0].value = CellValue::Files(1);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                let page = page_of("photo.png", PNG_1X1.len() as u64, "image/png");
                let file = page.files[0].clone();
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    file,
                    state: PreviewState::Image(image.clone()),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cell.zoom = 1.;
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            assert!(w.find("column-file-preview-image").visible());
            assert_eq!(
                w.find("column-file-preview-position").label(),
                Some("1 of 1 · 70 B")
            );
            assert_ne!(
                w.find("column-file-preview-zoom-out").disabled(),
                Some(true)
            );
            w.click("column-file-preview-zoom-in", cx);
            w.click("column-file-preview-zoom-in", cx);
            w.render_frame(cx);
            assert_eq!(cell.read(cx).zoom, 1.5);
            w.click("column-file-preview-zoom-reset", cx);
            w.render_frame(cx);
            assert_eq!(cell.read(cx).zoom, 1.0);
            for _ in 0..4 {
                w.click("column-file-preview-zoom-out", cx);
            }
            w.render_frame(cx);
            assert_eq!(cell.read(cx).zoom, MIN_ZOOM);
            assert_eq!(format_zoom(cell.read(cx).zoom), "50%");
            assert_eq!(
                w.find("column-file-preview-zoom-out").disabled(),
                Some(true)
            );
        })
        .unwrap();
    }
}

impl Render for FilesCell {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = format!("{} for {}: {} files", self.title, self.name, self.count);
        let group = SharedString::from(format!("files-cell-hover-{}-{}", self.column, self.item));
        let glyph = div()
            .id(key(format!(
                "files-cell-glyph-{}-{}",
                self.column, self.item
            )))
            .flex()
            .items_center()
            .gap_1()
            .when(self.count == 0, |glyph| {
                glyph.text_color(cx.theme().muted_foreground)
            })
            .child(
                Icon::new(if self.count == 0 {
                    IconName::Paperclip
                } else {
                    IconName::File
                })
                .when(self.count > 0, |icon| icon.text_color(cx.theme().primary)),
            )
            .when(self.count == 0, |glyph| glyph.child("+"))
            .when(self.count > 1, |glyph| glyph.child(self.count.to_string()))
            .when(
                self.count == 0 && !self.presentation.is_touch() && !self.focus.is_focused(w),
                |glyph| {
                    // Only the glyph fades. The stock Button keeps its hit target,
                    // hover styling and keyboard focus treatment unchanged.
                    glyph
                        .opacity(0.)
                        .group_hover(group.clone(), |style| style.opacity(1.))
                },
            );
        let button = Button::new(key(format!("files-cell-{}-{}", self.column, self.item)))
            .accessibility_label(label)
            .ghost()
            .rounded_none()
            .w_full()
            .h_full()
            .track_focus(&self.focus)
            .disabled(self.blocked || !self.available)
            .when(self.presentation.is_touch(), |button| {
                button.min_h(rems(2.75))
            })
            .child(glyph)
            .on_click(cx.listener(|cell, _, w, cx| cell.open(w, cx)));
        div()
            .id(key(format!(
                "files-cell-scope-{}-{}",
                self.column, self.item
            )))
            .group(group)
            .w_full()
            .h_full()
            .child(button)
    }
}

impl Table {
    pub(super) fn accept_files_cells(
        &mut self,
        read: &ColumnTable,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (id, cell) in &self.columns.files {
            if !read.cells.iter().any(|accepted| {
                (accepted.column_id, accepted.item_id) == *id
                    && matches!(accepted.value, CellValue::Files(_))
            }) {
                cell.update(cx, |cell, cx| {
                    cell.available = false;
                    cx.notify();
                });
            }
        }
        for accepted in &read.cells {
            let Some(column) = read
                .columns
                .iter()
                .find(|column| column.id == accepted.column_id && column.kind == ColumnKind::Files)
            else {
                continue;
            };
            let name = self.rows.get(&accepted.item_id).map_or_else(
                || "Unavailable item".to_owned(),
                |row| row.read(cx).accepted_title().to_owned(),
            );
            let id = (accepted.column_id, accepted.item_id);
            if let Some(cell) = self.columns.files.get(&id) {
                cell.update(cx, |cell, cx| cell.sync(accepted, &column.title, &name, cx));
            } else {
                let cell = cx.new(|cx| {
                    FilesCell::new(
                        self.binding.clone(),
                        read.actor_id,
                        self.board,
                        accepted,
                        &column.title,
                        &name,
                        w,
                        cx,
                    )
                });
                self.columns.subscriptions.push(cx.subscribe_in(
                    &cell,
                    w,
                    |table, _, event: &FilesEvent, w, cx| {
                        match event {
                            FilesEvent::Changed => {
                                table.columns.refresh_needed = true;
                                table.refresh_text_board(w, cx);
                            }
                            FilesEvent::AccessLost(error) => cx.emit(AccessLost(*error)),
                        }
                        cx.notify();
                    },
                ));
                self.columns
                    .subscriptions
                    .push(cx.observe_in(&cell, w, |table, _, w, cx| {
                        table.columns.files_open = table
                            .columns
                            .files
                            .values()
                            .any(|cell| cell.read(cx).is_open());
                        table.refresh_text_board(w, cx);
                        cx.notify();
                    }));
                self.columns.files.insert(id, cell);
            }
        }
    }
    pub(super) fn dismiss_files(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        for cell in self.columns.files.values() {
            if cell.update(cx, |cell, cx| cell.cancel(w, cx)) {
                return true;
            }
        }
        false
    }
}
