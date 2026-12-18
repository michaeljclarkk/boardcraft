//! Files are attachments, not editable scalar counts. This owner is shared by all shells.
use super::*;
use crate::media::{
    self, AudioClip, AudioPhase, AudioSession, VideoClip, VideoPhase, VideoReader, VideoSession,
};
use boardcraft_mobile_edit_client::{
    CellValue, ColumnKind, ColumnTable, FileEntry, FilePage, MAXIMUM_FILE_BYTES as MAX_FILE_BYTES,
    RemoveColumnFile, TypedCell, UploadColumnFile,
};
use gpui_kit::{
    AnyElement, Bounds, FontWeight, Image, ImageFormat, ImageSource, KeyDownEvent,
    ListSizingBehavior, LongPressEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, Pixels, Point, RenderImage, ScrollDelta, ScrollEvent, ScrollHandle, StyledImage,
    SvgRenderer, TouchPhase,
    base::{Selectable, TestTextExt},
    canvas,
    component::{
        Icon, Sizable, VirtualListScrollHandle,
        button::ButtonVariants,
        input::{Input, InputEvent, InputState},
        slider::{Slider, SliderEvent, SliderState, SliderValue},
        v_virtual_list,
    },
    img, point, px, rems, size,
};
use image::{Frame, RgbaImage};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

mod pdf_links;
mod pdf_text;
mod text;
use pdf_links::{PdfLink, PdfTarget, extract_pdf_links};
use pdf_text::{PdfMatch, PdfTextPage, extract_pdf_text, find_pdf_matches, rotate_pdf_rect};

const PAGE_SIZE: u32 = 50;
const MAX_PENDING: usize = 50;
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
pub(crate) const MAX_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
const TEXT_PREVIEW_BYTES: u64 = 1024 * 1024;
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 3.;
const ZOOM_STEP: f32 = 0.25;
// Render PDF pages at a resolution that stays sharp at the largest preview zoom while
// respecting craft-pdf's per-side and total-pixel limits.
const PDF_TARGET_WIDTH: f32 = 1400.;
const PDF_MAX_HEIGHT: f32 = 2400.;
const PDF_MAX_SCALE: f32 = 3.;
const PDF_MIN_ZOOM: u32 = 50;
const PDF_MAX_ZOOM: u32 = 400;
const PDF_ZOOM_STEP: u32 = 25;
const PDF_RENDERED_NOTE: &str = "Rendering the PDF page…";
const PDF_PASSWORD_NOTE: &str = "This PDF is password protected. Enter its password to preview it.";
const PDF_WRONG_PASSWORD_NOTE: &str =
    "That password did not open this PDF. Try again or download the original.";
const PDF_FAILED_NOTE: &str =
    "This PDF could not be read. Download the original to open it in another app.";
const PDF_PAGE_FAILED_NOTE: &str =
    "This PDF page could not be displayed. Download the original to open it in another app.";
// Continuous view keeps a page window in memory rather than every page raster.
const PDF_CACHED_PAGES: usize = 8;
// Thumbnails are small, but a thousand of them still add up; the reference lists
// every page and renders the first screenful before the rest settle.
const PDF_THUMB_LIMIT: usize = 300;
// Bound the retained text and position data for very long documents.
const PDF_SEARCH_PAGE_LIMIT: usize = 2_000;
const PDF_SEARCH_UNAVAILABLE_NOTE: &str = "Search is unavailable for this PDF.";
const PDF_SEARCH_NO_MATCH_NOTE: &str = "No matches";
const PDF_SEARCH_RUNNING_NOTE: &str = "Reading the PDF text…";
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
const AUDIO_FAILED_NOTE: &str =
    "This browser cannot play this audio. Download the original to open it in another app.";
const VIDEO_FAILED_NOTE: &str =
    "This browser cannot play this video. Download the original to open it in another app.";
const VIDEO_FALLBACK_NOTE: &str = "Video preview is unavailable. Download the original to play it.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreviewKind {
    Image,
    Pdf,
    Audio,
    Video,
    Archive,
    Word,
    Sheet,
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

/// One still picture: GPUI's encoded `Image` for its own decoders, or a raster
/// the shared preview built from shell- or craft-libs-decoded pixels.
#[derive(Clone, Debug)]
enum PreviewImage {
    Encoded(Arc<Image>),
    Raster(Arc<RenderImage>),
}

impl PartialEq for PreviewImage {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Encoded(left), Self::Encoded(right)) => Arc::ptr_eq(left, right),
            (Self::Raster(left), Self::Raster(right)) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }
}

impl PreviewImage {
    fn source(&self) -> ImageSource {
        match self {
            Self::Encoded(image) => ImageSource::Image(image.clone()),
            Self::Raster(image) => ImageSource::Render(image.clone()),
        }
    }
}

/// One small preview body. The retained fetch/transport error stays on the
/// cell so an empty note is the only body while an error banner is shown.
#[derive(Clone, Debug, PartialEq)]
enum PreviewState {
    Loading,
    Image(PreviewImage),
    Pdf(Arc<PdfPreview>),
    PdfLocked(Arc<PdfLocked>),
    Text(String),
    Audio(Arc<AudioSession>),
    Video(Arc<VideoSession>),
    Archive(Arc<ArchivePreview>),
    Document(Arc<Vec<String>>),
    Note(String),
}

/// How a PDF page is sized inside the preview body. `Zoom` is a percentage of the
/// page's natural size, matching the built-in viewer the reference app embeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PdfFit {
    Page,
    Width,
    Zoom(u32),
}

/// One page in the continuous PDF view. The raster and thumbnail are produced on
/// the background executor; geometry is in PDF points after rotation.
#[derive(Clone, Debug)]
struct PdfPage {
    width: f32,
    height: f32,
    image: Option<Arc<RenderImage>>,
    thumb: Option<Arc<RenderImage>>,
    failed: bool,
    /// Link regions arrive with the page's own raster; they are normalized to
    /// the un-rotated page and follow fit/zoom/rotation when painted.
    links: Vec<PdfLink>,
}

impl PartialEq for PdfPage {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.failed == other.failed
            && self.links == other.links
            && match (&self.image, &other.image) {
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                (None, None) => true,
                _ => false,
            }
            && match (&self.thumb, &other.thumb) {
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                (None, None) => true,
                _ => false,
            }
    }
}

/// One continuous PDF document: every page keeps its geometry, while only a
/// bounded window holds a full-size raster. Navigation, fit, rotation and search
/// are view state over the same retained bytes.
#[derive(Clone, Debug)]
struct PdfPreview {
    bytes: Arc<Vec<u8>>,
    password: String,
    pages: Vec<PdfPage>,
    page_index: usize,
    fit: PdfFit,
    /// Clockwise extra rotation: 0, 90, 180 or 270.
    rotation: u16,
}

impl PartialEq for PdfPreview {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.bytes, &other.bytes)
            && self.page_index == other.page_index
            && self.fit == other.fit
            && self.rotation == other.rotation
            && self.pages == other.pages
    }
}

impl PdfPreview {
    fn new(bytes: Arc<Vec<u8>>, password: String, render: PdfRender) -> Self {
        let count = render.page_count.max(1);
        let mut pages = vec![
            PdfPage {
                width: render.page_width,
                height: render.page_height,
                image: None,
                thumb: None,
                failed: false,
                links: Vec::new(),
            };
            count
        ];
        if let Some(first) = pages.first_mut() {
            first.image = Some(render.image);
            first.links = render.links;
        }
        Self {
            bytes,
            password,
            pages,
            page_index: 0,
            fit: PdfFit::Page,
            rotation: 0,
        }
    }

    fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Record a rendered page and keep the full-size cache bounded. Rasters away
    /// from the visible page are dropped first so the pages around the viewport
    /// stay sharp.
    fn insert_page(&mut self, index: usize, render: PdfRender) {
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        page.width = render.page_width;
        page.height = render.page_height;
        page.image = Some(render.image);
        page.failed = false;
        page.links = render.links;
        self.trim_cache();
    }

    fn insert_thumb(&mut self, index: usize, thumb: Arc<RenderImage>) {
        if let Some(page) = self.pages.get_mut(index) {
            page.thumb = Some(thumb);
        }
    }

    fn mark_failed(&mut self, index: usize) {
        if let Some(page) = self.pages.get_mut(index) {
            page.failed = true;
            page.image = None;
            page.links.clear();
        }
    }

    fn trim_cache(&mut self) {
        let mut loaded: Vec<usize> = self
            .pages
            .iter()
            .enumerate()
            .filter_map(|(index, page)| page.image.is_some().then_some(index))
            .collect();
        while loaded.len() > PDF_CACHED_PAGES {
            let Some((position, _)) = loaded
                .iter()
                .enumerate()
                .filter(|(_, index)| **index != self.page_index)
                .max_by_key(|(_, index)| index.abs_diff(self.page_index))
            else {
                break;
            };
            let index = loaded.remove(position);
            self.pages[index].image = None;
        }
    }

    /// Rotating the document invalidates every raster and thumbnail; the
    /// geometry flips immediately so the placeholders keep the right shape.
    fn set_rotation(&mut self, rotation: u16) {
        let rotation = rotation % 360;
        if self.rotation == rotation {
            return;
        }
        self.rotation = rotation;
        let quarter_turn = rotation % 180 == 90;
        for page in &mut self.pages {
            if quarter_turn {
                std::mem::swap(&mut page.width, &mut page.height);
            }
            page.image = None;
            page.thumb = None;
            page.failed = false;
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct PdfTextHit {
    page: usize,
    bytes: Range<usize>,
}

#[derive(Clone, PartialEq, Eq)]
struct PdfSelection {
    first: PdfTextHit,
    last: PdfTextHit,
}

/// A pointer press that landed on a link. It opens only when the gesture ends as
/// a click on the same spot, so dragging still selects the text underneath and a
/// scroll that moves the page away cancels the press instead of opening.
#[derive(Clone)]
struct PdfLinkPress {
    link: PdfLink,
    origin: Point<Pixels>,
}

impl PdfSelection {
    fn new(first: PdfTextHit, last: PdfTextHit) -> Self {
        if (last.page, last.bytes.start) < (first.page, first.bytes.start) {
            return Self {
                first: last,
                last: first,
            };
        }
        Self { first, last }
    }

    fn bytes_on(&self, page: usize, text_len: usize) -> Option<Range<usize>> {
        if !(self.first.page..=self.last.page).contains(&page) {
            return None;
        }
        let start = if page == self.first.page {
            self.first.bytes.start
        } else {
            0
        };
        let end = if page == self.last.page {
            if page == self.first.page {
                self.last.bytes.end.max(self.first.bytes.end)
            } else {
                self.last.bytes.end
            }
        } else {
            text_len
        };
        Some(start..end)
    }
}

fn pdf_image_bounds(panel: Bounds<Pixels>, image: &RenderImage) -> Bounds<Pixels> {
    ObjectFit::Contain.get_bounds(panel.inset(px(1.)), image.size(0))
}

fn pdf_glyph_bounds(rect: kurbo::Rect, raster: Bounds<Pixels>, rotation: u16) -> Bounds<Pixels> {
    let rect = rotate_pdf_rect(rect, rotation);
    Bounds::new(
        point(
            raster.left() + raster.size.width * rect.x0 as f32,
            raster.top() + raster.size.height * rect.y0 as f32,
        ),
        size(
            raster.size.width * rect.width() as f32,
            raster.size.height * rect.height() as f32,
        ),
    )
}

fn pdf_text_overlaps(glyph: &Range<usize>, range: &Range<usize>) -> bool {
    glyph.end > range.start && glyph.start < range.end
}

fn pdf_word_at(text: &str, glyph: Range<usize>) -> Range<usize> {
    let word_character = |c: char| c.is_alphanumeric() || c == '\'' || c == '’' || c == '_';
    if !text[glyph.clone()].chars().all(word_character) {
        return glyph;
    }
    let start = text[..glyph.start]
        .char_indices()
        .rev()
        .take_while(|(_, c)| word_character(*c))
        .last()
        .map_or(glyph.start, |(index, _)| index);
    let end = text[glyph.end..]
        .char_indices()
        .find(|(_, c)| !word_character(*c))
        .map_or(text.len(), |(index, _)| glyph.end + index);
    start..end
}

/// The picture-in-picture surface shows the same `VideoSession` frame as the
/// preview, so it never decodes twice. `offset` moves the panel from its
/// bottom-right resting place.
struct PipVideo {
    video: Arc<VideoSession>,
    offset: (f32, f32),
}

/// A protected document whose bytes are retained so the entered password can open it.
#[derive(Debug)]
struct PdfLocked {
    bytes: Arc<Vec<u8>>,
    failed: bool,
}

impl PartialEq for PdfLocked {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.bytes, &other.bytes) && self.failed == other.failed
    }
}

/// A rasterized page before it is wrapped in shared preview state.
#[derive(Debug)]
struct PdfRender {
    image: Arc<RenderImage>,
    page_count: usize,
    page_width: f32,
    page_height: f32,
    links: Vec<PdfLink>,
}

/// One stored ZIP entry, read from the central directory without inflating it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ArchiveEntry {
    name: String,
    size: u64,
    directory: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct ArchivePreview {
    entries: Vec<ArchiveEntry>,
    total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PdfFailure {
    PasswordRequired,
    WrongPassword,
    Unreadable,
    Render,
}

struct Preview {
    file: FileEntry,
    state: PreviewState,
    original: Option<Arc<Vec<u8>>>,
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
    if matches!(
        kind.as_str(),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.ms-word.document.macroenabled.12"
    ) {
        return PreviewKind::Word;
    }
    if matches!(
        kind.as_str(),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            | "application/vnd.ms-excel.sheet.macroenabled.12"
            | "application/vnd.ms-excel.sheet.binary.macroenabled.12"
    ) {
        return PreviewKind::Sheet;
    }
    if matches!(
        kind.as_str(),
        "application/zip" | "application/x-zip-compressed"
    ) {
        return PreviewKind::Archive;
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
        "docx" | "docm" | "dotx" | "dotm" => PreviewKind::Word,
        "xlsx" | "xlsm" | "xlsb" | "xltx" | "xltm" => PreviewKind::Sheet,
        "zip" | "jar" | "apk" | "epub" | "odt" | "ods" | "odp" => PreviewKind::Archive,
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
        PreviewKind::Pdf => LoadPlan::Read(PreviewKind::Pdf),
        PreviewKind::Audio => LoadPlan::Read(PreviewKind::Audio),
        PreviewKind::Video => LoadPlan::Read(PreviewKind::Video),
        kind @ (PreviewKind::Archive | PreviewKind::Word | PreviewKind::Sheet) => {
            LoadPlan::Read(kind)
        }
        PreviewKind::None => LoadPlan::Note(UNAVAILABLE_NOTE),
        PreviewKind::Text if size > TEXT_PREVIEW_BYTES => LoadPlan::Note(TEXT_LIMIT_NOTE),
        kind @ (PreviewKind::Image | PreviewKind::Text) => LoadPlan::Read(kind),
    }
}

/// The conversation feed opens the full Files viewer on activation. Only
/// plain text and a bounded first PDF page need inline document bytes.
pub(crate) enum InlineDocument {
    Page(Arc<RenderImage>, usize),
    Text(String),
    Note(String),
}

pub(crate) fn inline_document(file: &FileEntry) -> bool {
    match preview_plan(&file.content_type, &file.name, file.size) {
        LoadPlan::Read(PreviewKind::Pdf) => true,
        LoadPlan::Read(PreviewKind::Text) => {
            text::format(&file.name, &file.content_type) == text::Format::Plain
        }
        _ => false,
    }
}

pub(crate) fn document_sample(
    file: &FileEntry,
    bytes: Vec<u8>,
    svg: SvgRenderer,
) -> InlineDocument {
    match preview_plan(&file.content_type, &file.name, bytes.len() as u64) {
        LoadPlan::Read(PreviewKind::Pdf) => {
            match pdf_page_raster(&bytes, 0, 0, "", 900., 850., 2.) {
                Ok(page) => InlineDocument::Page(page.image, page.page_count),
                Err(error) => InlineDocument::Note(pdf_message(error).into()),
            }
        }
        LoadPlan::Read(PreviewKind::Text) => {
            match loaded_preview(PreviewKind::Text, &file.content_type, bytes, svg) {
                PreviewState::Text(text) => InlineDocument::Text(text),
                PreviewState::Note(note) => InlineDocument::Note(note),
                _ => InlineDocument::Note(UNAVAILABLE_NOTE.into()),
            }
        }
        _ => InlineDocument::Note(UNAVAILABLE_NOTE.into()),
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
                Ok(text) => {
                    PreviewState::Text(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
                }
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
                PreviewState::Image(PreviewImage::Encoded(Arc::new(image)))
            } else {
                PreviewState::Note(IMAGE_FAILED_NOTE.into())
            }
        }
        _ => PreviewState::Note(UNAVAILABLE_NOTE.into()),
    }
}

/// Decode a still AVIF with craft-libs' pure-Rust AV1 decoder on a native shell.
/// The browser registers its own decoder, so there is no fallback there.
#[cfg(not(target_family = "wasm"))]
fn decode_avif_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let image = craft_image_codecs::decode_as(craft_image_codecs::Format::Avif, bytes).ok()?;
    let (width, height) = image.dimensions();
    Some((width, height, image.to_rgba8()))
}

/// Build the GPUI raster every still picture renders through. Straight-alpha
/// RGBA8 is swizzled to the BGRA bytes GPUI's static image path expects; the
/// pixels stay straight-alpha, exactly as GPUI's own decoder leaves them.
fn raster_image(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if width == 0 || height == 0 || rgba.len() != expected {
        return None;
    }
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let buffer = RgbaImage::from_raw(width, height, rgba)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

/// The update editor and Files preview decode the same authorized attachment bytes.
/// Pending selections can omit a MIME type; their actual image header is checked.
pub(crate) async fn attachment_image(
    binding: &session::Session,
    content_type: &str,
    bytes: Vec<u8>,
    svg: SvgRenderer,
    executor: &gpui_kit::BackgroundExecutor,
) -> Option<(ImageSource, f32)> {
    let data = still_preview_image(binding, content_type, bytes, svg, executor).await?;
    let dimensions = data.size(0);
    if dimensions.width.0 == 0 || dimensions.height.0 == 0 {
        return None;
    }
    let ratio = dimensions.width.0 as f32 / dimensions.height.0 as f32;
    Some((ImageSource::Render(data), ratio))
}

async fn still_preview_image(
    binding: &session::Session,
    content_type: &str,
    bytes: Vec<u8>,
    svg: SvgRenderer,
    executor: &gpui_kit::BackgroundExecutor,
) -> Option<Arc<RenderImage>> {
    if bytes.len() as u64 > MAX_PREVIEW_BYTES {
        return None;
    }
    let content_type = normalize_content_type(content_type);
    let avif = content_type == "image/avif"
        || (content_type.is_empty()
            && image::guess_format(&bytes).ok() == Some(image::ImageFormat::Avif));
    if avif {
        let decoded = match binding.decode_image("image/avif", bytes.clone()) {
            Some(future) => future.await.ok(),
            None => {
                #[cfg(not(target_family = "wasm"))]
                let decoded = executor
                    .spawn(async move { decode_avif_rgba(&bytes) })
                    .await;
                #[cfg(target_family = "wasm")]
                let decoded: Option<(u32, u32, Vec<u8>)> = {
                    let _ = (bytes, executor);
                    None
                };
                decoded.and_then(|(width, height, rgba)| {
                    session::DecodedImage::new(width, height, rgba)
                })
            }
        }?;
        let (width, height, rgba) = decoded.into_parts();
        return raster_image(width, height, rgba);
    }
    let format = image_format(&content_type).or_else(|| {
        if !content_type.is_empty() && content_type != "application/octet-stream" {
            return None;
        }
        match image::guess_format(&bytes).ok()? {
            image::ImageFormat::Png => Some(ImageFormat::Png),
            image::ImageFormat::Jpeg => Some(ImageFormat::Jpeg),
            image::ImageFormat::Gif => Some(ImageFormat::Gif),
            image::ImageFormat::WebP => Some(ImageFormat::Webp),
            image::ImageFormat::Bmp => Some(ImageFormat::Bmp),
            _ => None,
        }
    })?;
    executor
        .spawn(async move { Image::from_bytes(format, bytes).to_image_data(svg).ok() })
        .await
}

fn pdf_failure(error: craft_pdf::OpenError, password: &str) -> PdfFailure {
    match error {
        craft_pdf::OpenError::Load(craft_pdf::syntax::LoadPdfError::Decryption(_)) => {
            if password.is_empty() {
                PdfFailure::PasswordRequired
            } else {
                PdfFailure::WrongPassword
            }
        }
        _ => PdfFailure::Unreadable,
    }
}

/// Rotate premultiplied BGRA pixels clockwise by 90, 180 or 270 degrees.
fn rotate_bgra(pixels: &[u8], width: u32, height: u32, rotation: u16) -> (Vec<u8>, u32, u32) {
    if rotation % 360 == 0 {
        return (pixels.to_vec(), width, height);
    }
    let (w, h) = (width as usize, height as usize);
    let (new_w, new_h) = if rotation % 180 == 90 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; pixels.len()];
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = match rotation % 360 {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let src = (y * w + x) * 4;
            let dst = (dy * new_w + dx) * 4;
            out[dst..dst + 4].copy_from_slice(&pixels[src..src + 4]);
        }
    }
    (out, new_w as u32, new_h as u32)
}

/// Parse and rasterize one PDF page into a GPUI image. `rotation` is extra clockwise
/// rotation; the page's own `/Rotate` is already applied by the shared renderer.
///
/// The page's link annotations are read from the same parsed page, so a click
/// target is normalized with the exact geometry the raster was produced from.
/// `craft-pdf` still exposes no annotation model, so `pdf_links` reads the
/// `/Annots` dictionaries through `hayro-syntax` objects rather than a second
/// content-stream reader.
fn render_pdf_page(
    bytes: &[u8],
    page_index: usize,
    rotation: u16,
    password: &str,
) -> Result<PdfRender, PdfFailure> {
    pdf_page_raster(
        bytes,
        page_index,
        rotation,
        password,
        PDF_TARGET_WIDTH,
        PDF_MAX_HEIGHT,
        PDF_MAX_SCALE,
    )
}

/// The continuous view's thumbnail raster: the same parse and page pipeline at a
/// small target width, never scaled up past a screen thumbnail's density.
fn render_pdf_thumbnail(
    bytes: &[u8],
    page_index: usize,
    rotation: u16,
    password: &str,
) -> Result<Arc<RenderImage>, PdfFailure> {
    pdf_page_raster(bytes, page_index, rotation, password, 120., 200., 0.5)
        .map(|render| render.image)
}

fn pdf_page_raster(
    bytes: &[u8],
    page_index: usize,
    rotation: u16,
    password: &str,
    target_width: f32,
    max_height: f32,
    max_scale: f32,
) -> Result<PdfRender, PdfFailure> {
    let pdf = craft_pdf::open_slice(bytes, (!password.is_empty()).then_some(password))
        .map_err(|error| pdf_failure(error, password))?;
    let pages = pdf.pages();
    let page_count = pages.len();
    if page_count == 0 {
        return Err(PdfFailure::Unreadable);
    }
    let page = &pages[page_index.min(page_count - 1)];
    let (page_width, page_height) = page.render_dimensions();
    if !(page_width.is_finite() && page_height.is_finite() && page_width > 0. && page_height > 0.) {
        return Err(PdfFailure::Unreadable);
    }
    // Link annotations travel with the page's own geometry, so a click target
    // always lands where the picture of that page is drawn.
    let links = extract_pdf_links(page, pages);
    let scale = (target_width / page_width)
        .min(max_height / page_height)
        .min(max_scale)
        .max(0.1);
    let options = craft_pdf::raster::Options {
        scale: [scale, scale],
        background: [255; 4],
        ..Default::default()
    };
    let raster = craft_pdf::raster::render(
        page,
        &craft_pdf::raster::RenderCache::new(),
        &Default::default(),
        &options,
    )
    .map_err(|_| PdfFailure::Render)?;
    let mut pixels = raster.bytes().to_vec();
    // craft-pdf returns premultiplied RGBA8; GPUI's image cache expects BGRA bytes.
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let (pixels, width, height) = rotate_bgra(&pixels, raster.width, raster.height, rotation);
    let buffer = RgbaImage::from_raw(width, height, pixels).ok_or(PdfFailure::Render)?;
    let image = Arc::new(RenderImage::new(vec![Frame::new(buffer)]));
    let (page_width, page_height) = if rotation % 180 == 90 {
        (page_height, page_width)
    } else {
        (page_width, page_height)
    };
    Ok(PdfRender {
        image,
        page_count,
        page_width,
        page_height,
        links,
    })
}

fn pdf_message(failure: PdfFailure) -> &'static str {
    match failure {
        PdfFailure::PasswordRequired => PDF_PASSWORD_NOTE,
        PdfFailure::WrongPassword => PDF_WRONG_PASSWORD_NOTE,
        PdfFailure::Unreadable => PDF_FAILED_NOTE,
        PdfFailure::Render => PDF_PAGE_FAILED_NOTE,
    }
}

fn pdf_zoom_out(zoom: u32) -> u32 {
    zoom.saturating_sub(PDF_ZOOM_STEP).max(PDF_MIN_ZOOM)
}

fn pdf_zoom_in(zoom: u32) -> u32 {
    zoom.saturating_add(PDF_ZOOM_STEP).min(PDF_MAX_ZOOM)
}

/// Ctrl/Cmd + wheel steps the same 25% scale as the zoom buttons: away from the
/// user zooms in, towards the user zooms out, exactly as the reference viewer's
/// wheel gesture does.
fn pdf_ctrl_scroll_zoom(zoom: u32, delta: f32) -> u32 {
    if delta > 0. {
        pdf_zoom_in(zoom)
    } else if delta < 0. {
        pdf_zoom_out(zoom)
    } else {
        zoom
    }
}

pub(crate) fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    }
}

const ARCHIVE_FAILED_NOTE: &str =
    "This archive could not be read. Download the original to open it in another app.";
const DOCUMENT_FAILED_NOTE: &str =
    "This document could not be read. Download the original to open it in another app.";
const ARCHIVE_LIMIT: usize = 500;
const DOCUMENT_ROW_LIMIT: usize = 200;

/// List a ZIP's central directory. Entry payloads are never read, so nothing is
/// extracted or decompressed; the preview only names what the archive stores.
fn archive_preview(bytes: &[u8]) -> Option<ArchivePreview> {
    let limits = craft_zip::Limits {
        max_entries: 10_000,
        max_total_bytes: 0,
    };
    let mut archive = craft_zip::Archive::open(bytes, limits).ok()?;
    let total = archive.len();
    let mut entries = Vec::with_capacity(total.min(ARCHIVE_LIMIT));
    for index in 0..total.min(ARCHIVE_LIMIT) {
        let name = archive.entry_name(index).ok()??;
        let directory = archive.entry_is_dir(index).ok()??;
        let (size, _) = archive.entry_sizes(index).ok()??;
        entries.push(ArchiveEntry {
            name,
            size,
            directory,
        });
    }
    Some(ArchivePreview { entries, total })
}

/// Read a DOCX as inert paragraphs. Tracked deletions are dropped, so the text is
/// what the document reads as with changes accepted; macros, links and objects
/// never execute.
fn document_lines(bytes: &[u8]) -> Option<Vec<String>> {
    let document = craft_docx::read(bytes).ok()?;
    let mut lines = Vec::new();
    push_document_blocks(&document.body, &mut lines);
    if lines.is_empty() {
        lines.push("This document has no text.".into());
    }
    Some(lines)
}

fn push_document_blocks(blocks: &craft_wordmodel::Blocks, lines: &mut Vec<String>) {
    for block in blocks {
        if let Some(paragraph) = block.as_para() {
            lines.push(paragraph.final_text());
        } else if let Some(table) = block.as_table() {
            for row in &table.rows {
                let mut cells = Vec::with_capacity(row.cells.len());
                for cell in &row.cells {
                    let mut text = Vec::new();
                    push_document_blocks(&cell.blocks, &mut text);
                    cells.push(text.join(" "));
                }
                lines.push(cells.join(" | "));
            }
        }
    }
}

/// Read the first worksheet as numbered, tab-separated rows. Values are the saved
/// cell values; formulas are not evaluated.
fn sheet_lines(bytes: &[u8]) -> Option<Vec<String>> {
    let mut package = craft_xlsx::Package::open(bytes, &craft_xlsx::Limits::default()).ok()?;
    let workbook = package.workbook().ok()?;
    let strings = package.shared_strings().ok()?;
    let sheet = workbook.sheets.first()?;
    let mut lines = vec![format!("Sheet: {}", sheet.name)];
    let mut rows = 0;
    package
        .sheet(sheet, |row| {
            if rows >= DOCUMENT_ROW_LIMIT {
                return Ok(());
            }
            let mut line = format!("{}: ", row.index + 1);
            for cell in &row.cells {
                let value = cell.value.resolve(&strings, workbook.date_1904);
                let text = match value {
                    craft_xlsx::Value::Empty => String::new(),
                    craft_xlsx::Value::Number(number) => format!("{number}"),
                    craft_xlsx::Value::Text(text) => text.to_string(),
                    craft_xlsx::Value::Bool(true) => "TRUE".into(),
                    craft_xlsx::Value::Bool(false) => "FALSE".into(),
                    craft_xlsx::Value::Error(error) => error.to_string(),
                };
                line.push_str(&text);
                line.push('\t');
            }
            lines.push(line.trim_end().to_string());
            rows += 1;
            Ok(())
        })
        .ok()?;
    Some(lines)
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

pub(crate) enum FilesEvent {
    Changed,
    AccessLost(EditError),
    RemoveFailed(EditError),
    PreviewClosed,
}
impl EventEmitter<FilesEvent> for FilesCell {}

pub(crate) struct FilesCell {
    binding: session::Session,
    board: Uuid,
    column: Option<Uuid>,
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
    /// A preview opened directly (item Files, updates) has no manager dialog
    /// behind it: closing returns to the caller and there is no Back to files.
    standalone: bool,
    /// A directly opened preview waits for the file page (Previous/Next) before
    /// loading the selected file.
    pending_preview: Option<Uuid>,
    work: Work,
    loading: bool,
    generation: u64,
    offset: u32,
    page: Option<FilePage>,
    preview: Option<Preview>,
    zoom: f32,
    native_pan: Point<Pixels>,
    native_pan_start: Option<(Point<Pixels>, Point<Pixels>)>,
    native_pinch_start: Option<f32>,
    native_image_bounds: Rc<std::cell::Cell<Bounds<Pixels>>>,
    native_opening: bool,
    native_open_request: Option<Task<()>>,
    native_open_leases: Vec<Box<dyn std::any::Any>>,
    native_fallback: String,
    native_safe_top: Pixels,
    native_safe_bottom: Pixels,
    text_preview: Option<text::TextPreview>,
    text_raw: bool,
    text_selection: Option<(Uuid, bool, String)>,
    selection_copied: Option<bool>,
    _text_copy_events: Option<Box<dyn std::any::Any>>,
    pdf_password: Entity<InputState>,
    pdf_search: Entity<InputState>,
    /// Extracted glyph text and positions; `None` until the background device runs.
    pdf_text: Option<Arc<Vec<PdfTextPage>>>,
    pdf_text_error: bool,
    pdf_text_request: Option<Task<()>>,
    pdf_matches: Vec<PdfMatch>,
    pdf_match_index: Option<usize>,
    pdf_reveal_pending: bool,
    pdf_focus: FocusHandle,
    pdf_drag: Option<(PdfTextHit, Point<Pixels>)>,
    pdf_selection: Option<PdfSelection>,
    pdf_link_press: Option<PdfLinkPress>,
    /// The pointer is over a clickable link, so the page surface shows a hand.
    pdf_hover_link: bool,
    /// Bumped whenever a PDF preview is replaced or rotated, so late background
    /// page and thumbnail rasters never paint a stale document or rotation.
    pdf_epoch: u64,
    pdf_scroll: ScrollHandle,
    pdf_thumbs_open: bool,
    pdf_request: Option<Task<()>>,
    pdf_thumbs_request: Option<Task<()>>,
    video_fullscreen: bool,
    pip: Option<PipVideo>,
    pip_drag: Option<(Point<Pixels>, (f32, f32))>,
    audio_position: Entity<SliderState>,
    audio_volume: Entity<SliderState>,
    audio_scrub: bool,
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
    manager_scroll: VirtualListScrollHandle,
    manager_row_heights: Rc<RefCell<HashMap<u64, f32>>>,
    request: Option<Task<()>>,
    reader: Option<Task<()>>,
    download_request: Option<Task<()>>,
    audio_request: Option<Task<()>>,
    video_request: Option<Task<()>>,
    media_epoch: u64,
    storage: Option<Task<()>>,
    _focus_events: Vec<Subscription>,
    _password_events: Vec<Subscription>,
    _search_events: Vec<Subscription>,
    _audio_events: Vec<Subscription>,
}

impl FilesCell {
    #[expect(
        clippy::too_many_arguments,
        reason = "Initializes explicit cell identity, display context and GPUI focus ownership"
    )]
    pub(crate) fn new(
        binding: session::Session,
        actor: Uuid,
        board: Uuid,
        accepted: &TypedCell,
        title: &str,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_context(
            binding,
            actor,
            board,
            Some(accepted.column_id),
            accepted.item_id,
            match accepted.value {
                CellValue::Files(count) => count,
                _ => 0,
            },
            title,
            name,
            w,
            cx,
        )
    }

    pub(crate) fn new_item(
        binding: session::Session,
        actor: Uuid,
        board: Uuid,
        item: Uuid,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_context(binding, actor, board, None, item, 0, "Files", name, w, cx)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Initializes one cell or item attachment context in the existing preview owner"
    )]
    fn new_context(
        binding: session::Session,
        actor: Uuid,
        board: Uuid,
        column: Option<Uuid>,
        item: Uuid,
        count: u64,
        title: &str,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::item::prepare_rich_text_fonts(cx);
        let focus = cx.focus_handle().tab_stop(true);
        let owner = cx.weak_entity();
        let focused = w.on_focus_in(&focus, cx, move |_, cx| {
            let _ = owner.update(cx, |_, cx| cx.notify());
        });
        let owner = cx.weak_entity();
        let blurred = w.on_focus_out(&focus, cx, move |_, _, cx| {
            let _ = owner.update(cx, |_, cx| cx.notify());
        });
        let pdf_password = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("PDF password")
                .masked(true)
        });
        let password_events = cx.subscribe_in(&pdf_password, w, |cell, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let password = cell.pdf_password.read(cx).value().to_string();
                cell.unlock_pdf(password, w, cx);
            }
        });
        let pdf_search = cx.new(|cx| InputState::new(w, cx).placeholder("Search document"));
        let search_events = cx.subscribe_in(&pdf_search, w, |cell, _, event, w, cx| match event {
            InputEvent::Change => cell.refresh_pdf_search(w, cx),
            InputEvent::PressEnter { .. } => cell.step_pdf_match(1, w, cx),
            _ => (),
        });
        let audio_position = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(1.)
                .step(0.001)
                .default_value(0f32)
        });
        let audio_volume = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(1.)
                .step(0.01)
                .default_value(1f32)
        });
        let mut audio_events = Vec::new();
        audio_events.push(cx.subscribe_in(
            &audio_position,
            w,
            |cell, _, event: &SliderEvent, w, cx| {
                let (SliderEvent::Change(SliderValue::Single(fraction))
                | SliderEvent::Release(SliderValue::Single(fraction))) = event
                else {
                    return;
                };
                cell.audio_scrub = matches!(event, SliderEvent::Change(_));
                cell.seek_media(f64::from(*fraction), w, cx);
            },
        ));
        audio_events.push(cx.subscribe_in(
            &audio_volume,
            w,
            |cell, _, event: &SliderEvent, _, cx| {
                let (SliderEvent::Change(SliderValue::Single(volume))
                | SliderEvent::Release(SliderValue::Single(volume))) = event
                else {
                    return;
                };
                cell.set_media_volume(f64::from(*volume), cx);
            },
        ));
        Self {
            binding,
            board,
            column,
            item,
            title: title.into(),
            name: name.into(),
            count,
            available: true,
            editable: false,
            blocked: false,
            presentation: UiPresentation::default(),
            focus,
            open: false,
            standalone: false,
            pending_preview: None,
            work: Work::Idle,
            loading: false,
            generation: 0,
            offset: 0,
            page: None,
            preview: None,
            zoom: 1.,
            native_pan: Point::default(),
            native_pan_start: None,
            native_pinch_start: None,
            native_image_bounds: Rc::new(std::cell::Cell::new(Bounds::default())),
            native_opening: false,
            native_open_request: None,
            native_open_leases: Vec::new(),
            native_fallback: String::new(),
            native_safe_top: px(0.),
            native_safe_bottom: px(0.),
            text_preview: None,
            text_raw: true,
            text_selection: None,
            selection_copied: None,
            _text_copy_events: None,
            pdf_password,
            pdf_search,
            pdf_text: None,
            pdf_text_error: false,
            pdf_text_request: None,
            pdf_matches: Vec::new(),
            pdf_match_index: None,
            pdf_reveal_pending: false,
            pdf_focus: cx.focus_handle(),
            pdf_drag: None,
            pdf_selection: None,
            pdf_link_press: None,
            pdf_hover_link: false,
            pdf_epoch: 0,
            pdf_scroll: ScrollHandle::new(),
            pdf_thumbs_open: true,
            pdf_request: None,
            pdf_thumbs_request: None,
            video_fullscreen: false,
            pip: None,
            pip_drag: None,
            audio_position,
            audio_volume,
            audio_scrub: false,
            downloading: false,
            error: None,
            pending_files: Vec::new(),
            key: column.map_or_else(String::new, |column| {
                format!("column-files:{actor}:{board}:{column}:{item}")
            }),
            loaded: false,
            stored: None,
            wanted: None,
            storing: false,
            storage_failed: false,
            scroll: ScrollHandle::new(),
            manager_scroll: VirtualListScrollHandle::new(),
            manager_row_heights: Rc::new(RefCell::new(HashMap::new())),
            request: None,
            reader: None,
            download_request: None,
            audio_request: None,
            video_request: None,
            media_epoch: 0,
            storage: None,
            _focus_events: vec![focused, blurred],
            _password_events: vec![password_events],
            _search_events: vec![search_events],
            _audio_events: audio_events,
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
    pub(crate) fn configure(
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
    pub(crate) fn set_preview_safe_area(
        &mut self,
        top: Pixels,
        bottom: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.native_safe_top = top.max(px(0.));
        self.native_safe_bottom = bottom.max(px(0.));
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
        self.error = Some(if error == EditError::InvalidDraft {
            format!(
                "The file was rejected. Use a file of up to {} MiB and try again.",
                MAX_FILE_BYTES / 1024 / 1024
            )
        } else {
            match error {
                EditError::Conflict => {
                    "This item or column changed. Reload files, then retry your retained selection."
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
            .into()
        });
        if matches!(
            error,
            EditError::PermissionDenied | EditError::SessionRejected
        ) {
            cx.emit(FilesEvent::AccessLost(error));
        }
    }
    /// Every PDF surface (page cache window, thumbnails, search and text) is
    /// replaced with the next document. Bumping the epoch makes late background
    /// results drop instead of painting into the new preview.
    fn reset_pdf_view(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.pdf_epoch = self.pdf_epoch.wrapping_add(1);
        self.pdf_request = None;
        self.pdf_thumbs_request = None;
        self.pdf_text_request = None;
        self.pdf_text = None;
        self.pdf_text_error = false;
        self.pdf_matches.clear();
        self.pdf_match_index = None;
        self.pdf_reveal_pending = false;
        self.pdf_drag = None;
        self.pdf_selection = None;
        self.pdf_thumbs_open = !self.presentation.is_touch();
        self.pdf_search
            .update(cx, |input, cx| input.set_value("", w, cx));
        self.pdf_password
            .update(cx, |input, cx| input.set_value("", w, cx));
    }

    /// Fullscreen and picture-in-picture belong to one video preview. Closing or
    /// replacing the preview drops both surfaces and stops their frame loop.
    fn reset_video_surfaces(&mut self) {
        self.video_fullscreen = false;
        self.pip = None;
        self.pip_drag = None;
    }

    fn open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.open || self.blocked || !self.available {
            return;
        }
        self.open = true;
        self.standalone = false;
        self.pending_preview = None;
        self.offset = 0;
        self.preview = None;
        self._text_copy_events = None;
        self.text_selection = None;
        self.selection_copied = None;
        self.text_preview = None;
        self.text_raw = true;
        self.error = None;
        self.reset_pdf_view(w, cx);
        self.reset_video_surfaces();
        self.ensure_text_copy_events(w, cx);
        self.load(w, cx);
        if !self.loaded {
            self.recover(w, cx);
        }
        self.show_dialog(w, cx);
        cx.notify();
    }
    /// Open the shared preview dialog directly for one file. The Files manager is
    /// not shown first, so item Files, update and search surfaces reuse the exact
    /// same renderer, zoom, PDF, media and Download behaviour as the board cell.
    pub(crate) fn open_file(&mut self, file: &FileEntry, w: &mut Window, cx: &mut Context<Self>) {
        if self.open || self.blocked || !self.available {
            return;
        }
        self.open = true;
        self.standalone = true;
        self.pending_preview = Some(file.id);
        self.offset = 0;
        self.preview = Some(Preview {
            file: file.clone(),
            state: PreviewState::Loading,
            original: None,
        });
        self.error = None;
        self.reset_pdf_view(w, cx);
        self.reset_video_surfaces();
        self.load(w, cx);
        if self.presentation.is_touch() {
            self.focus.focus(w, cx);
            w.dismiss_virtual_keyboard();
        } else {
            self.show_dialog(w, cx);
        }
        cx.notify();
    }
    pub(crate) fn native_preview_open(&self) -> bool {
        self.open && self.standalone && self.presentation.is_touch()
    }

    pub(crate) fn close_preview(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.standalone = false;
        self.pending_preview = None;
        self.preview = None;
        self.request = None;
        self._text_copy_events = None;
        self.text_selection = None;
        self.selection_copied = None;
        self.text_preview = None;
        self.text_raw = true;
        self.reader = None;
        self.loading = false;
        self.work = Work::Idle;
        self.generation = self.generation.wrapping_add(1);
        self.media_epoch = self.media_epoch.wrapping_add(1);
        self.audio_request = None;
        self.video_request = None;
        self.native_open_request = None;
        self.native_opening = false;
        self.native_open_leases.clear();
        self.native_fallback.clear();
        self.reset_native_zoom();
        self.reset_pdf_view(w, cx);
        self.reset_video_surfaces();
        cx.emit(FilesEvent::PreviewClosed);
        cx.notify();
    }

    fn reset_native_zoom(&mut self) {
        self.zoom = 1.;
        self.native_pan = Point::default();
        self.native_pan_start = None;
        self.native_pinch_start = None;
    }

    fn pan_native_image(&mut self, position: Point<Pixels>) {
        let Some((start, pan)) = self.native_pan_start else {
            return;
        };
        let bounds = self.native_image_bounds.get();
        let x = bounds.size.width * (self.zoom - 1.) / 2.;
        let y = bounds.size.height * (self.zoom - 1.) / 2.;
        self.native_pan = point(
            (pan.x + position.x - start.x).clamp(-x, x),
            (pan.y + position.y - start.y).clamp(-y, y),
        );
    }

    fn native_image(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(Preview {
            state: PreviewState::Image(image),
            ..
        }) = &self.preview
        else {
            return div().into_any_element();
        };
        let bounds = self.native_image_bounds.clone();
        let owner = cx.entity();
        let gestures = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let touch = owner.clone();
                window.on_mouse_event(
                    move |event: &gpui_kit::TouchDragEvent, phase, window, cx| {
                        if !phase.bubble() {
                            return;
                        }
                        touch.update(cx, |cell, cx| {
                            if !cell.native_preview_open() || cell.zoom <= 1. {
                                return;
                            }
                            match event.phase {
                                TouchPhase::Started
                                    if hitbox.is_hovered(window) && !window.default_prevented() =>
                                {
                                    cell.native_pan_start =
                                        Some((event.start_position, cell.native_pan));
                                }
                                TouchPhase::Moved if cell.native_pan_start.is_some() => {
                                    cell.pan_native_image(event.position)
                                }
                                TouchPhase::Ended | TouchPhase::Cancelled => {
                                    cell.native_pan_start = None;
                                }
                                _ => return,
                            }
                            window.prevent_default();
                            cx.stop_propagation();
                            cx.notify();
                        });
                    },
                );
                let motion = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.bubble() && event.dragging() {
                        motion.update(cx, |cell, cx| {
                            if cell.native_preview_open()
                                && cell.zoom > 1.
                                && cell.native_pan_start.is_some()
                            {
                                cell.pan_native_image(event.position);
                                cx.notify();
                            }
                        });
                    }
                });
                let release = owner.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() && event.button == MouseButton::Left {
                        release.update(cx, |cell, _| cell.native_pan_start = None);
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        div()
            .id("native-file-preview-picture")
            .test_support()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .on_prepaint(move |value, _, _| bounds.set(value))
            .on_click(cx.listener(|cell, event: &gpui_kit::ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    if cell.zoom > 1. {
                        cell.reset_native_zoom();
                    } else {
                        cell.zoom = 2.5;
                    }
                    cx.notify();
                }
            }))
            .on_pinch(cx.listener(|cell, event: &gpui_kit::PinchEvent, w, cx| {
                match event.phase {
                    TouchPhase::Started => cell.native_pinch_start = Some(cell.zoom),
                    TouchPhase::Moved => cell.zoom = (cell.zoom * (1. + event.delta)).clamp(1., 5.),
                    TouchPhase::Cancelled => {
                        cell.zoom = cell.native_pinch_start.take().unwrap_or(cell.zoom);
                    }
                    TouchPhase::Ended => {
                        cell.native_pinch_start = None;
                    }
                }
                if cell.zoom <= 1. {
                    cell.native_pan = Point::default();
                }
                w.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|cell, event: &MouseDownEvent, _, _| {
                    if cell.zoom > 1. {
                        cell.native_pan_start = Some((event.position, cell.native_pan));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|cell, event: &MouseMoveEvent, _, cx| {
                if event.dragging() && cell.zoom > 1. {
                    cell.pan_native_image(event.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|cell, _, _, _| {
                    cell.native_pan_start = None;
                }),
            )
            .child(
                img(image.source())
                    .object_fit(ObjectFit::Contain)
                    .id("column-file-preview-image")
                    .test_support()
                    .flex_shrink_0()
                    .w(gpui_kit::relative(self.zoom))
                    .h(gpui_kit::relative(self.zoom))
                    .relative()
                    .left(self.native_pan.x)
                    .top(self.native_pan.y),
            )
            .child(gestures)
            .into_any_element()
    }

    fn native_open_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.native_opening || !self.native_preview_open() {
            return;
        }
        let Some(preview) = &self.preview else {
            return;
        };
        let Some(bytes) = &preview.original else {
            return;
        };
        let id = preview.file.id;
        let file_name = preview.file.name.clone();
        let download = session::FileDownload::new(
            file_name.clone(),
            preview.file.content_type.clone(),
            bytes.as_ref().clone(),
        );
        let opened = self.binding.open_file(download);
        let epoch = self.media_epoch;
        self.native_opening = true;
        self.native_fallback = "Choose an app. If you cancel, you can try again.".into();
        self.native_open_request = Some(cx.spawn_in(w, async move |owner, cx| {
            let result = opened.await;
            let _ = owner.update_in(cx, |cell, _, cx| {
                if !cell.native_preview_open()
                    || cell.media_epoch != epoch
                    || !cell
                        .preview
                        .as_ref()
                        .is_some_and(|preview| preview.file.id == id)
                {
                    return;
                }
                cell.native_open_request = None;
                cell.native_opening = false;
                match result {
                    Ok(Some(lease)) => {
                        cell.native_open_leases.push(lease);
                        cell.native_fallback =
                            "If the file did not open or you cancelled, you can try again.".into();
                    }
                    Ok(None) => {
                        cell.native_fallback =
                            format!("No app on this device can open {file_name}.")
                    }
                    Err(error) => cell.native_fallback = error,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn ensure_text_copy_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open
            || self._text_copy_events.is_some()
            || !self.preview.as_ref().is_some_and(|preview| {
                matches!(preview.state, PreviewState::Text(_))
                    || preview_kind(&preview.file.content_type, &preview.file.name)
                        == PreviewKind::Text
            })
        {
            return;
        }
        let owner = cx.weak_entity();
        let context = window.to_async(cx);
        self._text_copy_events = self.binding.subscribe_rich_copy(Rc::new(move |cut| {
            if cut {
                return None;
            }
            let mut context = context.clone();
            context
                .update(|window, cx| {
                    owner
                        .update(cx, |cell, cx| {
                            if !cell.open
                                || !cell.preview.as_ref().is_some_and(|preview| {
                                    matches!(preview.state, PreviewState::Text(_))
                                })
                            {
                                return None;
                            }
                            let text = gpui_kit::base::TextSelection::selected_text(window, cx);
                            (!text.is_empty()).then_some(session::ClipboardPaste {
                                text,
                                html: None,
                                files: Vec::new(),
                                deferred_files: None,
                            })
                        })
                        .ok()
                        .flatten()
                })
                .ok()
                .flatten()
        }));
    }

    fn text_modes(&self, native: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.text_preview.as_ref()?;
        if text.format == text::Format::Plain {
            return None;
        }
        let available = text.available(native);
        let raw = self.text_raw || !available;
        let button = |id, label: &'static str, is_raw: bool| {
            let selected = raw == is_raw;
            Button::new(id)
                .label(label)
                .selected(selected)
                .disabled(!is_raw && !available)
                .when(native, |button| {
                    button
                        .h(px(44.))
                        .rounded(px(22.))
                        // ViewerAction specifies these colors even when its
                        // formatted mode is disabled. Keep the reference's
                        // unselected opacity instead of GPUI's muted colors.
                        .text_color(cx.theme().foreground)
                        .bg(cx.theme().accent)
                        .border_0()
                        .font_weight(if selected {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .opacity(if selected { 1. } else { 0.7 })
                })
                .when(!native, |button| {
                    button
                        .h_auto()
                        .py(px(5.))
                        .px(px(12.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(px(5.))
                        .when(selected, |button| {
                            button
                                .text_color(cx.theme().primary)
                                .bg(cx.theme().selection)
                                .border_color(cx.theme().primary)
                        })
                })
                .on_click(cx.listener(move |cell, _, _, cx| {
                    cell.text_raw = is_raw;
                    cell.text_selection = None;
                    cell.selection_copied = None;
                    cx.notify();
                }))
        };
        Some(
            div()
                .id("file-text-modes")
                .test_support()
                .role(Role::Group)
                .aria_label("Text preview mode")
                .flex()
                .gap(px(if native { 8. } else { 6. }))
                .when(native, |row| row.justify_center())
                .when(!native, |row| row.mb(px(8.)))
                .child(button("file-text-mode-formatted", text.caption(), false))
                .child(button("file-text-mode-raw", "Raw", true))
                .into_any_element(),
        )
    }

    fn copy_text_selection(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(preview) = &self.preview else { return };
        let selection = (preview.file.id, self.text_raw, text);
        let write = self.binding.copy_text_to_clipboard(selection.2.clone(), cx);
        self.text_selection = Some(selection.clone());
        cx.spawn(async move |owner, cx| {
            let copied = write.await;
            _ = owner.update(cx, |cell, cx| {
                if cell.text_selection.as_ref() == Some(&selection) {
                    cell.selection_copied = Some(copied);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn text_touch_events(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, (), w, _| {
                // GPUI consumes the long press when it selects a word. Read
                // its result after dispatch, including the final drag range.
                let handles = owner.clone();
                w.on_mouse_event(move |event: &gpui_kit::TouchDragEvent, phase, w, cx| {
                    if phase.capture()
                        && matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled)
                        && gpui_kit::base::TextSelection::touch_selection(w, cx).is_some()
                    {
                        let owner = handles.clone();
                        w.defer(cx, move |w, cx| {
                            _ = owner.update(cx, |cell, cx| cell.remember_selection(w, cx));
                        });
                    }
                });
                w.on_mouse_event(move |event: &LongPressEvent, phase, w, cx| {
                    if !phase.capture()
                        || !matches!(event.phase, TouchPhase::Started | TouchPhase::Ended)
                    {
                        return;
                    }
                    let owner = owner.clone();
                    w.defer(cx, move |w, cx| {
                        _ = owner.update(cx, |cell, cx| cell.remember_selection(w, cx));
                    });
                });
            },
        )
        .absolute()
        .size(px(1.))
    }

    fn remember_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let text = gpui_kit::base::TextSelection::selected_text(w, cx);
        self.text_selection = self
            .preview
            .as_ref()
            .filter(|_| !text.is_empty())
            .map(|preview| (preview.file.id, self.text_raw, text));
        self.selection_copied = None;
        cx.notify();
    }

    fn copy_selection_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let (id, raw, _) = self.text_selection.as_ref()?;
        if self.preview.as_ref()?.file.id != *id || self.text_raw != *raw {
            return None;
        }
        Some(
            Button::new("preview-copy-selection")
                .small()
                .label(match self.selection_copied {
                    Some(true) => "Copied",
                    Some(false) => "Retry copy",
                    None => "Copy selection",
                })
                .on_click(cx.listener(|cell, _, _, cx| {
                    if let Some((_, _, text)) = &cell.text_selection {
                        cell.copy_text_selection(text.clone(), cx);
                    }
                })),
        )
    }
    fn text_body(&self, source: &str, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let notice = self
            .text_preview
            .as_ref()
            .map_or_else(String::new, |text| text.notice(false, self.text_raw));
        let content = if let Some(text) = &self.text_preview {
            text.body(source, self.text_raw, false, w, cx)
        } else {
            text::raw_text(source, false, false, w)
        };
        div()
            .id("column-file-preview-text")
            .test_support()
            .track_focus(&self.pdf_focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|cell, _, w, cx| cell.pdf_focus.focus(w, cx)),
            )
            .capture_key_down(cx.listener(|cell, event: &KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                if key.key.eq_ignore_ascii_case("c")
                    && (key.modifiers.control || key.modifiers.platform)
                    && !key.modifiers.alt
                    && !key.modifiers.shift
                {
                    let text = gpui_kit::base::TextSelection::selected_text(w, cx);
                    if !text.is_empty() {
                        cell.copy_text_selection(text, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                }
            }))
            .w_full()
            .min_w_0()
            .when(self.standalone, |body| body.h_full().min_h_0())
            .when(!self.standalone, |body| {
                body.h((w.viewport_size().height - w.rem_size() * 15.).max(px(160.)))
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(self.text_modes(false, cx))
                    .children(self.copy_selection_button(cx)),
            )
            .when(!notice.is_empty(), |body| {
                body.child(
                    div()
                        .id("file-text-notice")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(notice.clone())
                        .mb(px(10.))
                        .text_size(px(12.))
                        .line_height(px(14.))
                        .text_color(cx.theme().muted_foreground)
                        .child(notice),
                )
            })
            .child(
                div()
                    .id("file-text-body-scroll")
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|cell, _, w, cx| cell.remember_selection(w, cx)),
                    )
                    .when(self.presentation.is_touch(), |body| {
                        body.child(self.text_touch_events(cx))
                    })
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_scroll()
                    .child(content),
            )
            .into_any_element()
    }

    pub(crate) fn native_preview_overlay(
        &self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.native_preview_open() {
            return div().into_any_element();
        }
        let preview = self.preview.as_ref();
        let name = preview
            .map(|preview| preview.file.name.clone())
            .or_else(|| {
                self.pending_preview.and_then(|id| {
                    self.page
                        .as_ref()?
                        .files
                        .iter()
                        .find(|file| file.id == id)
                        .map(|file| file.name.clone())
                })
            })
            .unwrap_or_else(|| self.name.clone());
        let image = preview.is_some_and(|preview| matches!(preview.state, PreviewState::Image(_)));
        let original = preview.is_some_and(|preview| preview.original.is_some());
        let loading = self.loading || self.work == Work::Preview;
        let visible = w.fully_visible_bounds();
        let viewport = w.viewport_size();
        let mut footer = div()
            .id("native-file-preview-footer")
            .test_support()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(16.))
            .py(px(8.))
            .bg(gpui_kit::rgba(0x000000cc));
        footer = footer.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .justify_center()
                .children(self.text_modes(true, cx))
                .children(self.copy_selection_button(cx)),
        );
        let fallback = if !self.native_fallback.is_empty() {
            self.native_fallback.clone()
        } else if preview.is_some_and(|preview| matches!(preview.state, PreviewState::Text(_))) {
            self.text_preview.as_ref().map_or_else(
                || "Raw text · original file unchanged".into(),
                |text| text.notice(true, self.text_raw),
            )
        } else {
            String::new()
        };
        footer = footer.child(
            div()
                .id("native-file-preview-fallback")
                .test_support()
                .aria_label(fallback.clone())
                .text_size(px(12.))
                .text_color(gpui_kit::rgb(0xcccccc))
                .child(fallback),
        );
        footer = footer.child(
            div()
                .flex()
                .justify_center()
                .gap(px(8.))
                .when(image, |row| {
                    row.child(
                        Button::new("native-file-preview-reset")
                            .label("Reset zoom")
                            .h(px(44.))
                            .rounded(px(22.))
                            .on_click(cx.listener(|cell, _, _, cx| {
                                cell.reset_native_zoom();
                                cx.notify();
                            })),
                    )
                })
                .when(original && self.binding.has_file_opener(), |row| {
                    row.child(
                        Button::new("native-file-preview-open")
                            .label("Open in another app")
                            .h(px(44.))
                            .rounded(px(22.))
                            .disabled(self.native_opening)
                            .on_click(cx.listener(|cell, _, w, cx| cell.native_open_file(w, cx))),
                    )
                }),
        );
        let content = if image {
            self.native_image(cx)
        } else if let Some(Preview {
            state: PreviewState::Text(text),
            ..
        }) = preview
        {
            div()
                .id("column-file-preview-text")
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|cell, _, w, cx| cell.remember_selection(w, cx)),
                )
                .when(self.presentation.is_touch(), |body| {
                    body.child(self.text_touch_events(cx))
                })
                .test_support()
                .size_full()
                .overflow_x_hidden()
                .overflow_y_scroll()
                .child(if let Some(derived) = &self.text_preview {
                    derived.body(text, self.text_raw, true, w, cx)
                } else {
                    text::raw_text(text, true, false, w)
                })
                .into_any_element()
        } else {
            let note = self
                .error
                .clone()
                .map(|error| format!("The file could not be opened. {error}"))
                .or_else(|| {
                    preview.and_then(|preview| match &preview.state {
                        PreviewState::Note(note) => Some(note.clone()),
                        _ => None,
                    })
                })
                .unwrap_or_default();
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(16.))
                        .p(px(24.))
                        .max_w(px(360.))
                        .when(loading, |body| {
                            body.child(gpui_kit::component::spinner::Spinner::new())
                        })
                        .child(
                            div()
                                .id("native-file-preview-message")
                                .test_support()
                                .aria_label(note.clone())
                                .text_center()
                                .text_size(px(15.))
                                .child(note),
                        )
                        .when(self.error.is_some(), |body| {
                            body.child(
                                Button::new("native-file-preview-retry")
                                    .label("Retry")
                                    .h(px(44.))
                                    .rounded(px(22.))
                                    .on_click(cx.listener(|cell, _, w, cx| {
                                        if let Some(id) = cell
                                            .preview
                                            .as_ref()
                                            .map(|preview| preview.file.id)
                                            .or(cell.pending_preview)
                                        {
                                            if cell.page.as_ref().is_some_and(|page| {
                                                page.files.iter().any(|file| file.id == id)
                                            }) {
                                                cell.preview(id, w, cx);
                                            } else {
                                                cell.load(w, cx);
                                            }
                                        } else {
                                            cell.load(w, cx);
                                        }
                                    })),
                            )
                        }),
                )
                .into_any_element()
        };
        let surface = div()
            .id("native-file-preview")
            .test_support()
            .occlude()
            .size_full()
            .flex()
            .flex_col()
            .pt(self.native_safe_top.max(visible.top()))
            .pb(self
                .native_safe_bottom
                .max(viewport.height - visible.bottom()))
            .pl(visible.left())
            .pr(viewport.width - visible.right())
            .bg(gpui_kit::rgb(0x000000))
            .text_color(gpui_kit::rgb(0xffffff))
            .child(
                div()
                    .id("native-file-preview-header")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(8.))
                    .bg(gpui_kit::rgba(0x000000cc))
                    .child(
                        div()
                            .id("native-file-preview-name")
                            .test_support()
                            .aria_label(name.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(px(14.))
                            .child(name),
                    )
                    .child(
                        Button::new("native-file-preview-close")
                            .label("Close")
                            .h(px(44.))
                            .rounded(px(22.))
                            .on_click(cx.listener(|cell, _, w, cx| {
                                w.prevent_default();
                                cx.stop_propagation();
                                cell.close_preview(w, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(content),
            )
            .child(footer);
        let close = cx.weak_entity();
        gpui_kit::base::Dialog::new(cx)
            .focus_handle(self.focus.clone())
            .accessibility_label("File viewer")
            .close_on_backdrop_press(false)
            .on_ok(|_, _, _| false)
            .request_close(move |_, w, cx| {
                let _ = close.update(cx, |cell, cx| cell.close_preview(w, cx));
            })
            .popup(surface)
            .into_any_element()
    }
    fn show_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.ensure_text_copy_events(w, cx);
        let owner = cx.weak_entity();
        w.open_dialog(cx, move |dialog, w, cx| {
            let close = owner.clone();
            let cancel = owner.clone();
            let Some((title, busy, standalone, content)) = owner
                .update(cx, |cell, cx| {
                    let title = cell.preview.as_ref().map_or_else(
                        || format!("{} · Files", cell.title),
                        |preview| preview.file.name.clone(),
                    );
                    (
                        title,
                        cell.pending(),
                        cell.standalone,
                        cell.render_manager(w, cx),
                    )
                })
                .ok()
            else {
                return dialog;
            };
            let touch = owner
                .read_with(cx, |cell, _| cell.presentation.is_touch())
                .unwrap_or(false);
            // The reference's standalone FilePreview is min(1050px, 100vw - 24px);
            // its Files manager is the wider structure dialog.
            let rem = w.rem_size();
            let width = if standalone {
                (w.viewport_size().width - rem * if touch { 1.5 } else { 1.5 }).min(rem * 65.625)
            } else {
                (w.viewport_size().width - rem * if touch { 2. } else { 6.25 }).min(rem * 73.75)
            }
            .max(rem * 16.);
            let header_close = owner.clone();
            let compact = w.viewport_size().width <= px(700.);
            let standalone_surface = standalone.then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap_0()
                    .w_full()
                    .min_h_0()
                    .child(
                        div()
                            .id("file-preview-header")
                            .test_support()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(if compact { 14. } else { 24. }))
                            .py(px(if compact { 14. } else { 20. }))
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("file-preview-title")
                                    .test_support()
                                    .aria_label(title.clone())
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(if compact { 18. } else { 21. }))
                                    .line_height(px(32.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title.clone()),
                            )
                            .child(
                                Button::new("column-file-preview-close")
                                    .text()
                                    .size(px(32.))
                                    .p_0()
                                    .accessibility_label(format!("Close {title}"))
                                    .child(
                                        Icon::new(gpui_kit::assets::IconName::Close).size(px(20.)),
                                    )
                                    .on_click(move |_, w, cx| {
                                        w.prevent_default();
                                        cx.stop_propagation();
                                        let _ = header_close
                                            .update(cx, |cell, cx| cell.close_preview(w, cx));
                                        w.close_dialog(cx);
                                    }),
                            ),
                    )
                    .into_any_element()
            });
            dialog
                .when(!touch && crate::item::rich_text_fonts_ready(cx), |dialog| {
                    dialog.font_family("Figtree")
                })
                .when(!standalone, |dialog| {
                    dialog.title(
                        div()
                            .w_full()
                            .pb_4()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(title),
                    )
                })
                .width(width)
                .centered()
                .when(!standalone, |dialog| dialog.p_6())
                .when(standalone, |dialog| {
                    dialog
                        .p_0()
                        .gap_0()
                        .border_0()
                        .rounded(px(12.))
                        .shadow(vec![
                            gpui_kit::BoxShadow::new(
                                px(0.),
                                px(16.),
                                gpui_kit::rgba(0x00000055).into(),
                            )
                            .blur_radius(px(70.)),
                        ])
                })
                .close_button(!standalone && !busy)
                .overlay_closable(standalone)
                .keyboard(standalone || !busy)
                .child(if let Some(surface) = standalone_surface {
                    div()
                        .id("file-preview-standalone")
                        .test_support()
                        .flex()
                        .flex_col()
                        .gap_0()
                        .w_full()
                        .min_h_0()
                        .child(surface)
                        .child(content)
                        .into_any_element()
                } else {
                    content
                })
                .on_cancel(move |_, w, cx| {
                    let _ = cancel.update(cx, |cell, cx| cell.cancel(w, cx));
                    false
                })
                .on_close(move |_, w, cx| {
                    let _ = close.update(cx, |cell, cx| {
                        cell.open = false;
                        cell.standalone = false;
                        cell.pending_preview = None;
                        cell.preview = None;
                        cell._text_copy_events = None;
                        cell.text_selection = None;
                        cell.selection_copied = None;
                        cell.text_preview = None;
                        cell.text_raw = true;
                        cell.zoom = 1.;
                        cell.video_request = None;
                        cell.reset_pdf_view(w, cx);
                        cell.reset_video_surfaces();
                        cell.media_epoch = cell.media_epoch.wrapping_add(1);
                        cell.focus.focus(w, cx);
                        cx.notify();
                    });
                })
        });
    }
    pub(super) fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return false;
        }
        if self.native_preview_open() {
            self.close_preview(w, cx);
            return true;
        }
        if self.pending() && !self.standalone {
            return true;
        }
        // Escape restores a fullscreen video to the in-dialog preview before it
        // closes the preview or the manager.
        if self.video_fullscreen {
            self.video_fullscreen = false;
            cx.notify();
            return true;
        }
        if self.pip.take().is_some() {
            self.pip_drag = None;
            cx.notify();
            return true;
        }
        if self.standalone {
            self.close_preview(w, cx);
            w.close_dialog(cx);
            return true;
        }
        if !self.standalone && self.preview.take().is_some() {
            self._text_copy_events = None;
            self.text_selection = None;
            self.selection_copied = None;
            self.text_preview = None;
            self.text_raw = true;
            self.video_request = None;
            self.media_epoch = self.media_epoch.wrapping_add(1);
            self.reset_pdf_view(w, cx);
            self.video_fullscreen = false;
            self.pip_drag = None;
            // A floating video outlives the manager view, so its frame loop keeps
            // running after Back to files; everything else stops with the preview.
            if self.pip.as_ref().is_some_and(|pip| pip.video.is_playing()) {
                self.start_video_tick(w, cx);
            }
            cx.notify();
            return true;
        }
        self.open = false;
        self.standalone = false;
        self.pending_preview = None;
        self.preview = None;
        self.reader = None;
        self._text_copy_events = None;
        self.text_selection = None;
        self.selection_copied = None;
        self.text_preview = None;
        self.text_raw = true;
        self.reset_video_surfaces();
        self.pdf_epoch = self.pdf_epoch.wrapping_add(1);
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
        if self.native_preview_open() {
            self.error = None;
        }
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
            let result = match column {
                Some(column) => {
                    session::read_files(&binding, board, column, item, offset, &executor).await
                }
                None => session::read_item_files(&binding, board, item, offset, &executor).await,
            };
            let _ = cell.update_in(cx, |cell, w, cx| {
                if cell.generation != generation {
                    return;
                }
                cell.loading = false;
                match result {
                    Ok(page) => {
                        cell.count = page.total_count;
                        cell.page = Some(page);
                        cell.error = None;
                        if let Some(file) = cell.pending_preview.take() {
                            cell.preview(file, w, cx);
                        }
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
        let Some(column) = self.column else {
            return;
        };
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
            column,
            self.item,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            for selected in files {
                if selected.size > MAX_FILE_BYTES {
                    let _ = cell.update_in(cx, |cell, _, cx| { cell.error = Some(format!("{} exceeds the {} MiB file limit. Your remaining selection is retained.", selected.name, MAX_FILE_BYTES / 1024 / 1024)); cx.notify(); });
                    break;
                }
                // Read current revisions before *each* independent upload, including retries.
                let current = match session::read_files(&binding, board, column, item, 0, &executor).await {
                    Ok(current) => current,
                    Err(error) => { let _ = cell.update_in(cx, |cell, _, cx| cell.fail(error, cx)); break; }
                };
                let bytes = match selected.selected.as_ref().expect("ready selection").read().await {
                    Ok(bytes) if bytes.len() as u64 == selected.size && bytes.len() as u64 <= MAX_FILE_BYTES => bytes,
                    Ok(_) => { let _ = cell.update_in(cx, |cell, _, cx| { cell.error = Some(format!("A selected file changed or exceeds {} MiB. Reselect it before uploading.", MAX_FILE_BYTES / 1024 / 1024)); cx.notify(); }); break; }
                    Err(error) => { let _ = cell.update_in(cx, |cell, _, cx| { cell.error = Some(error); cx.notify(); }); break; }
                };
                let Some(column_revision) = current.column_revision else {
                    let _ = cell.update_in(cx, |cell, _, cx| cell.fail(EditError::Transport, cx));
                    break;
                };
                let input = UploadColumnFile::new(selected.id, selected.name, bytes, current.item_revision, column_revision);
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
    /// The native item tile menu invokes the same removal operation as the
    /// Files manager, using its accepted item-gallery page for admission.
    pub(crate) fn remove_from_item(
        &mut self,
        page: FilePage,
        id: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.column.is_some()
            || page.column_id.is_some()
            || page.column_revision.is_some()
            || page.board_id != self.board
            || page.item_id != self.item
            || self.pending()
            || !page
                .files
                .iter()
                .any(|file| file.id == id && file.post_id.is_none() && file.can_remove)
        {
            return;
        }
        self.offset = page.offset;
        self.count = page.total_count;
        self.page = Some(page);
        self.remove(id, w, cx);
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
                match column {
                    Some(column) => {
                        let page =
                            session::read_files(&binding, board, column, item, offset, &executor)
                                .await?;
                        let input = RemoveColumnFile::new(
                            page.item_revision,
                            page.column_revision.ok_or(EditError::Transport)?,
                        );
                        session::remove_file(&binding, board, column, item, id, input, &executor)
                            .await
                    }
                    None => {
                        let page =
                            session::read_item_files(&binding, board, item, offset, &executor)
                                .await?;
                        session::remove_item_file(
                            &binding,
                            board,
                            item,
                            id,
                            page.item_revision,
                            &executor,
                        )
                        .await
                    }
                }
            }
            .await;
            let refreshed = match column {
                Some(column) => {
                    session::read_files(&binding, board, column, item, offset, &executor).await
                }
                None => session::read_item_files(&binding, board, item, offset, &executor).await,
            };
            let _ = cell.update_in(cx, |cell, _, cx| {
                cell.work = Work::Idle;
                match result {
                    Ok(()) => cx.emit(FilesEvent::Changed),
                    Err(error) => {
                        cell.fail(error, cx);
                        cx.emit(FilesEvent::RemoveFailed(error));
                    }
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
            if self.standalone && self.work == Work::Preview && !self.storing {
                self.request = None;
                self.work = Work::Idle;
            } else {
                return;
            }
        }
        let Some(file) = self
            .page
            .as_ref()
            .and_then(|page| page.files.iter().find(|file| file.id == id))
            .or_else(|| {
                // Staged attachments and files beyond the first gallery page
                // have their metadata on the post. The byte read still checks
                // access and current publication state on the server.
                self.preview
                    .as_ref()
                    .filter(|p| self.standalone && p.file.id == id)
                    .map(|p| &p.file)
            })
            .cloned()
        else {
            return;
        };
        self.error = None;
        self.zoom = 1.;
        self.native_pan = Point::default();
        self.native_pan_start = None;
        self.native_pinch_start = None;
        self.native_open_request = None;
        self.native_opening = false;
        self.native_open_leases.clear();
        self.native_fallback.clear();
        self.text_selection = None;
        self.selection_copied = None;
        self.text_preview = None;
        self.text_raw = true;
        self.audio_scrub = false;
        self.audio_request = None;
        self.video_request = None;
        self.media_epoch = self.media_epoch.wrapping_add(1);
        self.reset_pdf_view(w, cx);
        self.reset_video_surfaces();
        self.audio_position
            .update(cx, |slider, cx| slider.set_value(0f32, w, cx));
        self.audio_volume
            .update(cx, |slider, cx| slider.set_value(1f32, w, cx));
        let native = self.native_preview_open();
        let plan = if native {
            LoadPlan::Read(preview_kind(&file.content_type, &file.name))
        } else {
            preview_plan(&file.content_type, &file.name, file.size)
        };
        let kind = match plan {
            LoadPlan::Note(note) => {
                self.preview = Some(Preview {
                    original: None,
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
        let ext = extension(&file.name);
        let video_name = file.name.clone();
        self.preview = Some(Preview {
            original: None,
            file,
            state: PreviewState::Loading,
        });
        self.ensure_text_copy_events(w, cx);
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
            let bytes = match column {
                Some(column) => {
                    session::read_file(&binding, board, column, item, id, &executor).await
                }
                None => session::read_item_file(&binding, board, item, id, &executor).await,
            };
            if native {
                let mut original = None;
                let mut problem = None;
                let state = match bytes {
                    Ok(bytes) if bytes.is_empty() => { problem = Some("This file is empty.".into()); PreviewState::Note(String::new()) }
                    Ok(bytes) if bytes.len() > 50 * 1024 * 1024 => {
                        problem = Some("This file exceeds the phone's 50 MiB preview limit.".into()); PreviewState::Note(String::new())
                    }
                    Ok(bytes) => {
                        let bytes = Arc::new(bytes);
                        original = Some(bytes.clone());
                        if kind == PreviewKind::Image || content_type == "application/octet-stream" && matches!(ext.as_str(), "png"|"jpg"|"jpeg"|"gif"|"webp"|"bmp"|"avif") {
                            match still_preview_image(&binding, &content_type, bytes.as_ref().clone(), svg.clone(), &executor).await {
                                Some(image) => PreviewState::Image(PreviewImage::Raster(image)),
                                None => { problem = Some("This image could not be displayed. Open it in another app.".into()); PreviewState::Note(String::new()) }
                            }
                        } else if kind == PreviewKind::Text && bytes.len() as u64 <= TEXT_PREVIEW_BYTES {
                            match String::from_utf8(bytes.as_ref().clone()) {
                                Ok(text) => PreviewState::Text(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()),
                                Err(_) => { problem = Some("This file is not valid UTF-8 text. Open it in another app.".into()); PreviewState::Note(String::new()) }
                            }
                        } else {
                            PreviewState::Note(match kind {
                                PreviewKind::Pdf => "PDF preview is unavailable in this phone's web viewer. Open the PDF in another app.",
                                PreviewKind::Text => "This text file exceeds the 1 MiB text-preview limit. Open it in another app.",
                                _ => "A preview is unavailable for this format. Open the file in another app.",
                            }.into())
                        }
                    }
                    Err(error) => { problem = Some(crate::home::reason(&error).to_owned()); PreviewState::Note(String::new()) }
                };
                let derived = if let PreviewState::Text(raw) = &state {
                    let (raw, name, mime) = (raw.clone(), video_name.clone(), content_type.clone());
                    Some(executor.spawn(async move { text::TextPreview::derive(&raw, &name, &mime) }).await)
                } else { None };
                let _ = cell.update_in(cx, |cell, _, cx| {
                    if !cell.native_preview_open() || !cell.preview.as_ref().is_some_and(|preview| preview.file.id == id) { return; }
                    cell.work = Work::Idle;
                    cell.error = problem;
                    cell.text_raw = derived.as_ref().is_none_or(|text| !text.available(true));
                    cell.text_preview = derived;
                    if let Some(preview) = cell.preview.as_mut() { preview.state = state; preview.original = original; }
                    cx.notify();
                });
                return;
            }
            let rendered = match bytes {
                Ok(bytes) if kind == PreviewKind::Pdf => {
                    let bytes = Arc::new(bytes);
                    let render_bytes = bytes.clone();
                    let render = executor
                        .spawn(async move { render_pdf_page(&render_bytes, 0, 0, "") })
                        .await;
                    Some((bytes, render))
                }
                Ok(bytes) if kind == PreviewKind::Image && content_type == "image/avif" => {
                    let decoded =
                        still_preview_image(&binding, &content_type, bytes, svg.clone(), &executor)
                            .await;
                    let state = match decoded {
                        Some(image) => PreviewState::Image(PreviewImage::Raster(image)),
                        None => PreviewState::Note(IMAGE_FAILED_NOTE.into()),
                    };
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
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = state;
                        }
                        cx.notify();
                    });
                    return;
                }
                Ok(bytes) if kind == PreviewKind::Video => {
                    let name = video_name;
                    let decoded = executor
                        .spawn(async move {
                            let clip = VideoClip::open(bytes, &name)?;
                            let audio = clip.audio_clip();
                            let mut reader = VideoReader::new(clip.clone(), 0.)?;
                            let first = match reader.next_frame() {
                                Some(Ok(frame)) => Some(frame),
                                Some(Err(error)) => return Err(error),
                                None => None,
                            };
                            Ok::<_, String>((clip, audio, first))
                        })
                        .await;
                    let state = match decoded {
                        Ok((clip, audio, first)) => {
                            let audio = audio.and_then(|audio| {
                                binding
                                    .audio_out()
                                    .map(|out| Arc::new(AudioSession::new(audio, out)))
                            });
                            PreviewState::Video(Arc::new(VideoSession::new(clip, audio, first)))
                        }
                        Err(_) => PreviewState::Note(VIDEO_FAILED_NOTE.into()),
                    };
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
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = state;
                        }
                        cx.notify();
                    });
                    return;
                }
                Ok(bytes) if kind == PreviewKind::Archive => {
                    let decoded = executor.spawn(async move { archive_preview(&bytes) }).await;
                    let state = decoded.map_or_else(
                        || PreviewState::Note(ARCHIVE_FAILED_NOTE.into()),
                        |archive| PreviewState::Archive(Arc::new(archive)),
                    );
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
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = state;
                        }
                        cx.notify();
                    });
                    return;
                }
                Ok(bytes) if kind == PreviewKind::Word => {
                    let decoded = executor.spawn(async move { document_lines(&bytes) }).await;
                    let state = decoded.map_or_else(
                        || PreviewState::Note(DOCUMENT_FAILED_NOTE.into()),
                        |lines| PreviewState::Document(Arc::new(lines)),
                    );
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
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = state;
                        }
                        cx.notify();
                    });
                    return;
                }
                Ok(bytes) if kind == PreviewKind::Sheet => {
                    let decoded = executor.spawn(async move { sheet_lines(&bytes) }).await;
                    let state = decoded.map_or_else(
                        || PreviewState::Note(DOCUMENT_FAILED_NOTE.into()),
                        |lines| PreviewState::Document(Arc::new(lines)),
                    );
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
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = state;
                        }
                        cx.notify();
                    });
                    return;
                }
                Ok(bytes) if kind == PreviewKind::Audio => {
                    let decoded = executor
                        .spawn(async move {
                            craft_audio::decode(&bytes, Some(&ext)).map(|(info, buffer)| {
                                AudioClip::new(
                                    info.sample_rate,
                                    info.channels,
                                    buffer.interleaved(),
                                )
                            })
                        })
                        .await;
                    let state = match decoded {
                        Ok(Some(clip)) => match binding.audio_out() {
                            Some(out) => {
                                PreviewState::Audio(Arc::new(AudioSession::new(clip, out)))
                            }
                            None => PreviewState::Note(AUDIO_FAILED_NOTE.into()),
                        },
                        _ => PreviewState::Note(AUDIO_FAILED_NOTE.into()),
                    };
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
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = state;
                        }
                        cx.notify();
                    });
                    return;
                }
                Ok(bytes) => {
                    let original = (kind == PreviewKind::Text).then(|| Arc::new(bytes.clone()));
                    let state = loaded_preview(kind, &content_type, bytes, svg);
                    let derived = if let PreviewState::Text(raw) = &state {
                        let (raw, name, mime) = (raw.clone(), video_name.clone(), content_type.clone());
                        Some(executor.spawn(async move { text::TextPreview::derive(&raw, &name, &mime) }).await)
                    } else { None };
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
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = state;
                            preview.original = original;
                        }
                        cell.text_raw = derived.as_ref().is_none_or(|text| !text.available(false));
                        cell.text_preview = derived;
                        cx.notify();
                    });
                    return;
                }
                Err(error) => {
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
                        // The reference clears the loaded body and keeps the
                        // error banner plus Retry; an empty note is no body.
                        if let Some(preview) = cell.preview.as_mut() {
                            preview.state = PreviewState::Note(String::new());
                        }
                        cell.fail(error, cx);
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.work = Work::Idle;
                if !cell
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.file.id == id)
                {
                    cx.notify();
                    return;
                }
                let Some((bytes, render)) = rendered else {
                    cx.notify();
                    return;
                };
                if let Some(preview) = cell.preview.as_mut() {
                    preview.state = match render {
                        Ok(render) => PreviewState::Pdf(Arc::new(PdfPreview::new(
                            bytes,
                            String::new(),
                            render,
                        ))),
                        Err(PdfFailure::PasswordRequired) => {
                            PreviewState::PdfLocked(Arc::new(PdfLocked {
                                bytes,
                                failed: false,
                            }))
                        }
                        Err(failure) => PreviewState::Note(pdf_message(failure).into()),
                    };
                }
                // A protected document always starts from an empty, focused
                // password prompt rather than a stale attempt for another file.
                if matches!(
                    cell.preview.as_ref().map(|preview| &preview.state),
                    Some(PreviewState::PdfLocked(_))
                ) {
                    cell.pdf_password
                        .update(cx, |input, cx| input.set_value("", w, cx));
                    let focus = cell.pdf_password.read(cx).focus_handle(cx);
                    focus.focus(w, cx);
                }
                if matches!(
                    cell.preview.as_ref().map(|preview| &preview.state),
                    Some(PreviewState::Pdf(_))
                ) {
                    // The next pages and every thumbnail continue off the UI
                    // thread now that the first page has painted.
                    cell.ensure_pdf_pages(0, w, cx);
                    cell.ensure_pdf_thumbnails(w, cx);
                    cell.start_pdf_text(w, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn audio_session(&self) -> Option<Arc<AudioSession>> {
        match self.preview.as_ref()?.state {
            PreviewState::Audio(ref audio) => Some(audio.clone()),
            _ => None,
        }
    }

    fn toggle_audio(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(audio) = self.audio_session() else {
            return;
        };
        audio.toggle();
        if audio.is_playing() {
            self.start_audio_tick(w, cx);
        }
        cx.notify();
    }

    fn toggle_audio_mute(&mut self, cx: &mut Context<Self>) {
        let Some(audio) = self.audio_session() else {
            return;
        };
        audio.toggle_mute();
        cx.notify();
    }

    fn video_session(&self) -> Option<Arc<VideoSession>> {
        match self.preview.as_ref().map(|preview| &preview.state) {
            Some(PreviewState::Video(video)) => Some(video.clone()),
            _ => self.pip.as_ref().map(|pip| pip.video.clone()),
        }
    }

    /// Expand the video to the in-dialog fullscreen surface. The same session and
    /// controls drive it, so play, seek, volume and mute behave identically.
    fn toggle_video_fullscreen(&mut self, cx: &mut Context<Self>) {
        if self.video_session().is_none() {
            return;
        }
        self.video_fullscreen = !self.video_fullscreen;
        if self.video_fullscreen {
            self.pip = None;
            self.pip_drag = None;
        }
        cx.notify();
    }

    /// Float the same decoded frame in a draggable panel. The session is retained
    /// after Back to files, so the files manager stays usable while the video plays.
    fn toggle_video_pip(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self.video_session() else {
            return;
        };
        if self.pip.is_some() {
            self.pip = None;
            self.pip_drag = None;
        } else {
            self.pip = Some(PipVideo {
                video,
                offset: (0., 0.),
            });
            self.video_fullscreen = false;
        }
        cx.notify();
    }

    fn begin_pip_drag(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if self.pip.is_none() {
            return;
        }
        let offset = self.pip.as_ref().map_or((0., 0.), |pip| pip.offset);
        self.pip_drag = Some((event.position, offset));
        cx.notify();
    }

    fn drag_pip(&mut self, event: &MouseMoveEvent, w: &Window, cx: &mut Context<Self>) {
        let Some((origin, base)) = self.pip_drag else {
            return;
        };
        let delta = event.position - origin;
        // The panel rests at the bottom-right. Dragging moves it left and up so
        // its header and controls stay inside the dialog viewport.
        let available_w = (f32::from(w.viewport_size().width) - 320.).max(0.);
        let available_h = (f32::from(w.viewport_size().height) - 340.).max(0.);
        let (x, y) = (
            (base.0 + f32::from(delta.x)).clamp(-available_w, 0.),
            (base.1 + f32::from(delta.y)).clamp(-available_h, 0.),
        );
        if let Some(pip) = self.pip.as_mut() {
            pip.offset = (x, y);
            cx.notify();
        }
    }

    fn end_pip_drag(&mut self, cx: &mut Context<Self>) {
        if self.pip_drag.take().is_some() {
            cx.notify();
        }
    }

    fn toggle_video(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(video) = self.video_session() else {
            return;
        };
        if video.is_playing() {
            video.pause();
        } else {
            if video.phase() == VideoPhase::Ended {
                video.seek_secs(0.);
            }
            video.play();
        }
        if video.is_playing() {
            self.start_video_tick(w, cx);
        }
        cx.notify();
    }

    fn toggle_video_mute(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self.video_session() else {
            return;
        };
        video.toggle_mute();
        cx.notify();
    }

    fn seek_video(&mut self, fraction: f64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(video) = self.video_session() else {
            return;
        };
        let fraction = fraction.clamp(0., 1.);
        video.seek_secs(fraction * video.duration_secs());
        if video.is_playing() {
            self.start_video_tick(w, cx);
        } else {
            self.refresh_video_frame(w, cx);
        }
        cx.notify();
    }

    /// Shows the frame at the paused playhead after a scrub, like the reference's
    /// native controls. The decode runs off the UI thread and the epoch stops a
    /// later scrub from painting an older frame.
    fn refresh_video_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(video) = self.video_session() else {
            return;
        };
        if video.is_playing() {
            return;
        }
        self.media_epoch = self.media_epoch.wrapping_add(1);
        let epoch = self.media_epoch;
        let clip = video.clip();
        let start = video.position_secs();
        self.video_request = Some(cx.spawn_in(w, async move |cell, cx| {
            let executor = cx.background_executor().clone();
            let frame = executor
                .spawn(async move {
                    let mut reader = VideoReader::new(clip, start)?;
                    reader.next_frame().transpose()
                })
                .await;
            let _ = cell.update_in(cx, |cell, _, cx| {
                if cell.media_epoch != epoch {
                    return;
                }
                if let Some(video) = cell.video_session() {
                    match frame {
                        Ok(Some(frame)) => video.set_frame(frame),
                        Ok(None) => (),
                        Err(error) => video.fail(error),
                    }
                }
                cell.video_request = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn seek_media(&mut self, fraction: f64, w: &mut Window, cx: &mut Context<Self>) {
        if self.audio_session().is_some() {
            let Some(audio) = self.audio_session() else {
                return;
            };
            let fraction = fraction.clamp(0., 1.);
            audio.seek_secs(fraction * audio.duration_secs());
            if audio.is_playing() {
                self.start_audio_tick(w, cx);
            }
            cx.notify();
        } else {
            self.seek_video(fraction, w, cx);
        }
    }

    fn set_media_volume(&mut self, volume: f64, cx: &mut Context<Self>) {
        if let Some(audio) = self.audio_session() {
            audio.set_volume(volume.clamp(0., 1.) as f32);
        } else if let Some(video) = self.video_session() {
            video.set_volume(volume.clamp(0., 1.) as f32);
        }
        cx.notify();
    }

    /// Repaints the playhead while output runs. The loop stops when playback
    /// pauses, ends or the preview closes, so nothing polls in the background.
    fn start_audio_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.audio_request.is_some() {
            return;
        }
        self.audio_request = Some(cx.spawn_in(w, async move |cell, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let running = cell
                    .update_in(cx, |cell, w, cx| {
                        let Some(audio) = cell.audio_session() else {
                            return false;
                        };
                        audio.poll();
                        if !audio.is_playing() {
                            return false;
                        }
                        if !cell.audio_scrub {
                            let duration = audio.duration_secs();
                            let fraction = if duration > 0. {
                                audio.position_secs() / duration
                            } else {
                                0.
                            };
                            let fraction = fraction.clamp(0., 1.) as f32;
                            cell.audio_position
                                .update(cx, |slider, cx| slider.set_value(fraction, w, cx));
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !running {
                    break;
                }
            }
            let _ = cell.update_in(cx, |cell, _, _| cell.audio_request = None);
        }));
    }

    /// Plays the video frame by frame. Decoding and the container reads happen on
    /// the background executor; the UI thread only paints the returned frame and
    /// moves the shared playhead. The loop stops on pause, end or close.
    fn start_video_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(video) = self.video_session() else {
            return;
        };
        self.media_epoch = self.media_epoch.wrapping_add(1);
        let epoch = self.media_epoch;
        let start = video.position_secs();
        let clip = video.clip();
        self.video_request = Some(cx.spawn_in(w, async move |cell, cx| {
            let executor = cx.background_executor().clone();
            let reader = executor
                .spawn(async move { VideoReader::new(clip, start) })
                .await;
            let Ok(mut reader) = reader else {
                let _ = cell.update_in(cx, |cell, _, cx| {
                    if cell.media_epoch != epoch {
                        return;
                    }
                    if let Some(video) = cell.video_session() {
                        video.fail(VIDEO_FAILED_NOTE.into());
                    }
                    cell.video_request = None;
                    cx.notify();
                });
                return;
            };
            let origin = web_time::Instant::now();
            loop {
                let alive = cell
                    .read_with(cx, |cell, _| {
                        cell.media_epoch == epoch
                            && cell.video_session().is_some_and(|video| video.is_playing())
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
                let (returned, next) = executor
                    .spawn(async move {
                        let next = reader.next_frame();
                        (reader, next)
                    })
                    .await;
                reader = returned;
                let Some(next) = next else {
                    let _ = cell.update_in(cx, |cell, w, cx| {
                        if cell.media_epoch != epoch {
                            return;
                        }
                        if let Some(video) = cell.video_session() {
                            video.finish();
                            cell.audio_position
                                .update(cx, |slider, cx| slider.set_value(1f32, w, cx));
                        }
                        cell.video_request = None;
                        cx.notify();
                    });
                    break;
                };
                let frame = match next {
                    Ok(frame) => frame,
                    Err(error) => {
                        let _ = cell.update_in(cx, |cell, _, cx| {
                            if cell.media_epoch != epoch {
                                return;
                            }
                            if let Some(video) = cell.video_session() {
                                video.fail(error);
                            }
                            cell.video_request = None;
                            cx.notify();
                        });
                        break;
                    }
                };
                let due = frame.pts_secs;
                loop {
                    let clock = cell
                        .read_with(cx, |cell, _| {
                            if cell.media_epoch != epoch
                                || !cell.video_session().is_some_and(|video| video.is_playing())
                            {
                                return None;
                            }
                            cell.video_session().map(|video| {
                                video.poll_audio();
                                match video.audio_session() {
                                    Some(audio) if audio.phase() == AudioPhase::Playing => {
                                        Some(audio.position_secs())
                                    }
                                    _ => None,
                                }
                            })
                        })
                        .ok()
                        .flatten();
                    let Some(clock) = clock else {
                        break;
                    };
                    let now = clock.unwrap_or_else(|| origin.elapsed().as_secs_f64() + start);
                    if now + 0.005 >= due {
                        break;
                    }
                    executor.timer(Duration::from_millis(8)).await;
                }
                let alive = cell
                    .read_with(cx, |cell, _| {
                        cell.media_epoch == epoch
                            && cell.video_session().is_some_and(|video| video.is_playing())
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
                let late = cell
                    .read_with(cx, |cell, _| {
                        cell.video_session().is_some_and(|video| {
                            video.has_audio()
                                && video.phase() == VideoPhase::Playing
                                && video.position_secs() > due + 0.2
                        })
                    })
                    .unwrap_or(false);
                if late {
                    continue;
                }
                let _ = cell.update_in(cx, |cell, w, cx| {
                    if cell.media_epoch != epoch {
                        return;
                    }
                    let Some(video) = cell.video_session() else {
                        return;
                    };
                    let duration = video.duration_secs();
                    let fraction = if duration > 0. {
                        (frame.pts_secs / duration).clamp(0., 1.)
                    } else {
                        0.
                    };
                    video.set_frame(frame);
                    if !cell.audio_scrub {
                        cell.audio_position
                            .update(cx, |slider, cx| slider.set_value(fraction as f32, w, cx));
                    }
                    cx.notify();
                });
            }
            let _ = cell.update_in(cx, |cell, _, _| {
                if cell.media_epoch == epoch {
                    cell.video_request = None;
                }
            });
        }));
    }

    fn pdf_page_index(&self) -> Option<usize> {
        match self.preview.as_ref()?.state {
            PreviewState::Pdf(ref pdf) => Some(pdf.page_index),
            _ => None,
        }
    }

    fn pdf_rotation(&self) -> Option<u16> {
        match self.preview.as_ref()?.state {
            PreviewState::Pdf(ref pdf) => Some(pdf.rotation),
            _ => None,
        }
    }

    fn pdf_zoom(&self) -> Option<u32> {
        match self.preview.as_ref()?.state {
            PreviewState::Pdf(ref pdf) => match pdf.fit {
                PdfFit::Zoom(value) => Some(value),
                PdfFit::Page | PdfFit::Width => Some(100),
            },
            _ => None,
        }
    }

    /// Jump the continuous view to one page. Navigation itself is synchronous so
    /// the page number, thumbnail highlight and search count agree immediately;
    /// the rasters around the new page are produced on the background executor.
    fn show_pdf_page(
        &mut self,
        index: usize,
        rotation: u16,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (index, rotation_changed) = {
            let Some(preview) = self.preview.as_mut() else {
                return;
            };
            let PreviewState::Pdf(pdf) = &mut preview.state else {
                return;
            };
            let pdf = Arc::make_mut(pdf);
            let rotation = rotation % 360;
            let rotation_changed = pdf.rotation != rotation;
            if rotation_changed {
                pdf.set_rotation(rotation);
            }
            let count = pdf.pages.len();
            if count == 0 {
                return;
            }
            pdf.page_index = index.min(count - 1);
            (pdf.page_index, rotation_changed)
        };
        if rotation_changed {
            self.pdf_epoch = self.pdf_epoch.wrapping_add(1);
            self.pdf_request = None;
            self.pdf_thumbs_request = None;
            self.ensure_pdf_thumbnails(w, cx);
            self.pdf_reveal_pending = self
                .active_pdf_match()
                .is_some_and(|occurrence| occurrence.page == index);
        }
        self.ensure_pdf_pages(index, w, cx);
        self.pdf_scroll.scroll_to_top_of_item(index);
        cx.notify();
    }

    /// Render the visible page plus its neighbours off the UI thread. A new
    /// navigation cancels the previous window's task so the viewport wins.
    fn ensure_pdf_pages(&mut self, center: usize, w: &mut Window, cx: &mut Context<Self>) {
        let (bytes, password, rotation, wanted) = {
            let Some(preview) = self.preview.as_ref() else {
                return;
            };
            let PreviewState::Pdf(pdf) = &preview.state else {
                return;
            };
            let count = pdf.pages.len();
            if count == 0 {
                return;
            }
            let center = center.min(count - 1);
            let mut wanted = Vec::new();
            for index in [
                center.saturating_sub(1),
                center,
                (center + 1).min(count - 1),
            ] {
                if !wanted.contains(&index)
                    && pdf
                        .pages
                        .get(index)
                        .is_some_and(|page| page.image.is_none() && !page.failed)
                {
                    wanted.push(index);
                }
            }
            (
                pdf.bytes.clone(),
                pdf.password.clone(),
                pdf.rotation,
                wanted,
            )
        };
        if wanted.is_empty() {
            return;
        }
        // Dropping an in-flight task cancels the window whose page is no longer
        // visible; the executor stops producing frames for it.
        self.pdf_request = None;
        let epoch = self.pdf_epoch;
        self.pdf_request = Some(cx.spawn_in(w, async move |cell, cx| {
            let executor = cx.background_executor().clone();
            for index in wanted {
                let bytes = bytes.clone();
                let password = password.clone();
                let result = executor
                    .spawn(async move { render_pdf_page(&bytes, index, rotation, &password) })
                    .await;
                let alive = cell
                    .update_in(cx, |cell, _, cx| {
                        if cell.pdf_epoch != epoch {
                            return false;
                        }
                        let Some(preview) = cell.preview.as_mut() else {
                            return false;
                        };
                        let PreviewState::Pdf(pdf) = &mut preview.state else {
                            return false;
                        };
                        let pdf = Arc::make_mut(pdf);
                        match result {
                            Ok(render) => pdf.insert_page(index, render),
                            Err(_) => pdf.mark_failed(index),
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    return;
                }
            }
            let _ = cell.update_in(cx, |cell, _, cx| {
                if cell.pdf_epoch == epoch {
                    cell.pdf_request = None;
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Build the thumbnail strip for every listed page in one background pass.
    /// Thumbnails stay after their full page raster is evicted from the cache.
    fn ensure_pdf_thumbnails(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (bytes, password, rotation, wanted) = {
            let Some(preview) = self.preview.as_ref() else {
                return;
            };
            let PreviewState::Pdf(pdf) = &preview.state else {
                return;
            };
            let wanted: Vec<usize> = pdf
                .pages
                .iter()
                .enumerate()
                .take(PDF_THUMB_LIMIT)
                .filter_map(|(index, page)| page.thumb.is_none().then_some(index))
                .collect();
            (
                pdf.bytes.clone(),
                pdf.password.clone(),
                pdf.rotation,
                wanted,
            )
        };
        if wanted.is_empty() {
            return;
        }
        self.pdf_thumbs_request = None;
        let epoch = self.pdf_epoch;
        self.pdf_thumbs_request = Some(cx.spawn_in(w, async move |cell, cx| {
            let executor = cx.background_executor().clone();
            for index in wanted {
                let bytes = bytes.clone();
                let password = password.clone();
                let result = executor
                    .spawn(async move { render_pdf_thumbnail(&bytes, index, rotation, &password) })
                    .await;
                let alive = cell
                    .update_in(cx, |cell, _, cx| {
                        if cell.pdf_epoch != epoch {
                            return false;
                        }
                        let Some(preview) = cell.preview.as_mut() else {
                            return false;
                        };
                        let PreviewState::Pdf(pdf) = &mut preview.state else {
                            return false;
                        };
                        if let Ok(thumb) = result {
                            Arc::make_mut(pdf).insert_thumb(index, thumb);
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    return;
                }
            }
            let _ = cell.update_in(cx, |cell, _, _| {
                if cell.pdf_epoch == epoch {
                    cell.pdf_thumbs_request = None;
                }
            });
        }));
        cx.notify();
    }

    /// Fit and zoom keep the same page in view when the panels resize.
    fn set_pdf_fit(&mut self, fit: PdfFit, cx: &mut Context<Self>) {
        let mut index = 0;
        if let Some(preview) = self.preview.as_mut()
            && let PreviewState::Pdf(pdf) = &mut preview.state
        {
            let pdf = Arc::make_mut(pdf);
            pdf.fit = fit;
            index = pdf.page_index;
        }
        self.pdf_scroll.scroll_to_top_of_item(index);
        self.pdf_reveal_pending = self
            .active_pdf_match()
            .is_some_and(|occurrence| occurrence.page == index);
        cx.notify();
    }

    /// Recompute the match list for the current query. While glyph extraction
    /// runs, the viewer shows progress instead of a wrong count.
    fn refresh_pdf_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let query = self.pdf_search.read(cx).value().trim().to_string();
        if query.is_empty() {
            self.pdf_matches.clear();
            self.pdf_match_index = None;
            self.pdf_reveal_pending = false;
            cx.notify();
            return;
        }
        if self.pdf_text.is_none() && !self.pdf_text_error {
            self.start_pdf_text(w, cx);
        }
        let Some(text) = self.pdf_text.clone() else {
            self.pdf_matches.clear();
            self.pdf_match_index = None;
            cx.notify();
            return;
        };
        self.pdf_matches = find_pdf_matches(&text, &query);
        self.pdf_match_index = (!self.pdf_matches.is_empty()).then_some(0);
        if let Some(first) = self.pdf_matches.first() {
            let page = first.page;
            let rotation = self.pdf_rotation().unwrap_or(0);
            self.show_pdf_page(page, rotation, w, cx);
            self.pdf_reveal_pending = true;
        } else {
            self.pdf_reveal_pending = false;
        }
        cx.notify();
    }

    /// Extract every page's glyph text on the background executor. The password
    /// (if any) stays in the retained document state; the extraction result only
    /// holds searchable text, never the secret.
    fn start_pdf_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pdf_text.is_some() || self.pdf_text_error || self.pdf_text_request.is_some() {
            return;
        }
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        let PreviewState::Pdf(pdf) = &preview.state else {
            return;
        };
        let bytes = pdf.bytes.clone();
        let read_bytes = bytes.clone();
        let password = pdf.password.clone();
        self.pdf_text_request = Some(cx.spawn_in(w, async move |cell, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { extract_pdf_text(&read_bytes, &password) })
                .await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                if !matches!(
                    cell.preview.as_ref().map(|preview| &preview.state),
                    Some(PreviewState::Pdf(pdf)) if Arc::ptr_eq(&pdf.bytes, &bytes)
                ) {
                    return;
                }
                cell.pdf_text_request = None;
                match result {
                    Ok(text) => cell.pdf_text = Some(Arc::new(text)),
                    Err(_) => cell.pdf_text_error = true,
                }
                cell.refresh_pdf_search(w, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Previous/Next match wraps through the ordered occurrences and selects the
    /// page each one belongs to.
    fn step_pdf_match(&mut self, delta: isize, w: &mut Window, cx: &mut Context<Self>) {
        let len = self.pdf_matches.len();
        if len == 0 {
            return;
        }
        let next = match self.pdf_match_index {
            Some(index) => (index as isize + delta).rem_euclid(len as isize) as usize,
            None if delta < 0 => len - 1,
            None => 0,
        };
        self.pdf_match_index = Some(next);
        let page = self.pdf_matches[next].page;
        let rotation = self.pdf_rotation().unwrap_or(0);
        self.show_pdf_page(page, rotation, w, cx);
        self.pdf_reveal_pending = true;
        cx.notify();
    }

    fn active_pdf_match(&self) -> Option<&PdfMatch> {
        self.pdf_matches.get(self.pdf_match_index?)
    }

    fn pdf_panel_bounds(&self, page: usize) -> Option<Bounds<Pixels>> {
        let mut panel = self.pdf_scroll.bounds_for_item(page)?;
        panel.origin += self.pdf_scroll.offset();
        Some(panel)
    }

    fn reveal_pdf_match(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.pdf_reveal_pending) {
            return;
        }
        let Some(active) = self.active_pdf_match() else {
            return;
        };
        let Some(text) = self
            .pdf_text
            .as_ref()
            .and_then(|pages| pages.get(active.page))
        else {
            return;
        };
        let Some(panel) = self.pdf_panel_bounds(active.page) else {
            return;
        };
        let Some(PreviewState::Pdf(pdf)) = self.preview.as_ref().map(|preview| &preview.state)
        else {
            return;
        };
        // Matching can jump to a page whose raster is still loading. The
        // panel has the page's aspect ratio even before that image arrives.
        let raster = pdf.pages[active.page]
            .image
            .as_ref()
            .map_or(panel.inset(px(1.)), |image| pdf_image_bounds(panel, image));
        let Some(highlight) = text
            .glyphs
            .iter()
            .filter(|glyph| pdf_text_overlaps(&glyph.bytes, &active.bytes))
            .map(|glyph| pdf_glyph_bounds(glyph.rect, raster, pdf.rotation))
            .reduce(|bounds, next| bounds.union(&next))
        else {
            return;
        };
        let viewport = self.pdf_scroll.bounds();
        let nudge = |min: Pixels, max: Pixels, view_min: Pixels, view_max: Pixels| {
            if min < view_min || max - min > view_max - view_min {
                view_min - min
            } else {
                (view_max - max).min(px(0.))
            }
        };
        let delta = point(
            nudge(
                highlight.left(),
                highlight.right(),
                viewport.left(),
                viewport.right(),
            ),
            nudge(
                highlight.top(),
                highlight.bottom(),
                viewport.top(),
                viewport.bottom(),
            ),
        );
        if delta != Point::default() {
            self.pdf_scroll.set_offset(self.pdf_scroll.offset() + delta);
            cx.notify();
        }
    }

    fn pdf_text_hit(&self, position: Point<Pixels>, starting: bool) -> Option<PdfTextHit> {
        let pages = self.pdf_text.as_ref()?;
        let PreviewState::Pdf(pdf) = &self.preview.as_ref()?.state else {
            return None;
        };
        if !self.pdf_scroll.bounds().contains(&position) {
            return None;
        }
        for page in self.pdf_scroll.top_item()..=self.pdf_scroll.bottom_item() {
            let Some(text) = pages.get(page) else {
                break;
            };
            let Some(image) = pdf.pages.get(page).and_then(|page| page.image.as_ref()) else {
                continue;
            };
            let Some(panel) = self.pdf_panel_bounds(page) else {
                continue;
            };
            let raster = pdf_image_bounds(panel, image);
            if !raster.contains(&position) {
                continue;
            }
            let (glyph, distance) = text
                .glyphs
                .iter()
                .map(|glyph| {
                    let bounds = pdf_glyph_bounds(glyph.rect, raster, pdf.rotation);
                    let dx = (bounds.left() - position.x)
                        .max(position.x - bounds.right())
                        .max(px(0.));
                    let dy = (bounds.top() - position.y)
                        .max(position.y - bounds.bottom())
                        .max(px(0.));
                    (glyph, f32::from(dx).hypot(f32::from(dy)))
                })
                .min_by(|(_, left), (_, right)| left.total_cmp(right))?;
            return (!starting || distance <= 8.).then(|| PdfTextHit {
                page,
                bytes: glyph.bytes.clone(),
            });
        }
        None
    }

    /// The link under the pointer, if any. Only a rendered page can be hit,
    /// because the region is measured against the same raster bounds the picture
    /// is drawn with: fit, zoom and rotation therefore always agree.
    fn pdf_link_at(&self, position: Point<Pixels>) -> Option<PdfLink> {
        let PreviewState::Pdf(pdf) = &self.preview.as_ref()?.state else {
            return None;
        };
        if !self.pdf_scroll.bounds().contains(&position) {
            return None;
        }
        for page in self.pdf_scroll.top_item()..=self.pdf_scroll.bottom_item() {
            let Some(pdf_page) = pdf.pages.get(page) else {
                break;
            };
            if pdf_page.links.is_empty() {
                continue;
            }
            let Some(image) = pdf_page.image.as_ref() else {
                continue;
            };
            let Some(panel) = self.pdf_panel_bounds(page) else {
                continue;
            };
            let raster = pdf_image_bounds(panel, image);
            if !raster.contains(&position) {
                continue;
            }
            return pdf_page
                .links
                .iter()
                .find(|link| pdf_glyph_bounds(link.rect, raster, pdf.rotation).contains(&position))
                .cloned();
        }
        None
    }

    /// Open the pressed link when the gesture ended as a click on it. A press
    /// that moved is a drag (text selection) and opens nothing.
    fn finish_pdf_link_press(
        &mut self,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(press) = self.pdf_link_press.take() else {
            return false;
        };
        let moved = position - press.origin;
        if f32::from(moved.x).hypot(f32::from(moved.y)) > 2. {
            return false;
        }
        // A click on a link is not a text selection.
        self.pdf_selection = None;
        self.pdf_drag = None;
        match press.link.target {
            PdfTarget::External(url) => {
                self.binding
                    .open_external_url(&url, session::ExternalUrlTarget::NewWindow, cx);
            }
            PdfTarget::Page(index) => {
                self.show_pdf_page(index, self.pdf_rotation().unwrap_or_default(), w, cx)
            }
        }
        true
    }

    fn begin_pdf_selection(
        &mut self,
        position: Point<Pixels>,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A press over a link is remembered; it opens only if the gesture ends
        // as a click in the same place. Dragging still selects the text.
        self.pdf_link_press = self.pdf_link_at(position).map(|link| PdfLinkPress {
            link,
            origin: position,
        });
        let hit = self.pdf_text_hit(position, true);
        if touch && hit.is_none() {
            return false;
        }
        self.pdf_focus.focus(w, cx);
        self.pdf_selection = None;
        self.pdf_drag = hit.map(|mut hit| {
            if touch {
                let text = &self.pdf_text.as_ref().expect("hit requires text")[hit.page].text;
                hit.bytes = pdf_word_at(text, hit.bytes);
                self.pdf_selection = Some(PdfSelection::new(hit.clone(), hit.clone()));
            }
            (hit, position)
        });
        cx.notify();
        self.pdf_drag.is_some()
    }

    fn move_pdf_selection(&mut self, position: Point<Pixels>, touch: bool, cx: &mut Context<Self>) {
        let Some((anchor, start)) = self.pdf_drag.as_ref() else {
            return;
        };
        let Some(hit) = self.pdf_text_hit(position, false) else {
            return;
        };
        let moved = position - *start;
        let dragged = f32::from(moved.x).hypot(f32::from(moved.y)) > 2.;
        if dragged {
            // The gesture is a selection, not a click on the link it began on.
            self.pdf_link_press = None;
        }
        let selected =
            (touch || *anchor != hit || dragged).then(|| PdfSelection::new(anchor.clone(), hit));
        if self.pdf_selection != selected {
            self.pdf_selection = selected;
            cx.notify();
        }
    }

    fn copy_pdf_selection(&self, cx: &mut Context<Self>) -> bool {
        let Some(selection) = &self.pdf_selection else {
            return false;
        };
        let Some(pages) = self.pdf_text.as_ref() else {
            return false;
        };
        let text = (selection.first.page..=selection.last.page)
            .filter_map(|index| {
                let page = pages.get(index)?;
                page.text.get(selection.bytes_on(index, page.text.len())?)
            })
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            return false;
        }
        self.binding.write_text_to_clipboard(text, cx)
    }

    fn pdf_page_events(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let reveal = self.pdf_reveal_pending;
        canvas(
            |_, _, _| (),
            move |_, (), w, cx| {
                if reveal {
                    let owner = owner.clone();
                    w.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |cell, cx| cell.reveal_pdf_match(cx));
                    });
                }
                w.on_mouse_event(move |event: &LongPressEvent, phase, w, cx| {
                    if !phase.capture() {
                        return;
                    }
                    let claimed = owner
                        .update(cx, |cell, cx| match event.phase {
                            TouchPhase::Started if !w.default_prevented() => {
                                cell.begin_pdf_selection(event.start_position, true, w, cx)
                            }
                            TouchPhase::Moved | TouchPhase::Ended if cell.pdf_drag.is_some() => {
                                cell.move_pdf_selection(event.position, true, cx);
                                if event.phase == TouchPhase::Ended {
                                    // A tap that never became a drag opens the
                                    // link it started on; a drag keeps its
                                    // selection and drops the press.
                                    cell.pdf_drag = None;
                                    cell.finish_pdf_link_press(event.position, w, cx);
                                }
                                true
                            }
                            TouchPhase::Ended => cell.finish_pdf_link_press(event.position, w, cx),
                            TouchPhase::Cancelled => {
                                cell.pdf_link_press = None;
                                cell.pdf_drag.take().is_some()
                            }
                            _ => false,
                        })
                        .unwrap_or(false);
                    if claimed {
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn pdf_page_highlights(
        &self,
        page: usize,
        raster_size: gpui_kit::Size<Pixels>,
        rotation: u16,
    ) -> Vec<AnyElement> {
        let Some(text) = self.pdf_text.as_ref().and_then(|pages| pages.get(page)) else {
            return Vec::new();
        };
        let selection = self
            .pdf_selection
            .as_ref()
            .and_then(|selection| selection.bytes_on(page, text.text.len()));
        let active = self.active_pdf_match().filter(|active| active.page == page);
        if selection.is_none() && active.is_none() {
            return Vec::new();
        }
        let raster = Bounds::new(Point::default(), raster_size);
        let mut first_active = true;
        text.glyphs
            .iter()
            .filter_map(|glyph| {
                let overlaps = |range: &Range<usize>| pdf_text_overlaps(&glyph.bytes, range);
                let matching = active.is_some_and(|active| overlaps(&active.bytes));
                if !matching && !selection.as_ref().is_some_and(overlaps) {
                    return None;
                }
                let bounds = pdf_glyph_bounds(glyph.rect, raster, rotation);
                let highlight = div()
                    .absolute()
                    .left(bounds.left())
                    .top(bounds.top())
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .bg(gpui_kit::rgba(if matching {
                        0xffb300a0
                    } else {
                        0x0073ea55
                    }));
                Some(if matching && std::mem::take(&mut first_active) {
                    highlight
                        .id("column-file-pdf-active-match")
                        .test_support()
                        .into_any_element()
                } else {
                    highlight.into_any_element()
                })
            })
            .collect()
    }

    fn unlock_pdf(&mut self, password: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.work != Work::Idle {
            return;
        }
        // An empty prompt is not a password attempt; keep the prompt as-is.
        if password.is_empty() {
            let focus = self.pdf_password.read(cx).focus_handle(cx);
            focus.focus(w, cx);
            return;
        }
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        let PreviewState::PdfLocked(locked) = &preview.state else {
            return;
        };
        let bytes = locked.bytes.clone();
        self.work = Work::Preview;
        self.error = None;
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let attempt = password.clone();
            let render_bytes = bytes.clone();
            let result = executor
                .spawn(async move { render_pdf_page(&render_bytes, 0, 0, &attempt) })
                .await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.work = Work::Idle;
                let Some(preview) = cell.preview.as_mut() else {
                    cx.notify();
                    return;
                };
                let PreviewState::PdfLocked(locked) = &preview.state else {
                    cx.notify();
                    return;
                };
                preview.state = match result {
                    Ok(render) => PreviewState::Pdf(Arc::new(PdfPreview::new(
                        locked.bytes.clone(),
                        password,
                        render,
                    ))),
                    Err(PdfFailure::WrongPassword | PdfFailure::PasswordRequired) => {
                        PreviewState::PdfLocked(Arc::new(PdfLocked {
                            bytes: locked.bytes.clone(),
                            failed: true,
                        }))
                    }
                    Err(failure) => PreviewState::Note(pdf_message(failure).into()),
                };
                // The entered secret does not outlive the attempt. A failed
                // attempt clears the masked field and returns focus to it.
                let retry = matches!(&preview.state, PreviewState::PdfLocked(_));
                let unlocked = matches!(&preview.state, PreviewState::Pdf(_));
                if retry || unlocked {
                    cell.pdf_password
                        .update(cx, |input, cx| input.set_value("", w, cx));
                }
                if retry {
                    let focus = cell.pdf_password.read(cx).focus_handle(cx);
                    focus.focus(w, cx);
                }
                if unlocked {
                    cell.ensure_pdf_pages(0, w, cx);
                    cell.ensure_pdf_thumbnails(w, cx);
                    cell.start_pdf_text(w, cx);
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
            let bytes = match column {
                Some(column) => {
                    session::read_file(&binding, board, column, item, file.id, &executor).await
                }
                None => session::read_item_file(&binding, board, item, file.id, &executor).await,
            };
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

    /// The decoded video frame, with the reference's fallback only when nothing
    /// was ever decoded. Shared by the inline preview, fullscreen and PiP.
    fn video_picture(&self, video: &VideoSession, cx: &Context<Self>) -> AnyElement {
        let failed = matches!(video.phase(), VideoPhase::Failed);
        match video.frame() {
            Some(image) => img(ImageSource::Render(image))
                .object_fit(ObjectFit::Contain)
                .max_w_full()
                .max_h_full()
                .into_any_element(),
            None if failed => div()
                .id("column-file-video-fallback")
                .role(Role::Status)
                .aria_label(VIDEO_FALLBACK_NOTE)
                .test_support()
                .text_color(cx.theme().muted_foreground)
                .child(VIDEO_FALLBACK_NOTE)
                .into_any_element(),
            None => div()
                .id("column-file-video-preparing")
                .role(Role::Status)
                .test_support()
                .text_color(cx.theme().muted_foreground)
                .child("Preparing video…")
                .into_any_element(),
        }
    }

    /// Play, time, seek, mute and volume in the reference player's order. The
    /// same controls drive the inline, fullscreen and picture-in-picture surfaces.
    fn video_controls(
        &self,
        video: &VideoSession,
        touch: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let playing = video.is_playing();
        let muted = video.muted();
        let failed = matches!(video.phase(), VideoPhase::Failed);
        let has_audio = video.has_audio();
        let duration_secs = video.duration_secs();
        let position = media::format_media_time(video.position_secs());
        let duration = media::format_media_time(duration_secs);
        div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            // The decoded frame fills the flexible row above; keep the controls
            // above it in hit-testing so their pointer/keyboard targets win.
            .occlude()
            .child(
                Button::new("column-file-video-play")
                    .icon(if playing {
                        IconName::Pause
                    } else {
                        IconName::Play
                    })
                    .accessibility_label(if playing { "Pause" } else { "Play" })
                    .disabled(failed)
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(|cell, _, w, cx| {
                        cell.toggle_video(w, cx);
                    })),
            )
            .child(
                div()
                    .id("column-file-video-time")
                    .role(Role::Status)
                    .aria_label(format!("{position} / {duration}"))
                    .test_support()
                    .flex_shrink_0()
                    .text_sm()
                    .child(format!("{position} / {duration}")),
            )
            .child(
                div()
                    .id("column-file-video-seek")
                    .test_support()
                    .flex_1()
                    .min_w(px(120.))
                    .child(
                        Slider::new(&self.audio_position)
                            .accessibility_label("Playback position")
                            .disabled(failed || duration_secs <= 0.)
                            .w_full()
                            .when(touch, |slider| slider.h(rems(2.75))),
                    ),
            )
            .child(
                Button::new("column-file-video-mute")
                    .label(if muted { "Unmute" } else { "Mute" })
                    .accessibility_label(if muted { "Unmute" } else { "Mute" })
                    .disabled(failed || !has_audio)
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(|cell, _, _, cx| {
                        cell.toggle_video_mute(cx);
                    })),
            )
            .child(
                div()
                    .id("column-file-video-volume")
                    .test_support()
                    .w(px(88.))
                    .flex_shrink_0()
                    .child(
                        Slider::new(&self.audio_volume)
                            .accessibility_label("Volume")
                            .disabled(failed || !has_audio)
                            .w_full()
                            .when(touch, |slider| slider.h(rems(2.75))),
                    ),
            )
            .child(
                Button::new("column-file-video-fullscreen")
                    .label(if self.video_fullscreen {
                        "Exit fullscreen"
                    } else {
                        "Fullscreen"
                    })
                    .accessibility_label("Fullscreen video")
                    .disabled(failed)
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(|cell, _, _, cx| {
                        cell.toggle_video_fullscreen(cx);
                    })),
            )
            .child(
                Button::new("column-file-video-pip")
                    .label(if self.pip.is_some() {
                        "Close picture in picture"
                    } else {
                        "Picture in picture"
                    })
                    .accessibility_label("Picture in picture")
                    .disabled(failed && self.pip.is_none())
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(|cell, _, _, cx| {
                        cell.toggle_video_pip(cx);
                    })),
            )
            .into_any_element()
    }

    /// The floating video surface. It stays available after Back to files so the
    /// manager remains usable while the same `VideoSession` keeps playing.
    fn render_pip(&self, touch: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pip = self.pip.as_ref()?;
        let offset = pip.offset;
        let video = pip.video.clone();
        let playing = video.is_playing();
        let muted = video.muted();
        let failed = matches!(video.phase(), VideoPhase::Failed);
        let has_audio = video.has_audio();
        let frame = self.video_picture(&video, cx);
        let header = div()
            .id("column-file-pip-header")
            .test_support()
            .aria_label("Picture in picture video")
            .flex()
            .items_center()
            .gap_2()
            .pb_1()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|cell, event: &MouseDownEvent, _, cx| {
                    cell.begin_pip_drag(event, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Picture in picture"),
            )
            .child(
                Button::new("column-file-pip-close")
                    .label("Close")
                    .accessibility_label("Close picture in picture")
                    .small()
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|cell, _, _, cx| {
                        cell.pip = None;
                        cell.pip_drag = None;
                        cx.notify();
                    })),
            );
        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                Button::new("column-file-pip-play")
                    .icon(if playing {
                        IconName::Pause
                    } else {
                        IconName::Play
                    })
                    .accessibility_label(if playing { "Pause" } else { "Play" })
                    .disabled(failed)
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|cell, _, w, cx| cell.toggle_video(w, cx))),
            )
            .child(
                div()
                    .id("column-file-pip-seek")
                    .test_support()
                    .flex_1()
                    .min_w(px(72.))
                    .child(
                        Slider::new(&self.audio_position)
                            .accessibility_label("Playback position")
                            .disabled(failed || video.duration_secs() <= 0.)
                            .w_full()
                            .when(touch, |slider| slider.h(rems(2.75))),
                    ),
            );
        let audio = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Button::new("column-file-pip-mute")
                    .label(if muted { "Unmute" } else { "Mute" })
                    .accessibility_label(if muted { "Unmute" } else { "Mute" })
                    .disabled(failed || !has_audio)
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(|cell, _, _, cx| {
                        cell.toggle_video_mute(cx);
                    })),
            )
            .child(
                div()
                    .id("column-file-pip-volume")
                    .test_support()
                    .flex_1()
                    .min_w(px(64.))
                    .child(
                        Slider::new(&self.audio_volume)
                            .accessibility_label("Volume")
                            .disabled(failed || !has_audio)
                            .w_full()
                            .when(touch, |slider| slider.h(rems(2.75))),
                    ),
            );
        Some(
            div()
                .id("column-file-pip")
                .role(Role::Group)
                .aria_label("Picture in picture video")
                .test_support()
                .absolute()
                .right(px(12. - offset.0))
                .bottom(px(12. - offset.1))
                .w(if touch { px(240.) } else { px(280.) })
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .occlude()
                .child(header)
                .child(
                    div()
                        .id("column-file-pip-frame")
                        .test_support()
                        .w_full()
                        .h(px(if touch { 135. } else { 158. }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .bg(cx.theme().muted)
                        .child(frame),
                )
                .child(controls)
                .child(audio)
                .into_any_element(),
        )
    }

    fn preview_button(&self, id: &'static str, cx: &App) -> Button {
        Button::new(id).when(self.standalone, |button| {
            button
                .text()
                .h(px(19.))
                .min_h_0()
                .p_0()
                .text_size(px(14.))
                .line_height(px(19.))
                .text_color(cx.theme().link)
        })
    }

    fn manager_file_row(
        &self,
        file: &FileEntry,
        busy: bool,
        touch: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = file.id;
        let row = (div()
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
                            .on_click(cx.listener(move |cell, _, w, cx| cell.preview(id, w, cx))),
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
                    .disabled(busy || !self.editable || !file.can_remove || !self.available)
                    .when(touch, |button| button.min_h(rems(2.75)))
                    .on_click(cx.listener(move |cell, _, w, cx| cell.remove(id, w, cx))),
            ),);
        row.0.into_any_element()
    }

    fn manager_footer(&self, busy: bool, touch: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div().flex().flex_col().gap_3();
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
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!("Up to {} MiB per file. Each completed file is saved independently; remaining selections are retained for retry.", MAX_FILE_BYTES / 1024 / 1024)));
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
        if let Some(pip) = self.render_pip(touch, cx) {
            body = body.child(pip);
        }
        body.into_any_element()
    }

    fn render_manager(&self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.pending();
        let touch = self.presentation.is_touch();
        let mut body = div()
            .id("column-files-dialog")
            .test_support()
            .flex()
            .flex_col()
            .when(!self.standalone, |body| body.gap_3())
            .w_full()
            .min_w_0()
            .when(!touch && crate::item::rich_text_fonts_ready(cx), |body| {
                body.font_family("Figtree")
            })
            .when(!self.standalone, |body| {
                body.h((w.viewport_size().height - w.rem_size() * 10.).max(w.rem_size() * 8.))
                    .max_h((w.viewport_size().height - w.rem_size() * 10.).max(w.rem_size() * 8.))
                    .overflow_hidden()
            })
            .on_mouse_move(
                cx.listener(|cell, event: &MouseMoveEvent, w, cx| cell.drag_pip(event, w, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|cell, _: &MouseUpEvent, _, cx| cell.end_pip_drag(cx)),
            )
            .when(!self.standalone, |body| {
                body.child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.name.clone()),
                )
            });
        if let Some(error) = self.error.as_ref().filter(|_| !self.standalone) {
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
            let position = files.iter().position(|file| file.id == id);
            let ix = position.unwrap_or(0);
            let position_label = format!(
                "{} · {}",
                position.map_or_else(
                    || "Selected file".to_owned(),
                    |index| format!("{} of {}", index + 1, files.len())
                ),
                format_file_size(preview.file.size)
            );
            let previous = ix
                .checked_sub(1)
                .and_then(|ix| files.get(ix))
                .map(|file| file.id);
            let next = files.get(ix + 1).map(|file| file.id);
            let image = matches!(preview.state, PreviewState::Image(_));
            let text = matches!(preview.state, PreviewState::Text(_));
            let pdf = matches!(
                preview.state,
                PreviewState::Pdf(_) | PreviewState::PdfLocked(_)
            );
            // Only the continuous viewer owns its own page scroller; the locked
            // password form and every other body keep the shared scroll area.
            let continuous_pdf = matches!(preview.state, PreviewState::Pdf(_));
            let audio = matches!(preview.state, PreviewState::Audio(_));
            let video = matches!(preview.state, PreviewState::Video(_));
            let document = matches!(preview.state, PreviewState::Document(_));
            let archive = matches!(preview.state, PreviewState::Archive(_));
            body = body.child(
                div()
                    .id("file-preview-toolbar")
                    .test_support()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .when(self.standalone, |toolbar| {
                        toolbar
                            .px(px(if w.viewport_size().width <= px(700.) {
                                14.
                            } else {
                                24.
                            }))
                            .pb(px(16.))
                            .border_b_1()
                            .border_color(cx.theme().border)
                    })
                    .child(
                        div()
                            .id("column-file-preview-position")
                            .role(Role::Status)
                            .aria_label(position_label.clone())
                            .test_support()
                            .flex_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(position_label),
                    )
                    .child(
                        self.preview_button("column-file-preview-download", cx)
                            .label("Download")
                            .icon(gpui_kit::assets::IconName::Download)
                            .disabled(self.downloading)
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .on_click(cx.listener(|cell, _, w, cx| cell.download(w, cx))),
                    )
                    .when(image, |toolbar| {
                        toolbar
                            .child(
                                self.preview_button("column-file-preview-zoom-out", cx)
                                    .label("−")
                                    .accessibility_label("Zoom out")
                                    .disabled(busy || self.zoom <= MIN_ZOOM)
                                    .when(touch, |button| button.min_h(rems(2.75)))
                                    .on_click(cx.listener(|cell, _, _, cx| {
                                        cell.zoom = zoom_out(cell.zoom);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                self.preview_button("column-file-preview-zoom-reset", cx)
                                    .label(format_zoom(self.zoom))
                                    .accessibility_label("Reset image zoom")
                                    .disabled(busy)
                                    .when(touch, |button| button.min_h(rems(2.75)))
                                    .on_click(cx.listener(|cell, _, _, cx| {
                                        cell.zoom = 1.;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                self.preview_button("column-file-preview-zoom-in", cx)
                                    .label("+")
                                    .accessibility_label("Zoom in")
                                    .disabled(busy || self.zoom >= MAX_ZOOM)
                                    .when(touch, |button| button.min_h(rems(2.75)))
                                    .on_click(cx.listener(|cell, _, _, cx| {
                                        cell.zoom = zoom_in(cell.zoom);
                                        cx.notify();
                                    })),
                            )
                    })
                    .when(files.len() > 1, |toolbar| {
                        toolbar
                            .child(
                                self.preview_button("column-file-preview-previous", cx)
                                    .label("Previous file")
                                    .disabled(!self.standalone && busy || previous.is_none())
                                    .when(touch, |button| button.min_h(rems(2.75)))
                                    .on_click(cx.listener(move |cell, _, w, cx| {
                                        if let Some(id) = previous {
                                            cell.preview(id, w, cx);
                                        }
                                    })),
                            )
                            .child(
                                self.preview_button("column-file-preview-next", cx)
                                    .label("Next file")
                                    .disabled(!self.standalone && busy || next.is_none())
                                    .when(touch, |button| button.min_h(rems(2.75)))
                                    .on_click(cx.listener(move |cell, _, w, cx| {
                                        if let Some(id) = next {
                                            cell.preview(id, w, cx);
                                        }
                                    })),
                            )
                    })
                    .when(!self.standalone, |toolbar| {
                        toolbar.child(
                            Button::new("column-file-preview-retry")
                                .label("Reload preview")
                                .disabled(busy)
                                .when(touch, |button| button.min_h(rems(2.75)))
                                .on_click(
                                    cx.listener(move |cell, _, w, cx| cell.preview(id, w, cx)),
                                ),
                        )
                    })
                    .when(!self.standalone, |toolbar| {
                        toolbar.child(
                            Button::new("column-files-back")
                                .label("Back to files")
                                .disabled(busy)
                                .when(touch, |button| button.min_h(rems(2.75)))
                                .on_click(cx.listener(|cell, _, w, cx| {
                                    cell.preview = None;
                                    cell._text_copy_events = None;
                                    cell.text_selection = None;
                                    cell.selection_copied = None;
                                    cell.text_preview = None;
                                    cell.text_raw = true;
                                    cell.error = None;
                                    cell.zoom = 1.;
                                    cell.audio_scrub = false;
                                    cell.audio_request = None;
                                    cell.video_request = None;
                                    cell.media_epoch = cell.media_epoch.wrapping_add(1);
                                    cell.audio_position
                                        .update(cx, |slider, cx| slider.set_value(0f32, w, cx));
                                    cell.audio_volume
                                        .update(cx, |slider, cx| slider.set_value(1f32, w, cx));
                                    cell.reset_pdf_view(w, cx);
                                    cell.video_fullscreen = false;
                                    cell.pip_drag = None;
                                    // A picture-in-picture video belongs to the
                                    // manager too, so it keeps playing here.
                                    if cell.pip.as_ref().is_some_and(|pip| pip.video.is_playing()) {
                                        cell.start_video_tick(w, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            );
            let content = match &preview.state {
                PreviewState::Loading if self.standalone && self.error.is_some() => {
                    div().into_any_element()
                }
                PreviewState::Loading => div()
                    .id("column-file-preview-loading")
                    .role(Role::Status)
                    .test_support()
                    .child("Loading file preview…")
                    .into_any_element(),
                PreviewState::Text(text) => self.text_body(text, w, cx),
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
                    let image = img(image.source()).object_fit(ObjectFit::Contain);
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
                PreviewState::Audio(audio) => {
                    let playing = audio.is_playing();
                    let muted = audio.muted();
                    let phase = audio.phase();
                    let muted_volume = matches!(phase, AudioPhase::Failed);
                    let position = media::format_media_time(audio.position_secs());
                    let duration = media::format_media_time(audio.duration_secs());
                    div()
                        .id("column-file-preview-audio")
                        .role(Role::Group)
                        .aria_label("Audio preview")
                        .test_support()
                        .w_full()
                        .max_w(px(560.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .when_some(audio.error(), |view, error| {
                            view.child(
                                div()
                                    .id("column-file-audio-note")
                                    .role(Role::Alert)
                                    .aria_label(error.clone())
                                    .test_support()
                                    .text_color(cx.theme().danger)
                                    .child(error),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .child(
                                    Button::new("column-file-audio-play")
                                        .icon(if playing {
                                            IconName::Pause
                                        } else {
                                            IconName::Play
                                        })
                                        .accessibility_label(if playing { "Pause" } else { "Play" })
                                        .disabled(muted_volume)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, w, cx| {
                                            cell.toggle_audio(w, cx);
                                        })),
                                )
                                .child(
                                    Button::new("column-file-audio-mute")
                                        .label(if muted { "Unmute" } else { "Mute" })
                                        .accessibility_label(if muted { "Unmute" } else { "Mute" })
                                        .disabled(muted_volume)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, _, cx| {
                                            cell.toggle_audio_mute(cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("column-file-audio-time")
                                        .role(Role::Status)
                                        .aria_label(format!("{position} / {duration}"))
                                        .test_support()
                                        .flex_shrink_0()
                                        .text_sm()
                                        .child(format!("{position} / {duration}")),
                                )
                                .child(
                                    Slider::new(&self.audio_position)
                                        .accessibility_label("Playback position")
                                        .w_full()
                                        .flex_1(),
                                )
                                .child(
                                    Slider::new(&self.audio_volume)
                                        .accessibility_label("Volume")
                                        .w(px(88.))
                                        .flex_shrink_0(),
                                ),
                        )
                        .into_any_element()
                }
                PreviewState::Video(video) => {
                    let picture = self.video_picture(video, cx);
                    let controls = self.video_controls(video, touch, cx);
                    if self.video_fullscreen {
                        // Fullscreen is an in-dialog surface over the preview
                        // body: the same frame and controls fill it, and Escape
                        // or Close restores the normal preview.
                        div()
                            .id("column-file-video-fullscreen-surface")
                            .role(Role::Group)
                            .aria_label("Fullscreen video")
                            .test_support()
                            .w_full()
                            .h_full()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .child(
                                div().flex().items_center().justify_end().child(
                                    Button::new("column-file-video-fullscreen-close")
                                        .label("Close fullscreen")
                                        .accessibility_label("Close fullscreen video")
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, _, cx| {
                                            cell.toggle_video_fullscreen(cx);
                                        })),
                                ),
                            )
                            .child(
                                div()
                                    .id("column-file-video-frame")
                                    .test_support()
                                    .w_full()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .overflow_hidden()
                                    .child(picture),
                            )
                            .when_some(video.error(), |view, _error| {
                                view.child(
                                    div()
                                        .id("column-file-video-note")
                                        .role(Role::Alert)
                                        .aria_label(VIDEO_FAILED_NOTE)
                                        .test_support()
                                        .text_color(cx.theme().danger)
                                        .child(VIDEO_FAILED_NOTE),
                                )
                            })
                            .child(controls)
                            .into_any_element()
                    } else {
                        div()
                            .id("column-file-preview-video")
                            .role(Role::Group)
                            .aria_label("Video preview")
                            .test_support()
                            .w_full()
                            .h_full()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .when_some(video.error(), |view, _error| {
                                view.child(
                                    div()
                                        .id("column-file-video-note")
                                        .role(Role::Alert)
                                        .aria_label(VIDEO_FAILED_NOTE)
                                        .test_support()
                                        .text_color(cx.theme().danger)
                                        .child(VIDEO_FAILED_NOTE),
                                )
                            })
                            .child(
                                // The reference sizes the video to the preview box
                                // (max 100% in both axes); the frame owns the
                                // space above the controls instead of a fixed
                                // height.
                                div()
                                    .id("column-file-video-frame")
                                    .test_support()
                                    .w_full()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .overflow_hidden()
                                    .child(picture),
                            )
                            .child(controls)
                            .into_any_element()
                    }
                }
                PreviewState::Document(lines) => div()
                    .id("column-file-preview-document")
                    .role(Role::Group)
                    .aria_label("Document preview")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(lines.iter().map(|line| {
                        div()
                            .min_w_0()
                            .text_sm()
                            .whitespace_normal()
                            .child(line.clone())
                    }))
                    .into_any_element(),
                PreviewState::Archive(archive) => {
                    let shown = archive.entries.len();
                    let total = archive.total;
                    div()
                        .id("column-file-preview-archive")
                        .test_support()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{total} stored {} · nothing is extracted",
                                    if total == 1 { "entry" } else { "entries" }
                                )),
                        )
                        .child(
                            div()
                                .id("column-file-archive-list")
                                .role(Role::List)
                                .aria_label(format!(
                                    "{total} stored {}",
                                    if total == 1 { "entry" } else { "entries" }
                                ))
                                .test_support()
                                .w_full()
                                .flex()
                                .flex_col()
                                .children(archive.entries.iter().enumerate().map(
                                    |(index, entry)| {
                                        let name = if entry.directory {
                                            format!("{}/", entry.name)
                                        } else {
                                            entry.name.clone()
                                        };
                                        let size = if entry.directory {
                                            String::new()
                                        } else {
                                            format_file_size(entry.size)
                                        };
                                        div()
                                            .id(format!("column-file-archive-entry-{index}"))
                                            .role(Role::ListItem)
                                            .test_support()
                                            .aria_label(if size.is_empty() {
                                                name.clone()
                                            } else {
                                                format!("{name} · {size}")
                                            })
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .py_1()
                                            .border_b_1()
                                            .border_color(cx.theme().border)
                                            .child(div().flex_1().min_w_0().truncate().child(name))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(size),
                                            )
                                    },
                                )),
                        )
                        .when(shown < total, |view| {
                            view.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Showing the first {shown} of {total} entries."
                                    )),
                            )
                        })
                        .into_any_element()
                }
                PreviewState::Pdf(pdf) => {
                    let index = pdf.page_index;
                    let count = pdf.page_count();
                    let rotation = pdf.rotation;
                    let zoom = match pdf.fit {
                        PdfFit::Zoom(value) => value,
                        PdfFit::Page | PdfFit::Width => 100,
                    };
                    let query = self.pdf_search.read(cx).value().trim().to_string();
                    let search_label = if query.is_empty() {
                        String::new()
                    } else if self.pdf_text_error {
                        PDF_SEARCH_UNAVAILABLE_NOTE.to_string()
                    } else if self.pdf_text.is_none() {
                        PDF_SEARCH_RUNNING_NOTE.to_string()
                    } else if self.pdf_matches.is_empty() {
                        PDF_SEARCH_NO_MATCH_NOTE.to_string()
                    } else {
                        format!(
                            "{} of {}",
                            self.pdf_match_index
                                .map_or(1, |match_index| match_index + 1),
                            self.pdf_matches.len()
                        )
                    };
                    let has_matches = !self.pdf_matches.is_empty();
                    let rem = w.rem_size();
                    let view_width = f32::from(
                        (w.viewport_size().width - rem * if touch { 3. } else { 15. })
                            .max(rem * 16.),
                    );
                    let view_height =
                        f32::from((w.viewport_size().height * 0.65 - rem * 10.).max(rem * 10.));
                    let page_size = |page: &PdfPage| {
                        let natural_w = (page.width * 4. / 3.).max(1.);
                        let natural_h = (page.height * 4. / 3.).max(1.);
                        let factor = match pdf.fit {
                            PdfFit::Page => (view_width / natural_w).min(view_height / natural_h),
                            PdfFit::Width => view_width / natural_w,
                            PdfFit::Zoom(value) => value as f32 / 100.,
                        };
                        (natural_w * factor, natural_h * factor)
                    };
                    let mut page_elements = Vec::with_capacity(count);
                    for (page_index, page) in pdf.pages.iter().enumerate() {
                        let (width, height) = page_size(page);
                        let mut panel = div()
                            .id(format!("column-file-pdf-page-{page_index}"))
                            .test_support()
                            .flex_shrink_0()
                            .mx_auto()
                            .w(px(width))
                            .h(px(height))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .when(
                                !touch
                                    && page.image.is_some()
                                    && self.pdf_text.as_ref().is_some_and(|pages| {
                                        pages
                                            .get(page_index)
                                            .is_some_and(|page| !page.glyphs.is_empty())
                                    }),
                                |panel| panel.cursor_text(),
                            );
                        if let Some(image) = &page.image {
                            let panel_bounds =
                                Bounds::new(Point::default(), size(px(width), px(height)));
                            let raster = pdf_image_bounds(panel_bounds, image);
                            let id = if page_index == 0 {
                                "column-file-preview-pdf-page".to_string()
                            } else {
                                format!("column-file-pdf-page-image-{page_index}")
                            };
                            panel = panel.child(
                                div()
                                    .relative()
                                    .flex_shrink_0()
                                    .w(raster.size.width)
                                    .h(raster.size.height)
                                    .child(
                                        img(image.clone())
                                            .object_fit(ObjectFit::Fill)
                                            .size_full()
                                            .id(id)
                                            .test_support(),
                                    )
                                    .children(self.pdf_page_highlights(
                                        page_index,
                                        raster.size,
                                        rotation,
                                    )),
                            );
                        } else if page.failed {
                            panel = panel.child(
                                div()
                                    .id(format!("column-file-pdf-page-failed-{page_index}"))
                                    .role(Role::Status)
                                    .test_support()
                                    .p_2()
                                    .text_xs()
                                    .text_center()
                                    .text_color(cx.theme().danger)
                                    .child(PDF_PAGE_FAILED_NOTE),
                            );
                        } else {
                            panel = panel.child(
                                div()
                                    .id(format!("column-file-pdf-page-loading-{page_index}"))
                                    .role(Role::Status)
                                    .aria_label(PDF_RENDERED_NOTE)
                                    .test_support()
                                    .p_2()
                                    .text_xs()
                                    .text_center()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(PDF_RENDERED_NOTE),
                            );
                        }
                        page_elements.push(panel.into_any_element());
                    }
                    let mut thumb_buttons = Vec::with_capacity(count);
                    for (page_index, page) in pdf.pages.iter().enumerate() {
                        let selected = page_index == index;
                        let mut thumb = div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .w(px(80.))
                            .flex_shrink_0();
                        thumb = if let Some(image) = &page.thumb {
                            thumb.child(
                                img(image.clone())
                                    .w(px(80.))
                                    .h(px(88.))
                                    .flex_shrink_0()
                                    .object_fit(ObjectFit::Contain),
                            )
                        } else {
                            thumb.child(
                                div()
                                    .w_full()
                                    .h(px(if touch { 48. } else { 60. }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .border_1()
                                    .border_color(cx.theme().border),
                            )
                        };
                        thumb = thumb.child(
                            div()
                                .text_xs()
                                .text_color(if selected {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(format!("{}", page_index + 1)),
                        );
                        thumb_buttons.push(
                            Button::new(format!("column-file-pdf-thumb-{page_index}"))
                                // Custom padding lets the page and caption set the button height.
                                .with_size(px(8.))
                                .flex_shrink_0()
                                .selected(selected)
                                .toggled(selected)
                                .accessibility_label(format!(
                                    "Page {} of {}",
                                    page_index + 1,
                                    count
                                ))
                                .when(touch, |button| button.min_h(rems(2.75)))
                                .on_click(cx.listener(move |cell, _, w, cx| {
                                    let rotation = cell.pdf_rotation().unwrap_or(0);
                                    cell.show_pdf_page(page_index, rotation, w, cx);
                                }))
                                .child(thumb)
                                .into_any_element(),
                        );
                    }
                    let pages_view = div()
                        .id("column-file-pdf-pages")
                        .test_support()
                        .track_focus(&self.pdf_focus)
                        .flex_1()
                        .min_w_0()
                        .w_full()
                        .h_full()
                        .overflow_y_scroll()
                        .overflow_x_scroll()
                        .track_scroll(&self.pdf_scroll)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|cell, event: &MouseDownEvent, w, cx| {
                                cell.begin_pdf_selection(event.position, false, w, cx);
                            }),
                        )
                        .on_mouse_move(cx.listener(|cell, event: &MouseMoveEvent, _, cx| {
                            if event.dragging() {
                                cell.move_pdf_selection(event.position, false, cx);
                            } else {
                                let over_link = cell.pdf_link_at(event.position).is_some();
                                if cell.pdf_hover_link != over_link {
                                    cell.pdf_hover_link = over_link;
                                    cx.notify();
                                }
                            }
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|cell, event: &MouseUpEvent, w, cx| {
                                cell.move_pdf_selection(event.position, false, cx);
                                if !cell.finish_pdf_link_press(event.position, w, cx) {
                                    cell.pdf_drag = None;
                                }
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|cell, _, _, cx| {
                                cell.pdf_drag = None;
                                cell.pdf_link_press = None;
                                if cell.pdf_hover_link {
                                    cell.pdf_hover_link = false;
                                    cx.notify();
                                }
                            }),
                        )
                        .on_key_down(cx.listener(|cell, event: &KeyDownEvent, w, cx| {
                            let key = &event.keystroke;
                            if key.key == "c"
                                && (key.modifiers.control || key.modifiers.platform)
                                && cell.copy_pdf_selection(cx)
                            {
                                w.prevent_default();
                                cx.stop_propagation();
                            }
                        }))
                        .on_scroll(cx.listener(|cell, event: &ScrollEvent, w, cx| {
                            // Ctrl/Cmd + wheel is the viewer's zoom gesture. The
                            // reference keeps the same anchors as its zoom
                            // buttons, so this steps the shared 25% scale.
                            if !cell.presentation.is_touch()
                                && (event.modifiers.control || event.modifiers.platform)
                            {
                                let delta = match event.delta {
                                    ScrollDelta::Lines(delta) => delta.y,
                                    ScrollDelta::Pixels(delta) => f32::from(delta.y),
                                };
                                let zoom = cell.pdf_zoom().unwrap_or(100);
                                let next = pdf_ctrl_scroll_zoom(zoom, delta);
                                if next != zoom {
                                    cell.set_pdf_fit(PdfFit::Zoom(next), cx);
                                }
                                cell.pdf_link_press = None;
                                cell.pdf_hover_link = false;
                                return;
                            }
                            // Any scroll moves the page under the pointer, so a
                            // press must not open a link where it no longer is.
                            cell.pdf_link_press = None;
                            cell.pdf_hover_link = false;
                            let top = cell.pdf_scroll.top_item();
                            let changed = if let Some(preview) = cell.preview.as_mut()
                                && let PreviewState::Pdf(pdf) = &mut preview.state
                            {
                                let count = pdf.pages.len();
                                if count > 0 && top < count && pdf.page_index != top {
                                    Arc::make_mut(pdf).page_index = top;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            };
                            if changed {
                                cell.ensure_pdf_pages(top, w, cx);
                                cx.notify();
                            }
                        }))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .children(page_elements);
                    let pages_view = div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .relative()
                        .flex()
                        .flex_col()
                        .child(pages_view)
                        .child(self.pdf_page_events(cx))
                        .when(self.pdf_hover_link, |view| view.cursor_pointer());
                    let viewer = if touch {
                        let strip = div()
                            .id("column-file-pdf-thumbnails")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap_2()
                            .overflow_x_scroll()
                            .children(thumb_buttons);
                        let toggle = Button::new("column-file-pdf-thumbnails-toggle")
                            .label("Pages")
                            .accessibility_label("Show page thumbnails")
                            .selected(self.pdf_thumbs_open)
                            .toggled(self.pdf_thumbs_open)
                            .min_h(rems(2.75))
                            .on_click(cx.listener(|cell, _, _, cx| {
                                cell.pdf_thumbs_open = !cell.pdf_thumbs_open;
                                cx.notify();
                            }));
                        div()
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .w_full()
                                    .items_center()
                                    .gap_2()
                                    .child(toggle)
                                    .when(self.pdf_thumbs_open, |row| row.child(strip)),
                            )
                            .child(pages_view)
                    } else {
                        let sidebar = div()
                            .id("column-file-pdf-thumbnails")
                            .test_support()
                            .w(px(140.))
                            .flex_shrink_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .overflow_y_scroll()
                            .children(thumb_buttons);
                        div()
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .gap_3()
                            .child(sidebar)
                            .child(pages_view)
                    };
                    let rendering = matches!(self.work, Work::Preview);
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .id("column-file-pdf-toolbar")
                                .role(Role::Toolbar)
                                .aria_label("PDF preview tools")
                                .test_support()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .child(
                                    Button::new("column-file-pdf-previous-page")
                                        .label("‹")
                                        .accessibility_label("Previous page")
                                        .disabled(busy || index == 0)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, w, cx| {
                                            let Some(index) = cell.pdf_page_index() else {
                                                return;
                                            };
                                            let rotation = cell.pdf_rotation().unwrap_or(0);
                                            cell.show_pdf_page(
                                                index.saturating_sub(1),
                                                rotation,
                                                w,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    div()
                                        .id("column-file-pdf-page-number")
                                        .role(Role::Status)
                                        .aria_label(format!("{} / {}", index + 1, count))
                                        .test_support()
                                        .text_sm()
                                        .child(format!("{} / {}", index + 1, count)),
                                )
                                .child(
                                    Button::new("column-file-pdf-next-page")
                                        .label("›")
                                        .accessibility_label("Next page")
                                        .disabled(busy || index + 1 >= count)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, w, cx| {
                                            let Some(index) = cell.pdf_page_index() else {
                                                return;
                                            };
                                            let rotation = cell.pdf_rotation().unwrap_or(0);
                                            cell.show_pdf_page(index + 1, rotation, w, cx);
                                        })),
                                )
                                .child(
                                    Button::new("column-file-pdf-zoom-out")
                                        .label("−")
                                        .accessibility_label("Zoom out")
                                        .disabled(busy || zoom <= PDF_MIN_ZOOM)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, _, cx| {
                                            let next = pdf_zoom_out(cell.pdf_zoom().unwrap_or(100));
                                            cell.set_pdf_fit(PdfFit::Zoom(next), cx);
                                        })),
                                )
                                .child(
                                    Button::new("column-file-pdf-zoom-reset")
                                        .label(format!("{zoom}%"))
                                        .accessibility_label("Reset PDF zoom")
                                        .disabled(busy)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, _, cx| {
                                            cell.set_pdf_fit(PdfFit::Zoom(100), cx);
                                        })),
                                )
                                .child(
                                    Button::new("column-file-pdf-zoom-in")
                                        .label("+")
                                        .accessibility_label("Zoom in")
                                        .disabled(busy || zoom >= PDF_MAX_ZOOM)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, _, cx| {
                                            let next = pdf_zoom_in(cell.pdf_zoom().unwrap_or(100));
                                            cell.set_pdf_fit(PdfFit::Zoom(next), cx);
                                        })),
                                )
                                .child(
                                    Button::new("column-file-pdf-fit-page")
                                        .label("Fit page")
                                        .disabled(busy)
                                        .selected(pdf.fit == PdfFit::Page)
                                        .toggled(pdf.fit == PdfFit::Page)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, _, cx| {
                                            cell.set_pdf_fit(PdfFit::Page, cx);
                                        })),
                                )
                                .child(
                                    Button::new("column-file-pdf-fit-width")
                                        .label("Fit width")
                                        .disabled(busy)
                                        .selected(pdf.fit == PdfFit::Width)
                                        .toggled(pdf.fit == PdfFit::Width)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(|cell, _, _, cx| {
                                            cell.set_pdf_fit(PdfFit::Width, cx);
                                        })),
                                )
                                .child(
                                    Button::new("column-file-pdf-rotate")
                                        .label("Rotate")
                                        .accessibility_label("Rotate PDF page clockwise")
                                        .disabled(busy)
                                        .when(touch, |button| button.min_h(rems(2.75)))
                                        .on_click(cx.listener(move |cell, _, w, cx| {
                                            cell.show_pdf_page(index, (rotation + 90) % 360, w, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("column-file-pdf-search-row")
                                        .test_support()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Input::new(&self.pdf_search)
                                                .id("column-file-pdf-search")
                                                .aria_label("Search PDF")
                                                .disabled(busy)
                                                .w(px(180.))
                                                .when(touch, |input| input.min_h(rems(2.75))),
                                        )
                                        .child(
                                            Button::new("column-file-pdf-search-previous")
                                                .label("Previous match")
                                                .accessibility_label("Previous match")
                                                .disabled(busy || !has_matches)
                                                .when(touch, |button| button.min_h(rems(2.75)))
                                                .on_click(cx.listener(|cell, _, w, cx| {
                                                    cell.step_pdf_match(-1, w, cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("column-file-pdf-search-count")
                                                .role(Role::Status)
                                                .aria_label(search_label.clone())
                                                .test_support()
                                                .text_xs()
                                                .text_color(if self.pdf_text_error {
                                                    cx.theme().danger
                                                } else {
                                                    cx.theme().muted_foreground
                                                })
                                                .child(search_label),
                                        )
                                        .child(
                                            Button::new("column-file-pdf-search-next")
                                                .label("Next match")
                                                .accessibility_label("Next match")
                                                .disabled(busy || !has_matches)
                                                .when(touch, |button| button.min_h(rems(2.75)))
                                                .on_click(cx.listener(|cell, _, w, cx| {
                                                    cell.step_pdf_match(1, w, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("column-file-pdf-copy-selection")
                                                .label("Copy text")
                                                .accessibility_label("Copy selected PDF text")
                                                .disabled(busy || self.pdf_selection.is_none())
                                                .when(touch, |button| button.min_h(rems(2.75)))
                                                .on_click(cx.listener(|cell, _, _, cx| {
                                                    cell.copy_pdf_selection(cx);
                                                })),
                                        ),
                                ),
                        )
                        .when(rendering, |view| {
                            view.child(
                                div()
                                    .id("column-file-pdf-rendering")
                                    .role(Role::Status)
                                    .aria_label(PDF_RENDERED_NOTE)
                                    .test_support()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(PDF_RENDERED_NOTE),
                            )
                        })
                        .child(viewer)
                        .into_any_element()
                }
                PreviewState::PdfLocked(locked) => {
                    let failed = locked.failed;
                    div()
                        .w_full()
                        .max_w(px(420.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .id("column-file-pdf-password-note")
                                .role(if failed { Role::Alert } else { Role::Status })
                                .test_support()
                                .text_center()
                                .text_color(if failed {
                                    cx.theme().danger
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(if failed {
                                    PDF_WRONG_PASSWORD_NOTE
                                } else {
                                    PDF_PASSWORD_NOTE
                                }),
                        )
                        .child(
                            Input::new(&self.pdf_password)
                                .id("column-file-pdf-password")
                                .aria_label("PDF password")
                                .disabled(busy)
                                .w_full()
                                .when(touch, |input| input.large().min_h(rems(3.25))),
                        )
                        .child(
                            Button::new("column-file-pdf-unlock")
                                .label("Open PDF")
                                .disabled(busy)
                                .when(touch, |button| button.large().min_h(rems(2.75)))
                                .on_click(cx.listener(|cell, _, w, cx| {
                                    let password = cell.pdf_password.read(cx).value().to_string();
                                    cell.unlock_pdf(password, w, cx);
                                })),
                        )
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
                    .when(!continuous_pdf, |content| {
                        content.overflow_y_scroll().overflow_x_scroll()
                    })
                    .when(continuous_pdf, |content| content.overflow_hidden().p_0())
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .when(
                        text || pdf || audio || video || document || archive,
                        |content| content.items_stretch().justify_start(),
                    )
                    .children(
                        self.error
                            .as_ref()
                            .filter(|_| self.standalone)
                            .map(|error| {
                                div()
                                    .id("column-files-error")
                                    .test_support()
                                    .role(Role::Alert)
                                    .aria_label(error.clone())
                                    .text_color(cx.theme().danger)
                                    .child(error.clone())
                                    .child(
                                        self.preview_button("column-file-preview-retry", cx)
                                            .label("Retry")
                                            .disabled(busy)
                                            .on_click(cx.listener(move |cell, _, w, cx| {
                                                cell.preview(id, w, cx)
                                            })),
                                    )
                            }),
                    )
                    .child(content),
            );
            if let Some(pip) = self.render_pip(touch, cx) {
                body = body.child(pip);
            }
            return body.into_any_element();
        }
        if self.standalone {
            // A directly opened preview is never the Files manager: hold the
            // preview surface while the page (Previous/Next) is being read.
            let mut body = div()
                .id("column-file-preview-loading")
                .role(if self.error.is_some() {
                    Role::Alert
                } else {
                    Role::Status
                })
                .test_support()
                .flex()
                .flex_col()
                .gap_3()
                .child(if let Some(error) = &self.error {
                    error.clone()
                } else {
                    "Loading file preview…".to_owned()
                });
            if self.error.is_some() {
                body = body.child(
                    Button::new("column-file-preview-close-loading")
                        .label("Close")
                        .on_click(cx.listener(|cell, _, w, cx| {
                            cell.open = false;
                            cell.standalone = false;
                            cell.pending_preview = None;
                            cell._text_copy_events = None;
                            cell.error = None;
                            w.close_dialog(cx);
                            cell.focus.focus(w, cx);
                            cx.notify();
                        })),
                );
            }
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
        }
        let mut rows: Vec<ManagerRow> = Vec::new();
        if let Some(page) = &self.page {
            for index in 0..page.files.len() {
                rows.push(ManagerRow::File(index));
            }
            if page.total_count == 0 {
                rows.push(ManagerRow::Empty);
            }
        }
        rows.push(ManagerRow::Footer);
        let cache = self.manager_row_heights.clone();
        let heights: Vec<f32> = rows
            .iter()
            .map(|row| {
                cache
                    .borrow()
                    .get(&row.code())
                    .copied()
                    .unwrap_or_else(|| row.fallback())
                    + 12.
            })
            .collect();
        let sizes: Rc<Vec<gpui_kit::Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(rows);
        let cache_in = cache.clone();
        let list = v_virtual_list(
            cx.entity(),
            "column-files-list",
            sizes,
            move |this, visible, _window, cx| {
                let busy = this.pending();
                let touch = this.presentation.is_touch();
                visible
                    .filter_map(|index| {
                        let row = *rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match row {
                            ManagerRow::File(file_index) => {
                                let page = this.page.as_ref()?;
                                let file = page.files.get(file_index)?;
                                this.manager_file_row(file, busy, touch, cx)
                            }
                            ManagerRow::Empty => div()
                                .id("column-files-empty")
                                .role(Role::Status)
                                .test_support()
                                .py_4()
                                .child("No files in this cell. Upload files to this column.")
                                .into_any_element(),
                            ManagerRow::Footer => this.manager_footer(busy, touch, cx),
                        };
                        let key = row.code();
                        let weak = cx.weak_entity();
                        let cache = cache_in.clone();
                        let content =
                            div()
                                .w_full()
                                .child(content)
                                .on_prepaint(move |bounds, _, cx| {
                                    let measured = f32::from(bounds.size.height);
                                    let changed = {
                                        let mut map = cache.borrow_mut();
                                        match map.get(&key) {
                                            Some(old) if (*old - measured).abs() <= 0.5 => false,
                                            _ => {
                                                map.insert(key, measured);
                                                true
                                            }
                                        }
                                    };
                                    if changed {
                                        let _ = weak.update(cx, |_, cx| cx.notify());
                                    }
                                });
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.manager_scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .flex_1()
        .min_h_0()
        .w_full();
        body = body.child(div().flex().flex_col().flex_1().min_h_0().child(list));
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
                table.binding = session::Session::unavailable().with_file_picker(move |_, _| {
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
            MAX_FILE_BYTES,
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
            assert_eq!(
                w.find("column-files-error").label(),
                Some("The server could not be reached. Retry when the connection is restored."),
                "A file at the shared limit reaches the revision read without allocating its bytes"
            );
            cell.update(cx, |cell, cx| {
                cell.pending_files[0].size = MAX_FILE_BYTES + 1;
                cell.upload(w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(reads.get(), 0);
            assert_eq!(cell.read(cx).pending_files.len(), 1);
            assert_eq!(
                w.find("column-files-error").label(),
                Some(
                    format!(
                        "retained.txt exceeds the {} MiB file limit. Your remaining selection is retained.",
                        MAX_FILE_BYTES / 1024 / 1024
                    )
                    .as_str()
                )
            );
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
                .with_file_picker(move |_, _| {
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
            PreviewKind::Archive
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
            LoadPlan::Read(PreviewKind::Archive)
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
    fn files_native_text_modes_keep_derived_identity_and_open_original_bytes(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let source = "Name,Note\nAlice,\"line one\nline two\"\nBob,\"a\"\"quote\"";
        let original = Arc::new(format!("\u{feff}{source}").into_bytes());
        let opened = Rc::new(RefCell::new(Vec::new()));
        let captured = opened.clone();
        let copy_callback = Rc::new(RefCell::new(None::<session::RichCopyCallback>));
        let copy_installs = Rc::new(Cell::new(0));
        let copy_drops = Rc::new(Cell::new(0));
        struct CopySubscription(Rc<Cell<usize>>);
        impl Drop for CopySubscription {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let callback_slot = copy_callback.clone();
        let installs = copy_installs.clone();
        let drops = copy_drops.clone();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(snapshot(), w, cx));
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.binding = session::Session::unavailable()
                    .with_file_opener(move |download| {
                        captured.borrow_mut().push(download.bytes().to_vec());
                        Box::pin(async { Ok(Some(Box::new(()) as Box<dyn std::any::Any>)) })
                    })
                    .with_rich_copy_events(move |callback| {
                        installs.set(installs.get() + 1);
                        *callback_slot.borrow_mut() = Some(callback);
                        Some(Box::new(CopySubscription(drops.clone())))
                    });
                assert_eq!(
                    copy_installs.get(),
                    0,
                    "closed cells install no copy handler"
                );
                cell.presentation = UiPresentation::Mobile;
                cell.open = true;
                cell.standalone = true;
                cell.focus.focus(w, cx);
                cell.preview = Some(Preview {
                    file: page_of(
                        "quoted.csv",
                        original.len() as u64,
                        "application/octet-stream",
                    )
                    .files[0]
                        .clone(),
                    state: PreviewState::Text(source.into()),
                    original: Some(original.clone()),
                });
                cell.text_preview = Some(text::TextPreview::derive(
                    source,
                    "quoted.csv",
                    "application/octet-stream",
                ));
                cell.text_raw = false;
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find("file-text-mode-formatted").label(), Some("Table"));
            assert!(w.find("file-text-table").visible());
            assert_eq!(w.find("file-text-cell-0-1").label(), Some("Name"));
            for column in 0..3 {
                let header = w.find(format!("file-text-cell-head-{column}")).bounds();
                assert!(
                    header.size.height < px(40.),
                    "native short header must stay on one line: {header:?}"
                );
            }
            assert_eq!(
                w.find("file-text-cell-1-2").label(),
                Some("line one\nline two")
            );
            let footer = w.find("native-file-preview-footer").bounds();
            assert!(footer.contains(&w.find("file-text-modes").bounds().center()));
            let derived = cell.read(cx).text_preview.as_ref().unwrap() as *const text::TextPreview;
            for raw in [true, false, true] {
                w.click(
                    if raw {
                        "file-text-mode-raw"
                    } else {
                        "file-text-mode-formatted"
                    },
                    cx,
                );
                w.render_frame(cx);
                assert_eq!(cell.read(cx).text_raw, raw);
                assert_eq!(
                    cell.read(cx).text_preview.as_ref().unwrap() as *const text::TextPreview,
                    derived
                );
                let preview = cell.read(cx).preview.as_ref().unwrap();
                assert!(Arc::ptr_eq(preview.original.as_ref().unwrap(), &original));
                assert_eq!(preview.state, PreviewState::Text(source.into()));
                assert!(cell.read(cx).request.is_none());
                if raw {
                    let pre = w.find("file-text-pre");
                    assert!(
                        gpui_kit::base::test_support::texts(w)
                            .iter()
                            .any(
                                |text| text.path().starts_with(pre.path()) && text.text() == source
                            )
                    );
                }
            }
            let pre = w.find("file-text-pre");
            let text_bounds = gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|text| text.path().starts_with(pre.path()) && text.text() == source)
                .unwrap()
                .bounds();
            w.drag(
                text_bounds.origin + point(px(1.), px(8.)),
                point(text_bounds.right() - px(1.), text_bounds.top() + px(8.)),
                cx,
            );
            // A full first-line drag includes its following line break.
            assert_eq!(
                gpui_kit::base::TextSelection::selected_text(w, cx),
                "Name,Note\n"
            );
        })
        .unwrap();
        assert_eq!(
            copy_installs.get(),
            1,
            "mode changes retain one subscription"
        );
        let copy = copy_callback.borrow().as_ref().unwrap().clone();
        let payload = copy(false).expect("selected raw text supplies a plain copy payload");
        assert_eq!(payload.text, "Name,Note\n");
        assert!(payload.html.is_none());
        assert!(payload.files.is_empty());
        assert!(payload.deferred_files.is_none());
        assert!(
            copy(true).is_none(),
            "a read-only preview cannot commit a cut"
        );
        cx.update_window(window, |_, w, cx| {
            assert_eq!(
                gpui_kit::base::TextSelection::selected_text(w, cx),
                "Name,Note\n",
                "cut leaves both selection and original content unchanged"
            );
            w.render_frame(cx);
            assert!(w.find("preview-copy-selection").visible());
            w.click("native-file-preview-open", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(opened.borrow().as_slice(), &[original.as_ref().clone()]);
        cx.update_window(window, |_, w, cx| {
            w.click("native-file-preview-close", cx);
            let cell = table.read(cx).columns.files[&ids()].read(cx);
            assert!(cell.text_preview.is_none());
            assert!(cell.preview.is_none());
        })
        .unwrap();
        assert_eq!(copy_drops.get(), 1, "Close releases the OS subscription");
        assert!(
            copy(false).is_none(),
            "a closed viewer provides no copy payload"
        );
    }

    #[gpui_kit::test]
    fn files_standalone_preview_matches_source_chrome_and_csv_column_growth(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            w.resize(size(px(1200.), px(1000.)));
            w.bounds_changed(cx);
            table.update(cx, |table, cx| table.accept_columns(snapshot(), w, cx));
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                let raw = "Name,Note\nAlice,x";
                let mut page = page_of("layout.csv", raw.len() as u64, "text/csv");
                let first = page.files[0].clone();
                let mut second = first.clone();
                second.id = Uuid::from_u128(902);
                second.name = "second.csv".into();
                page.files.push(second);
                page.total_count = 2;
                cell.presentation = UiPresentation::Desktop;
                cell.open = true;
                cell.standalone = true;
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    file: first,
                    state: PreviewState::Text(raw.into()),
                    original: Some(Arc::new(raw.as_bytes().to_vec())),
                });
                cell.text_preview = Some(text::TextPreview::derive(raw, "layout.csv", "text/csv"));
                cell.text_raw = false;
                cell.show_dialog(w, cx);
                cx.notify();
            });
            w.render_frame(cx);
            let header = w.find("file-preview-header").bounds();
            let toolbar = w.find("file-preview-toolbar").bounds();
            let content = w.find("column-file-preview-content").bounds();
            let tolerance = 1. / w.scale_factor() + 0.01;
            assert!(
                (f32::from(header.size.height) - 73.).abs() <= tolerance,
                "{header:?}"
            );
            assert!(
                (f32::from(toolbar.size.height) - 36.).abs() <= tolerance,
                "{toolbar:?}"
            );
            assert!(
                (f32::from(content.size.height) - 620.).abs() <= tolerance,
                "{content:?}"
            );
            assert!(
                (f32::from(w.find("file-preview-title").bounds().left() - header.left()) - 24.)
                    .abs()
                    <= tolerance
            );
            assert!(
                (f32::from(w.find("file-text-modes").bounds().left() - content.left()) - 16.).abs()
                    <= tolerance,
                "content padding is applied once"
            );
            assert_eq!(
                w.find("column-file-preview-previous").disabled(),
                Some(true)
            );
            assert_ne!(w.find("column-file-preview-next").disabled(), Some(true));
            assert!(w.try_find("column-file-preview-retry").is_none());
            let row = w.find("file-text-cell-head-0").bounds();
            let column = w.find("file-text-cell-head-1").bounds();
            let ratio = f32::from(column.size.width) / f32::from(row.size.width);
            assert!(
                ratio > 1.7 && ratio < 1.95,
                "intrinsic100:55 columns must grow proportionally: {row:?}, {column:?}"
            );
            let notice = w.find("file-text-notice").bounds();
            assert!(
                (f32::from(notice.size.height) - 14.).abs() <= tolerance,
                "caption uses the source's normal 12px text line: {notice:?}"
            );
            assert!(
                (f32::from(row.size.height) - 30.).abs() <= tolerance,
                "table header uses normal 13px text line: {row:?}"
            );
            let data = w.find("file-text-cell-0-1").bounds();
            assert!(
                (f32::from(data.size.height) - 33.2).abs() <= tolerance,
                "data cells retain the source's 1.4 line height: {data:?}"
            );
            w.click("file-text-mode-raw", cx);
            w.render_frame(cx);
            let pre = w.find("file-text-pre").bounds();
            assert!(
                (f32::from(pre.size.height) - 30.).abs() <= tolerance,
                "two raw lines use 15px mono line height: {pre:?}"
            );
            cell.update(cx, |cell, cx| {
                cell.work = Work::Preview;
                cx.notify();
            });
            w.render_frame(cx);
            assert_ne!(w.find("column-file-preview-close").disabled(), Some(true));
            w.click("column-file-preview-close", cx);
            assert!(!cell.read(cx).open);
            assert!(cell.read(cx).preview.is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_markdown_uses_intrinsic_marked_tables_and_reference_heading_metrics(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let raw = "# Preview validation\n\nParagraph one.\n\n| Column A | Column B |\n|---|---|\n| **first** | *second* |";
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(snapshot(), w, cx));
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.presentation = UiPresentation::Desktop;
                cell.open = true;
                cell.standalone = true;
                cell.preview = Some(Preview {
                    file: page_of("layout.md", raw.len() as u64, "text/markdown").files[0].clone(),
                    state: PreviewState::Text(raw.into()),
                    original: Some(Arc::new(raw.as_bytes().to_vec())),
                });
                cell.text_preview =
                    Some(text::TextPreview::derive(raw, "layout.md", "text/markdown"));
                cell.text_raw = false;
                cell.show_dialog(w, cx);
                cx.notify();
            });
            w.render_frame(cx);
            let heading = w.find("file-md-heading-root-0").bounds();
            let paragraph = w.find("file-md-paragraph-root-1").bounds();
            // GPUI snaps line and block bounds to device pixels: at 2x,
            // CSS's 21.7px line can occupy a measured 21.5px box.
            let device_pixel = 1. / w.scale_factor() + 0.01;
            assert!(
                (f32::from(heading.size.height) - 43.4).abs() <= device_pixel,
                "{heading:?}"
            );
            assert!(
                (f32::from(paragraph.size.height) - 21.7).abs() <= device_pixel,
                "{paragraph:?}"
            );
            assert!((f32::from(paragraph.top() - heading.bottom()) - 18.76).abs() <= device_pixel);
            let md_table = w.find("file-md-table-root-2").bounds();
            assert!(
                md_table.size.width < px(200.),
                "Markdown's two short columns remain intrinsic: {md_table:?}"
            );
            for column in 0..2 {
                let header = w.find(format!("file-md-cell-root-2-0-{column}")).bounds();
                assert!(
                    (f32::from(header.size.height) - 34.7).abs() <= device_pixel,
                    "headers must stay one line: {header:?}"
                );
            }
            w.close_dialog(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.presentation = UiPresentation::Mobile;
                cell.open = true;
                cell.standalone = true;
                cell.preview = Some(Preview {
                    file: page_of("layout.md", raw.len() as u64, "text/markdown").files[0].clone(),
                    state: PreviewState::Text(raw.into()),
                    original: Some(Arc::new(raw.as_bytes().to_vec())),
                });
                cell.text_preview =
                    Some(text::TextPreview::derive(raw, "layout.md", "text/markdown"));
                cell.text_raw = false;
                cx.notify();
            });
            w.render_frame(cx);
            let native_table = w.find("file-md-table-root-2").bounds();
            assert!(native_table.size.width < px(200.));
            assert!(
                native_table.size.width < w.find("file-text-rendered-markdown").bounds().size.width
            );
            let native_heading = w.find("file-md-heading-root-0").bounds();
            assert!(
                native_heading.size.height >= px(32.),
                "native heading linebox: {native_heading:?}"
            );
            w.click("file-text-mode-raw", cx);
            w.render_frame(cx);
            assert!(w.try_find("file-md-table-root-2").is_none());
            assert!(w.find("file-text-pre").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_desktop_text_modes_stay_above_body_and_invalid_csv_keeps_raw(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(snapshot(), w, cx));
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                let raw = "first,second\n\"malformed";
                cell.presentation = UiPresentation::default();
                cell.open = true;
                cell.standalone = true;
                cell.preview = Some(Preview {
                    file: page_of("invalid.csv", raw.len() as u64, "text/csv").files[0].clone(),
                    state: PreviewState::Text(raw.into()),
                    original: Some(Arc::new(raw.as_bytes().to_vec())),
                });
                cell.text_preview = Some(text::TextPreview::derive(raw, "invalid.csv", "text/csv"));
                cell.text_raw = true;
                cell.show_dialog(w, cx);
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find("file-text-mode-formatted").disabled(), Some(true));
            assert_eq!(
                w.find("file-text-notice").label(),
                Some("Invalid quoting at record 2, column 1. Showing Raw.")
            );
            assert!(
                w.find("file-text-modes").bounds().bottom()
                    < w.find("file-text-pre").bounds().top()
            );
            assert!(w.try_find("native-file-preview-footer").is_none());
            w.click("file-text-mode-formatted", cx);
            w.render_frame(cx);
            assert!(cell.read(cx).text_raw);
            assert!(w.try_find("file-text-table").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_native_fullscreen_image_uses_source_zoom_pan_reset_and_close_while_busy(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::InputEvent as _;
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(snapshot(), w, cx));
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.presentation = UiPresentation::Mobile;
                cell.open = true;
                cell.standalone = true;
                cell.focus.focus(w, cx);
                cell.preview = Some(Preview {
                    file: page_of("photo.png", PNG_1X1.len() as u64, "image/png").files[0].clone(),
                    state: loaded_preview(
                        PreviewKind::Image,
                        "image/png",
                        PNG_1X1.to_vec(),
                        cx.svg_renderer(),
                    ),
                    original: Some(Arc::new(PNG_1X1.to_vec())),
                });
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("native-file-preview").bounds().size,
                w.viewport_size()
            );
            assert!(w.find("native-file-preview-close").visible());
            assert!(w.try_find("column-file-preview-zoom-in").is_none());
            w.click_with_options(
                "native-file-preview-picture",
                gpui_kit::test::ClickOptions::new().with_count(2),
                cx,
            );
            w.render_frame(cx);
            assert_eq!(cell.read(cx).zoom, 2.5);
            let bounds = w.find("native-file-preview-picture").bounds();
            w.drag(
                bounds.center(),
                bounds.center() + point(px(5000.), px(5000.)),
                cx,
            );
            w.render_frame(cx);
            assert_eq!(cell.read(cx).native_pan.x, bounds.size.width * 0.75);
            assert_eq!(cell.read(cx).native_pan.y, bounds.size.height * 0.75);
            let center = bounds.center();
            for (phase, delta) in [(TouchPhase::Started, 0.), (TouchPhase::Moved, 9.)] {
                w.dispatch_event(
                    gpui_kit::PinchEvent {
                        position: center,
                        phase,
                        delta,
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
            }
            assert_eq!(cell.read(cx).zoom, 5.);
            w.dispatch_event(
                gpui_kit::PinchEvent {
                    position: center,
                    phase: TouchPhase::Cancelled,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(cell.read(cx).zoom, 2.5);
            w.click("native-file-preview-reset", cx);
            assert_eq!(cell.read(cx).zoom, 1.);
            assert_eq!(cell.read(cx).native_pan, Point::default());
            cell.update(cx, |cell, cx| {
                cell.work = Work::Preview;
                cx.notify();
            });
            w.render_frame(cx);
            w.click("native-file-preview-close", cx);
            w.render_frame(cx);
            assert!(!cell.read(cx).native_preview_open());
            assert!(cell.read(cx).preview.is_none());
            assert!(w.try_find("native-file-preview").is_none());
        })
        .unwrap();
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
                    Box::pin(async { Ok(true) })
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

    const PDF_TWO_PAGES: &[u8] = concat!(
        "%PDF-1.7\n",
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n",
        "2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >> endobj\n",
        "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 6 0 R >> >> /Contents 5 0 R >> endobj\n",
        "4 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 6 0 R >> >> /Contents 7 0 R >> endobj\n",
        "5 0 obj << /Length 60 >> stream\n",
        "BT /F1 24 Tf 40 120 Td (Page 1) Tj 90 -65 Td (Page 1) Tj ET\n",
        "endstream endobj\n",
        "6 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n",
        "7 0 obj << /Length 38 >> stream\n",
        "BT /F1 24 Tf 40 120 Td (Page 2) Tj ET\n",
        "endstream endobj\n",
        "trailer << /Root 1 0 R >>\n",
        "%%EOF\n",
    )
    .as_bytes();

    #[test]
    fn files_pdf_renders_pages_and_rotates_the_page_geometry() {
        let first = render_pdf_page(PDF_TWO_PAGES, 0, 0, "").unwrap();
        assert_eq!(first.page_count, 2);
        assert!((first.page_width - 300.).abs() < 0.01);
        assert!((first.page_height - 200.).abs() < 0.01);
        assert!(first.image.size(0).width.0 > 0);
        let rotated = render_pdf_page(PDF_TWO_PAGES, 0, 90, "").unwrap();
        assert!((rotated.page_width - 200.).abs() < 0.01);
        assert!((rotated.page_height - 300.).abs() < 0.01);
        assert_eq!(
            rotated.image.size(0).width,
            first.image.size(0).height,
            "a quarter turn swaps the raster axes"
        );
    }

    const PDF_RED_PAGE: &[u8] = concat!(
        "%PDF-1.7\n",
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n",
        "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n",
        "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >> endobj\n",
        "4 0 obj << /Length 26 >> stream\n",
        "1 0 0 rg 0 0 100 100 re f\n",
        "endstream endobj\n",
        "trailer << /Root 1 0 R >>\n",
        "%%EOF\n",
    )
    .as_bytes();

    #[test]
    fn files_pdf_raster_keeps_red_in_gpui_bgra_order() {
        let page = render_pdf_page(PDF_RED_PAGE, 0, 0, "").unwrap();
        let width = page.image.size(0).width.0 as usize;
        let height = page.image.size(0).height.0 as usize;
        let bytes = page.image.as_bytes(0).unwrap();
        let offset = ((height / 2) * width + width / 2) * 4;
        assert_eq!(
            &bytes[offset..offset + 3],
            &[0, 0, 255],
            "GPUI's RenderImage receives BGRA bytes, so a red PDF pixel is 0,0,255"
        );
    }

    #[test]
    fn files_pdf_zoom_steps_clamp_between_fifty_and_four_hundred_percent() {
        assert_eq!(pdf_zoom_out(100), 75);
        assert_eq!(pdf_zoom_out(50), 50);
        assert_eq!(pdf_zoom_in(100), 125);
        assert_eq!(pdf_zoom_in(400), 400);
    }

    #[test]
    fn files_pdf_page_cache_keeps_a_bounded_window_around_the_visible_page() {
        let render = render_pdf_page(PDF_TWO_PAGES, 0, 0, "").expect("page one renders");
        let mut preview = PdfPreview::new(Arc::new(PDF_TWO_PAGES.to_vec()), String::new(), render);
        assert_eq!(preview.page_count(), 2);
        assert!(preview.pages[0].image.is_some());
        assert!(
            preview.pages[1].image.is_none(),
            "continuous pages start unrendered until the viewer asks for them"
        );
        let second = render_pdf_page(PDF_TWO_PAGES, 1, 90, "").expect("page two renders");
        preview.page_index = 1;
        preview.insert_page(1, second);
        assert!(preview.pages[1].image.is_some());
        assert!(
            (preview.pages[1].width - 200.).abs() < 0.01,
            "the slot takes the rotated page geometry"
        );

        // Twenty loaded pages trim down to the cache cap, nearest the viewport.
        let mut pages = Vec::new();
        for _ in 0..20 {
            pages.push(PdfPage {
                width: 300.,
                height: 200.,
                image: raster_image(1, 1, vec![255, 0, 0, 255]),
                thumb: None,
                failed: false,
                links: Vec::new(),
            });
        }
        let mut bounded = PdfPreview {
            bytes: Arc::new(PDF_TWO_PAGES.to_vec()),
            password: String::new(),
            pages,
            page_index: 10,
            fit: PdfFit::Page,
            rotation: 0,
        };
        bounded.trim_cache();
        assert_eq!(
            bounded
                .pages
                .iter()
                .filter(|page| page.image.is_some())
                .count(),
            PDF_CACHED_PAGES
        );
        assert!(bounded.pages[10].image.is_some());
        assert!(bounded.pages[0].image.is_none());
    }

    #[test]
    fn files_pdf_search_lists_each_occurrence_case_insensitively() {
        let pages = extract_pdf_text(PDF_TWO_PAGES, "").unwrap();
        let matches = find_pdf_matches(&pages, "PAGE");
        assert_eq!(
            matches.iter().map(|hit| hit.page).collect::<Vec<_>>(),
            [0, 0, 1]
        );
        assert_ne!(matches[0].bytes, matches[1].bytes);
        for hit in matches {
            assert_eq!(&pages[hit.page].text[hit.bytes], "Page");
        }
        assert!(find_pdf_matches(&pages, "   ").is_empty());
        assert!(find_pdf_matches(&pages, "absent").is_empty());
    }

    #[test]
    fn files_pdf_text_extraction_reads_glyphs_page_by_page() {
        let pages = extract_pdf_text(PDF_TWO_PAGES, "").expect("the fixture opens");
        assert_eq!(pages.len(), 2);
        assert!(
            pages[0].text.contains("Page 1"),
            "the first page's glyph text is searchable: {:?}",
            pages[0].text
        );
        assert!(
            pages[1].text.contains("Page 2"),
            "the second page's glyph text is searchable: {:?}",
            pages[1].text
        );
    }

    #[test]
    fn files_pdf_is_a_read_preview_within_the_shared_size_limit() {
        assert_eq!(
            preview_plan("application/pdf", "doc.pdf", 100),
            LoadPlan::Read(PreviewKind::Pdf)
        );
        assert_eq!(
            preview_plan("application/pdf", "doc.pdf", MAX_PREVIEW_BYTES + 1),
            LoadPlan::Note(TOO_LARGE_NOTE)
        );
        assert_eq!(
            preview_plan("application/octet-stream", "sheet.pdf", 100),
            LoadPlan::Read(PreviewKind::Pdf)
        );
    }

    /// A real 96x64 lossy AVIF: red/green on the top half, blue/yellow below.
    const AVIF_SAMPLE: &[u8] = include_bytes!("../../tests/fixtures/avif-sample.avif");

    #[test]
    fn files_avif_fixture_decodes_to_the_expected_size_and_a_raster() {
        let (width, height, rgba) = decode_avif_rgba(AVIF_SAMPLE).expect("the fixture decodes");
        assert_eq!((width, height), (96, 64));
        assert_eq!(rgba.len(), 96 * 64 * 4);
        assert!(
            rgba.iter().any(|byte| *byte != 0),
            "the fixture decodes real pixels"
        );
        let image = raster_image(width, height, rgba).expect("a full pixel buffer rasterizes");
        assert_eq!(image.size(0).width.0, 96);
        assert_eq!(image.size(0).height.0, 64);
        assert!(
            !image.as_bytes(0).expect("one frame").is_empty(),
            "the raster keeps its BGRA frame"
        );
    }

    #[test]
    fn files_avif_rejects_bytes_that_are_not_a_picture() {
        assert!(decode_avif_rgba(&[0, 1, 2]).is_none());
        assert!(decode_avif_rgba(PNG_1X1).is_none());
    }

    #[test]
    fn files_image_raster_swizzles_straight_rgba_to_bgra() {
        let image = raster_image(1, 1, vec![255, 0, 0, 255]).expect("one red pixel");
        assert_eq!(
            image.as_bytes(0).expect("one frame"),
            &[0, 0, 255, 255],
            "a straight-alpha red pixel becomes BGRA, never premultiplied"
        );
    }

    #[test]
    fn files_image_raster_rejects_a_buffer_that_cannot_hold_the_pixels() {
        assert!(raster_image(1, 1, vec![0, 1, 2]).is_none());
        assert!(raster_image(2, 2, vec![0; 15]).is_none());
        assert!(raster_image(0, 1, Vec::new()).is_none());
    }

    const PDF_LINK_PAGE: &[u8] = concat!(
        "%PDF-1.7\n",
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n",
        "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n",
        "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200]",
        " /Resources << /Font << /F1 6 0 R >> >> /Contents 5 0 R /Annots [7 0 R] >> endobj\n",
        "5 0 obj << /Length 42 >> stream\n",
        "BT /F1 24 Tf 40 120 Td (Link page) Tj ET\n",
        "endstream endobj\n",
        "6 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n",
        "7 0 obj << /Type /Annot /Subtype /Link /Rect [60 30 240 80]",
        " /A << /S /URI /URI (https://example.com/gpo) >> >> endobj\n",
        "trailer << /Root 1 0 R >>\n",
        "%%EOF\n",
    )
    .as_bytes();

    #[test]
    fn files_pdf_links_arrive_with_the_page_geometry() {
        let render = render_pdf_page(PDF_LINK_PAGE, 0, 0, "").unwrap();
        assert_eq!(render.links.len(), 1);
        assert_eq!(
            render.links[0].target,
            PdfTarget::External("https://example.com/gpo".into())
        );
        let rect = render.links[0].rect;
        assert!((rect.x0 - 0.2).abs() < 0.001, "{rect:?}");
        assert!((rect.x1 - 0.8).abs() < 0.001, "{rect:?}");
        assert!((rect.y0 - 0.6).abs() < 0.001, "{rect:?}");
        assert!((rect.y1 - 0.85).abs() < 0.001, "{rect:?}");
    }

    #[test]
    fn files_pdf_ctrl_scroll_steps_zoom_and_stops_at_the_limits() {
        assert_eq!(pdf_ctrl_scroll_zoom(100, 12.), 125);
        assert_eq!(pdf_ctrl_scroll_zoom(100, -12.), 75);
        assert_eq!(pdf_ctrl_scroll_zoom(PDF_MAX_ZOOM, 12.), PDF_MAX_ZOOM);
        assert_eq!(pdf_ctrl_scroll_zoom(PDF_MIN_ZOOM, -12.), PDF_MIN_ZOOM);
        assert_eq!(pdf_ctrl_scroll_zoom(100, 0.), 100);
    }

    /// Put the shared preview on one document, as the ordinary open path would.
    macro_rules! fill_pdf_preview {
        ($window:expr, $table:expr, $bytes:expr, $render:expr, $cx:expr) => {
            $cx.update_window($window, |_, w, cx| {
                let cell = $table.read(cx).columns.files[&ids()].clone();
                cell.update(cx, |cell, cx| {
                    let page = page_of("doc.pdf", $bytes.len() as u64, "application/pdf");
                    let file = page.files[0].clone();
                    cell.page = Some(page);
                    cell.preview = Some(Preview {
                        original: None,
                        file,
                        state: PreviewState::Pdf(Arc::new(PdfPreview::new(
                            $bytes.clone(),
                            String::new(),
                            $render,
                        ))),
                    });
                    cell.loading = false;
                    cell.error = None;
                    cell.work = Work::Idle;
                    cx.notify();
                });
                w.render_frame(cx);
            })
            .unwrap();
        };
    }

    #[gpui_kit::test]
    fn files_pdf_link_named_destination_changes_page(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        let document = std::str::from_utf8(PDF_TWO_PAGES)
            .unwrap()
            .replace("/Catalog", "/Catalog /Names << /Dests << /Kids [8 0 R] >> >>")
            .replace("/Contents 5 0 R", "/Contents 5 0 R /Annots [9 0 R]")
            .replace("trailer", concat!(
                "8 0 obj << /Names [(next) << /D [4 0 R /XYZ null null null] >>] >> endobj\n",
                "9 0 obj << /Subtype /Link /Rect [60 30 240 80] /A << /S /GoTo /D (next) >> >> endobj\n",
                "trailer"
            ));
        let bytes = Arc::new(document.into_bytes());
        let render = render_pdf_page(&bytes, 0, 0, "").unwrap();
        assert_eq!(render.links[0].target, PdfTarget::Page(1));
        cx.update_window(window, |_, w, cx| {
            let mut read = snapshot();
            read.cells[0].value = CellValue::Files(1);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        fill_pdf_preview!(window, table, bytes, render, cx);
        cx.update_window(window, |_, w, cx| {
            let size = w.find("column-file-preview-pdf-page").bounds().size;
            w.click_at(
                "column-file-preview-pdf-page",
                point(size.width * 0.5, size.height * 0.72),
                cx,
            );
            w.render_frame(cx);
            assert_eq!(w.find("column-file-pdf-page-number").label(), Some("2 / 2"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_pdf_link_click_opens_the_target_and_misses_stay_inert(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let bytes = Arc::new(PDF_LINK_PAGE.to_vec());
        let render = render_pdf_page(&bytes, 0, 0, "").unwrap();
        cx.update_window(window, |_, w, cx| {
            let recorder = opened.clone();
            table.update(cx, |table, _| {
                table.binding =
                    table
                        .binding
                        .clone()
                        .with_external_url_opener(move |url, target| {
                            recorder.borrow_mut().push((url.to_owned(), target))
                        });
            });
            let mut read = snapshot();
            read.cells[0].value = CellValue::Files(1);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        fill_pdf_preview!(window, table, bytes, render, cx);
        cx.update_window(window, |_, w, cx| {
            let image = w.find("column-file-preview-pdf-page").bounds();
            let width = f32::from(image.size.width);
            let height = f32::from(image.size.height);
            // The annotation covers x 0.2..0.8, y 0.6..0.85 of the page.
            w.click_at(
                "column-file-preview-pdf-page",
                point(px(width * 0.5), px(height * 0.72)),
                cx,
            );
            assert_eq!(
                opened.borrow().as_slice(),
                &[(
                    "https://example.com/gpo".to_owned(),
                    session::ExternalUrlTarget::NewWindow
                )]
            );
            // A click above the annotation selects nothing and opens nothing.
            w.click_at(
                "column-file-preview-pdf-page",
                point(px(width * 0.5), px(height * 0.2)),
                cx,
            );
            assert_eq!(opened.borrow().len(), 1);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_pdf_link_hover_uses_only_the_link_region(cx: &mut TestAppContext) {
        use gpui_kit::test::TestEventExt;
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let bytes = Arc::new(PDF_LINK_PAGE.to_vec());
        let render = render_pdf_page(&bytes, 0, 0, "").unwrap();
        cx.update_window(window, |_, w, cx| {
            let mut read = snapshot();
            read.cells[0].value = CellValue::Files(1);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        fill_pdf_preview!(window, table, bytes, render, cx);
        let cell = cx.update(|cx| table.read(cx).columns.files[&ids()].clone());
        cx.update_window(window, |_, w, cx| {
            let image = w.find("column-file-preview-pdf-page").bounds();
            let width = f32::from(image.size.width);
            let height = f32::from(image.size.height);
            let at = |fraction: f32| {
                point(
                    image.origin.x + px(width * 0.5),
                    image.origin.y + px(height * fraction),
                )
            };
            w.pointer_move(at(0.72), None, cx);
            assert!(cell.read(cx).pdf_hover_link);
            w.pointer_move(at(0.2), None, cx);
            assert!(!cell.read(cx).pdf_hover_link);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_pdf_ctrl_click_opens_the_link_and_ctrl_wheel_zooms(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let bytes = Arc::new(PDF_LINK_PAGE.to_vec());
        let render = render_pdf_page(&bytes, 0, 0, "").unwrap();
        cx.update_window(window, |_, w, cx| {
            let recorder = opened.clone();
            table.update(cx, |table, _| {
                table.binding =
                    table
                        .binding
                        .clone()
                        .with_external_url_opener(move |url, target| {
                            recorder.borrow_mut().push((url.to_owned(), target))
                        });
            });
            let mut read = snapshot();
            read.cells[0].value = CellValue::Files(1);
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click(trigger(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        fill_pdf_preview!(window, table, bytes, render, cx);
        cx.update_window(window, |_, w, cx| {
            let image = w.find("column-file-preview-pdf-page").bounds();
            let offset = point(
                px(f32::from(image.size.width) * 0.5),
                px(f32::from(image.size.height) * 0.72),
            );
            w.click_with_options(
                "column-file-preview-pdf-page",
                gpui_kit::test::ClickOptions::new()
                    .with_offset(offset)
                    .with_modifiers(gpui_kit::Modifiers {
                        control: true,
                        ..Default::default()
                    }),
                cx,
            );
            assert_eq!(opened.borrow().len(), 1, "Ctrl+click opens the link");
            let cell = table.read(cx).columns.files[&ids()].clone();
            assert_eq!(cell.read(cx).pdf_zoom(), Some(100));
            cell.update(cx, |cell, cx| {
                let next = pdf_ctrl_scroll_zoom(cell.pdf_zoom().unwrap_or(100), 12.);
                cell.set_pdf_fit(PdfFit::Zoom(next), cx);
            });
            assert_eq!(cell.read(cx).pdf_zoom(), Some(125));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_pdf_preview_shows_page_controls_and_navigates(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let bytes = Arc::new(PDF_TWO_PAGES.to_vec());
        let render = render_pdf_page(&bytes, 0, 0, "").unwrap();
        let mut pdf = PdfPreview::new(bytes.clone(), String::new(), render);
        pdf.insert_thumb(0, render_pdf_thumbnail(&bytes, 0, 0, "").unwrap());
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
                let page = page_of("doc.pdf", bytes.len() as u64, "application/pdf");
                let file = page.files[0].clone();
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Pdf(Arc::new(pdf)),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.find("column-file-pdf-toolbar").visible());
            assert!(w.find("column-file-preview-pdf-page").visible());
            assert_eq!(w.find("column-file-pdf-page-number").label(), Some("1 / 2"));
            let loaded = w.find("column-file-pdf-thumb-0").bounds().size;
            let pending = w.find("column-file-pdf-thumb-1").bounds().size;
            assert!(loaded.width >= px(80.) && loaded.height > px(88.));
            assert!(pending.width >= px(80.) && pending.height > px(60.));
            w.click("column-file-pdf-next-page", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            assert_eq!(cell.read(cx).pdf_page_index(), Some(1));
            assert_eq!(w.find("column-file-pdf-page-number").label(), Some("2 / 2"));
            assert_eq!(w.find("column-file-pdf-next-page").disabled(), Some(true));
            w.click("column-file-pdf-fit-width", cx);
            assert_eq!(
                cell.read(cx)
                    .preview
                    .as_ref()
                    .map(|preview| match &preview.state {
                        PreviewState::Pdf(pdf) => pdf.fit,
                        _ => PdfFit::Page,
                    }),
                Some(PdfFit::Width)
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_pdf_search_distinguishes_same_page_matches_and_copies_selected_text(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let bytes = Arc::new(PDF_TWO_PAGES.to_vec());
        let render = render_pdf_page(&bytes, 0, 0, "").unwrap();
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
                let page = page_of("doc.pdf", bytes.len() as u64, "application/pdf");
                let file = page.files[0].clone();
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Pdf(Arc::new(PdfPreview::new(
                        bytes.clone(),
                        String::new(),
                        render,
                    ))),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cx.notify();
            });
            w.render_frame(cx);
            w.click("column-file-pdf-search", cx);
            w.input("Page 2", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            assert_eq!(
                w.find("column-file-pdf-search-count").label(),
                Some("1 of 1")
            );
            assert_eq!(w.find("column-file-pdf-page-number").label(), Some("2 / 2"));
            assert_eq!(cell.read(cx).pdf_page_index(), Some(1));
            // A no-match query keeps the viewer intact and reports the state.
            cell.update(cx, |cell, cx| {
                cell.pdf_search
                    .update(cx, |input, cx| input.set_value("absent", w, cx));
                cell.refresh_pdf_search(w, cx);
                cx.notify();
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find("column-file-pdf-search-count").label(),
                Some(PDF_SEARCH_NO_MATCH_NOTE)
            );
            assert!(w.find("column-file-pdf-pages").visible());
            let cell = table.read(cx).columns.files[&ids()].clone();
            cell.update(cx, |cell, cx| {
                cell.pdf_search
                    .update(cx, |input, cx| input.set_value("Page", w, cx));
                cell.refresh_pdf_search(w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let count = "column-file-pdf-search-count";
            let page_number = "column-file-pdf-page-number";
            let active = "column-file-pdf-active-match";
            let next = "column-file-pdf-search-next";
            let previous = "column-file-pdf-search-previous";
            w.render_frame(cx);
            assert_eq!(w.find(count).label(), Some("1 of 3"));
            assert_eq!(w.find(page_number).label(), Some("1 / 2"));
            assert!(w.find(active).visible());
            let first = w.find(active).bounds();
            w.click(next, cx);
            w.render_frame(cx);
            assert_eq!(w.find(count).label(), Some("2 of 3"));
            assert_eq!(w.find(page_number).label(), Some("1 / 2"));
            assert!(w.find(active).visible());
            assert!(w.find(active).bounds().left() > first.left());

            w.click(next, cx);
            assert_eq!(w.find(count).label(), Some("3 of 3"));
            assert_eq!(w.find(page_number).label(), Some("2 / 2"));
            w.click(next, cx);
            assert_eq!(w.find(count).label(), Some("1 of 3"));
            assert_eq!(w.find(page_number).label(), Some("1 / 2"));
            w.click(previous, cx);
            assert_eq!(w.find(count).label(), Some("3 of 3"));
            w.click(previous, cx);
            assert_eq!(w.find(count).label(), Some("2 of 3"));
            w.click(previous, cx);
            assert_eq!(w.find(count).label(), Some("1 of 3"));

            let cell = table.read(cx).columns.files[&ids()].clone();
            let position = {
                let cell = cell.read(cx);
                let text = &cell.pdf_text.as_ref().unwrap()[0];
                let match_span = &cell.active_pdf_match().unwrap().bytes;
                let raster = w.find("column-file-preview-pdf-page").bounds();
                let word: Vec<_> = text
                    .glyphs
                    .iter()
                    .filter(|glyph| {
                        glyph.bytes.end > match_span.start && glyph.bytes.start < match_span.end
                    })
                    .collect();
                let start = pdf_glyph_bounds(word.first().unwrap().rect, raster, 0).center();
                let end = pdf_glyph_bounds(word.last().unwrap().rect, raster, 0).center();
                let digit = text
                    .glyphs
                    .iter()
                    .find(|glyph| {
                        glyph.bytes.start >= match_span.end
                            && &text.text[glyph.bytes.clone()] == "1"
                    })
                    .unwrap();
                assert!(end.x > start.x);
                (start, end, pdf_glyph_bounds(digit.rect, raster, 0).center())
            };
            w.drag(position.0, position.1, cx);
            w.press("secondary-c", cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|clip| clip.text())
                    .as_deref(),
                Some("Page")
            );

            w.dispatch_event(
                gpui_kit::PlatformInput::LongPress(LongPressEvent {
                    phase: TouchPhase::Started,
                    start_position: position.0,
                    position: position.0,
                }),
                cx,
            );
            w.dispatch_event(
                gpui_kit::PlatformInput::LongPress(LongPressEvent {
                    phase: TouchPhase::Moved,
                    start_position: position.0,
                    position: position.2,
                }),
                cx,
            );
            w.dispatch_event(
                gpui_kit::PlatformInput::LongPress(LongPressEvent {
                    phase: TouchPhase::Ended,
                    start_position: position.0,
                    position: position.2,
                }),
                cx,
            );
            w.render_frame(cx);
            assert_ne!(
                w.find("column-file-pdf-copy-selection").disabled(),
                Some(true)
            );
            w.click("column-file-pdf-copy-selection", cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|clip| clip.text())
                    .as_deref(),
                Some("Page 1")
            );

            w.click("column-file-pdf-zoom-reset", cx);
            let natural_height = w.find(active).bounds().size.height;
            w.click("column-file-pdf-zoom-in", cx);
            assert!(w.find(active).bounds().size.height > natural_height);
            w.click("column-file-pdf-rotate", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let cell = table.read(cx).columns.files[&ids()].read(cx);
            let active = cell.active_pdf_match().unwrap();
            let first = &cell.pdf_text.as_ref().unwrap()[active.page].glyphs[0];
            let raster = w.find("column-file-preview-pdf-page").bounds();
            let expected = pdf_glyph_bounds(first.rect, raster, 90);
            let shown = w.find("column-file-pdf-active-match").bounds();
            assert!((shown.left() - expected.left()).abs() <= px(1.));
            assert!((shown.top() - expected.top()).abs() <= px(1.));
        })
        .unwrap();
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
                    original: None,
                    file,
                    state: PreviewState::Image(PreviewImage::Encoded(image.clone())),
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

    /// A real 2 s mono 22.05 kHz PCM WAV: 440 Hz for a second, then 660 Hz.
    const AUDIO_SAMPLE: &[u8] = include_bytes!("../../tests/fixtures/audio-sample.wav");

    #[test]
    fn files_audio_is_a_read_preview_within_the_shared_size_limit() {
        assert_eq!(
            preview_plan("audio/wav", "sound.wav", 100),
            LoadPlan::Read(PreviewKind::Audio)
        );
        assert_eq!(
            preview_plan("application/octet-stream", "sound.wav", 100),
            LoadPlan::Read(PreviewKind::Audio)
        );
        assert_eq!(
            preview_plan("audio/mpeg", "sound.mp3", MAX_PREVIEW_BYTES + 1),
            LoadPlan::Note(TOO_LARGE_NOTE)
        );
    }

    #[test]
    fn files_audio_fixture_decodes_to_two_seconds_of_pcm() {
        let (info, buffer) =
            craft_audio::decode(AUDIO_SAMPLE, Some("wav")).expect("the fixture decodes");
        assert_eq!(info.sample_rate, 22_050);
        assert_eq!(info.channels, 1);
        let samples = buffer.interleaved();
        let clip = AudioClip::new(info.sample_rate, info.channels, samples.clone())
            .expect("an interleaved clip");
        assert!((clip.duration_secs() - 2.).abs() < 1e-6);
        assert!(samples.iter().any(|sample| *sample != 0.));
    }

    #[test]
    fn files_audio_rejects_bytes_that_are_not_audio() {
        assert!(craft_audio::decode(PNG_1X1, Some("wav")).is_err());
        assert!(craft_audio::decode(PDF_RED_PAGE, Some("wav")).is_err());
    }

    /// A real 2 s 320x180 H.264 Constrained Baseline 4:2:0 MP4 with AAC audio.
    const VIDEO_SAMPLE: &[u8] = include_bytes!("../../tests/fixtures/video-sample.mp4");

    #[test]
    fn files_video_is_a_read_preview_within_the_shared_size_limit() {
        assert_eq!(
            preview_plan("video/mp4", "clip.mp4", 100),
            LoadPlan::Read(PreviewKind::Video)
        );
        assert_eq!(
            preview_plan("application/octet-stream", "clip.mp4", 100),
            LoadPlan::Read(PreviewKind::Video)
        );
        assert_eq!(
            preview_plan("video/mp4", "clip.mp4", MAX_PREVIEW_BYTES + 1),
            LoadPlan::Note(TOO_LARGE_NOTE)
        );
    }

    #[test]
    fn files_video_fixture_demuxes_decodes_every_frame_and_its_soundtrack() {
        let clip = VideoClip::open(VIDEO_SAMPLE.to_vec(), "video-sample.mp4")
            .expect("the fixture demuxes");
        assert_eq!((clip.width(), clip.height()), (320, 180));
        assert!((clip.duration_secs() - 2.).abs() < 0.05);
        assert_eq!(clip.sample_count(), 48);

        let audio = clip.audio_clip().expect("the fixture has an AAC track");
        assert_eq!(audio.channels(), 1);
        assert!((audio.duration_secs() - 2.).abs() < 0.1);

        let mut reader = VideoReader::new(clip, 0.).expect("a reader");
        let mut frames = 0;
        let mut first = None;
        while let Some(frame) = reader.next_frame() {
            let frame = frame.expect("each frame decodes");
            assert_eq!((frame.width, frame.height), (320, 180));
            assert_eq!(
                frame.image.as_bytes(0).expect("one frame").len(),
                320 * 180 * 4
            );
            first.get_or_insert(frame.pts_secs);
            frames += 1;
        }
        assert_eq!(frames, 48);
        assert!(first.unwrap() < 0.05);
    }

    #[test]
    fn files_video_seek_starts_at_the_requested_time() {
        let clip = VideoClip::open(VIDEO_SAMPLE.to_vec(), "video-sample.mp4")
            .expect("the fixture demuxes");
        let mut reader = VideoReader::new(clip, 1.).expect("a reader");
        let frame = reader
            .next_frame()
            .expect("a frame after the seek")
            .expect("it decodes");
        assert!((frame.pts_secs - 1.).abs() < 0.05);
    }

    #[test]
    fn files_video_rejects_bytes_that_are_not_an_mp4() {
        assert!(VideoClip::open(PNG_1X1.to_vec(), "clip.mp4").is_err());
        assert!(VideoClip::open(VIDEO_SAMPLE.to_vec(), "clip.webm").is_err());
    }

    const WORD_SAMPLE: &[u8] = include_bytes!("../../tests/fixtures/word-sample.docx");
    const SHEET_SAMPLE: &[u8] = include_bytes!("../../tests/fixtures/sheet-sample.xlsx");
    const ARCHIVE_SAMPLE: &[u8] = include_bytes!("../../tests/fixtures/archive-sample.zip");

    #[test]
    fn files_office_and_archive_types_are_read_previews() {
        assert_eq!(
            preview_kind(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                "report.docx"
            ),
            PreviewKind::Word
        );
        assert_eq!(
            preview_plan("application/octet-stream", "report.docx", 100),
            LoadPlan::Read(PreviewKind::Word)
        );
        assert_eq!(
            preview_plan(
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                "prices.xlsx",
                100
            ),
            LoadPlan::Read(PreviewKind::Sheet)
        );
        assert_eq!(
            preview_plan("application/zip", "bundle.zip", 100),
            LoadPlan::Read(PreviewKind::Archive)
        );
        assert_eq!(
            preview_plan("application/zip", "bundle.zip", MAX_PREVIEW_BYTES + 1),
            LoadPlan::Note(TOO_LARGE_NOTE)
        );
    }

    #[test]
    fn files_word_fixture_reads_its_paragraphs_without_running_anything() {
        let lines = document_lines(WORD_SAMPLE).expect("the fixture reads");
        assert_eq!(lines, ["Hello WordCraft", "Second paragraph"]);
        assert!(document_lines(PNG_1X1).is_none());
    }

    #[test]
    fn files_sheet_fixture_reads_the_first_sheet_rows() {
        let lines = sheet_lines(SHEET_SAMPLE).expect("the fixture reads");
        assert_eq!(lines[0], "Sheet: Prices");
        assert!(lines.iter().any(|line| line.contains("Tea")));
        assert!(lines.iter().any(|line| line.contains("2.5")));
        assert!(lines.iter().any(|line| line.contains("Coffee")));
        assert!(sheet_lines(PNG_1X1).is_none());
    }

    #[test]
    fn files_archive_fixture_lists_stored_entries_without_extracting() {
        let archive = archive_preview(ARCHIVE_SAMPLE).expect("the fixture lists");
        assert_eq!(archive.total, 2);
        assert_eq!(archive.entries.len(), 2);
        assert_eq!(archive.entries[0].name, "readme.txt");
        assert!(!archive.entries[0].directory);
        assert!(
            archive
                .entries
                .iter()
                .any(|entry| entry.name == "folder/data.bin")
        );
        assert!(archive_preview(PNG_1X1).is_none());
    }

    struct TestOut(std::rc::Rc<std::cell::Cell<bool>>);

    impl crate::media::AudioOut for TestOut {
        fn open(
            &self,
            clip: AudioClip,
            start_frame: u64,
        ) -> Result<Box<dyn crate::media::AudioPlayback>, String> {
            self.0.set(true);
            let _ = clip;
            Ok(Box::new(TestPlayback(start_frame)))
        }
    }

    struct TestPlayback(u64);

    impl crate::media::AudioPlayback for TestPlayback {
        fn set_paused(&mut self, _: bool) {}
        fn set_volume(&mut self, _: f32) {}
        fn seek(&mut self, frame: u64) {
            self.0 = frame;
        }
        fn position_frames(&self) -> u64 {
            self.0
        }
        fn is_finished(&self) -> bool {
            false
        }
    }

    #[gpui_kit::test]
    fn files_video_preview_plays_from_the_play_command(cx: &mut TestAppContext) {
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
            let clip = VideoClip::open(VIDEO_SAMPLE.to_vec(), "video-sample.mp4")
                .expect("the fixture demuxes");
            let first = VideoReader::new(clip.clone(), 0.)
                .expect("a reader")
                .next_frame()
                .expect("a frame")
                .expect("it decodes");
            cell.update(cx, |cell, cx| {
                let page = page_of("video-sample.mp4", VIDEO_SAMPLE.len() as u64, "video/mp4");
                let file = page.files[0].clone();
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Video(Arc::new(VideoSession::new(
                        clip,
                        None,
                        Some(first),
                    ))),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            assert!(w.find("column-file-preview-video").visible());
            assert!(w.find("column-file-video-frame").visible());
            assert_eq!(
                w.find("column-file-video-time").label(),
                Some("0:00 / 0:02")
            );
            // The controls follow the reference player's left-to-right order:
            // play, elapsed time, seek, mute, volume.
            let play = w.find("column-file-video-play").bounds().left();
            let time = w.find("column-file-video-time").bounds().left();
            let seek = w.find("column-file-video-seek").bounds().left();
            let mute = w.find("column-file-video-mute").bounds().left();
            let volume = w.find("column-file-video-volume").bounds().left();
            assert!(play < time && time < seek && seek < mute && mute < volume);
            // A clip with no audio track cannot be muted or have its volume changed.
            assert_eq!(w.find("column-file-video-mute").disabled(), Some(true));
            w.click("column-file-video-play", cx);
            w.render_frame(cx);
            assert!(cell.read(cx).video_session().unwrap().is_playing());
            w.click("column-file-video-play", cx);
            w.render_frame(cx);
            assert!(!cell.read(cx).video_session().unwrap().is_playing());
        })
        .unwrap();
        cx.run_until_parked();
        let paused_frame = cx
            .update_window(window, |_, w, cx| {
                let cell = table.read(cx).columns.files[&ids()].clone();
                let paused = cell
                    .read(cx)
                    .video_session()
                    .unwrap()
                    .frame()
                    .expect("a paused frame");
                cell.update(cx, |cell, cx| cell.seek_video(0.5, w, cx));
                w.render_frame(cx);
                paused
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            let video = cell.read(cx).video_session().unwrap();
            let frame = video.frame().expect("the seeked frame");
            // A scrub while paused decodes and paints the frame at the new
            // playhead instead of leaving the old picture on screen.
            assert!(!Arc::ptr_eq(&paused_frame, &frame));
            assert!(video.position_secs() > 0.5);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_video_fullscreen_expands_and_escape_restores_the_preview(cx: &mut TestAppContext) {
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
            let clip = VideoClip::open(VIDEO_SAMPLE.to_vec(), "video-sample.mp4")
                .expect("the fixture demuxes");
            let first = VideoReader::new(clip.clone(), 0.)
                .expect("a reader")
                .next_frame()
                .expect("a frame")
                .expect("it decodes");
            cell.update(cx, |cell, cx| {
                let page = page_of("video-sample.mp4", VIDEO_SAMPLE.len() as u64, "video/mp4");
                let file = page.files[0].clone();
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Video(Arc::new(VideoSession::new(
                        clip,
                        None,
                        Some(first),
                    ))),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cx.notify();
            });
            w.render_frame(cx);
            w.click("column-file-video-fullscreen", cx);
            w.render_frame(cx);
            assert!(cell.read(cx).video_fullscreen);
            assert!(w.find("column-file-video-fullscreen-surface").visible());
            w.press("escape", cx);
            w.render_frame(cx);
            assert!(!cell.read(cx).video_fullscreen);
            assert!(w.find("column-file-preview-video").visible());
            assert!(w.try_find("column-file-video-fullscreen-surface").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_video_picture_in_picture_floats_over_the_files_manager(cx: &mut TestAppContext) {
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
            let clip = VideoClip::open(VIDEO_SAMPLE.to_vec(), "video-sample.mp4")
                .expect("the fixture demuxes");
            let first = VideoReader::new(clip.clone(), 0.)
                .expect("a reader")
                .next_frame()
                .expect("a frame")
                .expect("it decodes");
            cell.update(cx, |cell, cx| {
                let page = page_of("video-sample.mp4", VIDEO_SAMPLE.len() as u64, "video/mp4");
                let file = page.files[0].clone();
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Video(Arc::new(VideoSession::new(
                        clip,
                        None,
                        Some(first),
                    ))),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cx.notify();
            });
            w.render_frame(cx);
            w.click("column-file-video-pip", cx);
            w.render_frame(cx);
            assert!(cell.read(cx).pip.is_some());
            assert!(w.find("column-file-pip").visible());
            // Back to files leaves the floating panel and the manager usable.
            w.click("column-files-back", cx);
            w.render_frame(cx);
            assert!(cell.read(cx).pip.is_some());
            assert!(w.find("column-file-pip").visible());
            assert!(w.find("column-files-total").visible());
            w.click("column-file-pip-close", cx);
            w.render_frame(cx);
            assert!(cell.read(cx).pip.is_none());
            assert!(w.try_find("column-file-pip").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_video_failure_shows_the_reference_note_and_disables_the_controls(
        cx: &mut TestAppContext,
    ) {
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
            let clip = VideoClip::open(VIDEO_SAMPLE.to_vec(), "video-sample.mp4")
                .expect("the fixture demuxes");
            cell.update(cx, |cell, cx| {
                let page = page_of("video-sample.mp4", VIDEO_SAMPLE.len() as u64, "video/mp4");
                let file = page.files[0].clone();
                let video = VideoSession::new(clip, None, None);
                // The decoder's own text stays out of the UI; the reference
                // always shows its fixed browser note.
                video.fail("h264: malformed slice".into());
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Video(Arc::new(video)),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            assert_eq!(
                w.find("column-file-video-note").label(),
                Some(VIDEO_FAILED_NOTE)
            );
            assert_eq!(
                w.find("column-file-video-fallback").label(),
                Some(VIDEO_FALLBACK_NOTE)
            );
            assert_eq!(w.find("column-file-video-play").disabled(), Some(true));
            assert_eq!(w.find("column-file-video-mute").disabled(), Some(true));
            let cell = cell.read(cx);
            assert_eq!(
                w.find(("slider", cell.audio_position.entity_id()))
                    .disabled(),
                Some(true)
            );
            assert_eq!(
                w.find(("slider", cell.audio_volume.entity_id())).disabled(),
                Some(true)
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_archive_and_document_previews_expose_their_structure(cx: &mut TestAppContext) {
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
                let page = page_of("bundle.zip", ARCHIVE_SAMPLE.len() as u64, "application/zip");
                let file = page.files[0].clone();
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Archive(Arc::new(
                        archive_preview(ARCHIVE_SAMPLE).expect("the fixture lists"),
                    )),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            assert!(w.find("column-file-preview-archive").visible());
            assert_eq!(w.find("column-file-archive-list").role(), Some(Role::List));
            assert_eq!(
                w.find("column-file-archive-entry-0").role(),
                Some(Role::ListItem)
            );
            assert_eq!(
                w.find("column-file-archive-entry-0").label(),
                Some("readme.txt · 23 B")
            );
            cell.update(cx, |cell, cx| {
                let page = page_of(
                    "report.docx",
                    WORD_SAMPLE.len() as u64,
                    "application/octet-stream",
                );
                let file = page.files[0].clone();
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Document(Arc::new(
                        document_lines(WORD_SAMPLE).expect("the fixture reads"),
                    )),
                });
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.find("column-file-preview-document").visible());
            assert_eq!(
                w.find("column-file-preview-document").role(),
                Some(Role::Group)
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn files_audio_preview_plays_only_from_the_play_command(cx: &mut TestAppContext) {
        let (window, table) = super::super::columns::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let opened = std::rc::Rc::new(std::cell::Cell::new(false));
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
                let page = page_of("sound.wav", AUDIO_SAMPLE.len() as u64, "audio/wav");
                let file = page.files[0].clone();
                let clip = AudioClip::new(1_000, 1, vec![0.; 2_000]).expect("clip");
                cell.page = Some(page);
                cell.preview = Some(Preview {
                    original: None,
                    file,
                    state: PreviewState::Audio(Arc::new(AudioSession::new(
                        clip,
                        std::rc::Rc::new(TestOut(opened.clone())),
                    ))),
                });
                cell.loading = false;
                cell.error = None;
                cell.work = Work::Idle;
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let cell = table.read(cx).columns.files[&ids()].clone();
            w.render_frame(cx);
            assert!(w.find("column-file-preview-audio").visible());
            assert_eq!(
                w.find("column-file-audio-time").label(),
                Some("0:00 / 0:02")
            );
            assert!(!opened.get(), "opening the preview does not start audio");
            w.click("column-file-audio-play", cx);
            w.render_frame(cx);
            assert!(opened.get(), "Play opens the output device");
            assert!(cell.read(cx).audio_session().unwrap().is_playing());
            w.click("column-file-audio-play", cx);
            w.render_frame(cx);
            assert!(!cell.read(cx).audio_session().unwrap().is_playing());
            w.click("column-file-audio-mute", cx);
            w.render_frame(cx);
            assert!(cell.read(cx).audio_session().unwrap().muted());
        })
        .unwrap();
    }
}

impl Render for FilesCell {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.native_preview_open() {
            self.ensure_text_copy_events(w, cx);
            return self.native_preview_overlay(w, cx);
        }
        let label = format!("{} for {}: {} files", self.title, self.name, self.count);
        let column = self.column.map_or_else(
            || format!("item-{}", self.item),
            |column| column.to_string(),
        );
        let group = SharedString::from(format!("files-cell-hover-{}-{}", column, self.item));
        let glyph = div()
            .id(key(format!("files-cell-glyph-{}-{}", column, self.item)))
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
        let button = Button::new(key(format!("files-cell-{}-{}", column, self.item)))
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
            .id(key(format!("files-cell-scope-{}-{}", column, self.item)))
            .group(group)
            .w_full()
            .h_full()
            .child(button)
            .into_any_element()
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
        self.sync_files_cells(read, w, cx);
    }

    pub(super) fn sync_files_cells(
        &mut self,
        read: &ColumnTable,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for accepted in &read.cells {
            if !matches!(accepted.value.kind(), ColumnKind::Files) {
                continue;
            }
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
                cell.update(cx, |cell, cx| {
                    cell.configure(
                        self.presentation,
                        self.read.is_editable(),
                        self.cell_controls_blocked(),
                        cx,
                    );
                });
                self.columns.subscriptions.push(cx.subscribe_in(
                    &cell,
                    w,
                    move |table, _, event: &FilesEvent, w, cx| {
                        match event {
                            FilesEvent::Changed => {
                                table.refresh_imported_item(id.1, w, cx);
                            }
                            FilesEvent::AccessLost(error) => cx.emit(AccessLost(*error)),
                            FilesEvent::RemoveFailed(_) => cx.notify(),
                            FilesEvent::PreviewClosed => {
                                table.focus.focus(w, cx);
                                cx.notify();
                            }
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

#[derive(Clone, Copy)]
enum ManagerRow {
    File(usize),
    Empty,
    Footer,
}

impl ManagerRow {
    fn code(self) -> u64 {
        match self {
            ManagerRow::File(index) => index as u64,
            ManagerRow::Empty => u64::MAX - 1,
            ManagerRow::Footer => u64::MAX,
        }
    }

    fn fallback(self) -> f32 {
        match self {
            ManagerRow::File(_) => 64.,
            ManagerRow::Empty => 40.,
            ManagerRow::Footer => 300.,
        }
    }
}
