//! The one item conversation surface, with explicit desktop and phone presentation.
use super::{Session, UPDATES_EMPTY_BODY, UPDATES_EMPTY_TITLE};
use boardcraft_client::{
    ChangePost, ConversationPage, ConversationPost, DirectoryUser, EditError, FileEntry,
    LinkedUpdate, MAX_POST_ATTACHMENTS, MAXIMUM_FILE_BYTES, POST_ATTACHMENTS_LIMIT,
    POST_BODY_LIMIT, POST_PAGE_SIZE, PostAction, PostAttachment, PostMentionTarget, SavePost,
    SchedulePostInput, ScheduledPost, ScheduledPostState,
};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Subscription, Task, TestSupportExt, Window,
    base::{Disableable, ElementExt, Selectable},
    canvas,
    component::{
        ActiveTheme, Colorize, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        date_picker::{DatePicker, DatePickerState, DateTime},
        input::{
            InlineToken, Input, InputContent, InputEditsEvent, InputEvent, InputState,
            TextDecoration, Textarea, TextareaState,
        },
        menu::{DropdownMenu, PopupMenuItem},
        spinner::Spinner,
        text::{TextView, TextViewStyle},
        time_field::{HourCycle, TimePrecision},
    },
    div, point,
    prelude::FluentBuilder,
    px,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
use uuid::Uuid;

struct Upload {
    percent: Arc<AtomicUsize>,
    collapsed: bool,
    _watch: Task<()>,
}

pub(super) mod composer;
mod display;
mod editor;
mod reactions;
mod seen;
mod structured;
use composer::{Mark, MarkKind, Mention};

pub(super) fn post_text_style(native: bool, cx: &gpui_kit::App) -> TextViewStyle {
    let style = TextViewStyle::default()
        .table_head(gpui_kit::StyleRefinement::default().text_color(cx.theme().foreground));
    if native {
        style
            .paragraph_gap(gpui_kit::rems(0.5))
            .heading_font_size(|level, _| {
                px(match level {
                    1 => 22.,
                    2 => 19.,
                    _ => 17.,
                })
            })
            .code_block(
                gpui_kit::StyleRefinement::default()
                    .font_family("Open Sans")
                    .text_size(px(16.))
                    .bg(cx.theme().muted)
                    .rounded(px(8.))
                    .px(px(10.))
                    .py(px(8.)),
            )
    } else {
        style
    }
}

pub(crate) fn search_post_body(
    post: &ConversationPost,
    touch: bool,
    cx: &gpui_kit::App,
) -> AnyElement {
    let source = post.html.as_deref().unwrap_or(&post.body);
    let text = display::without_attachment_links(source, &post.files);
    if post.html.is_none() && post.body_format == "markdown" {
        return div().whitespace_normal().child(text).into_any_element();
    }
    TextView::html(
        SharedString::from(format!("search-post-body-{}", post.id)),
        structured::Document::native_display(&text),
    )
    .style(post_text_style(touch, cx))
    .selectable(true)
    .into_any_element()
}

#[test]
fn search_preview_keeps_formatting_without_repeating_the_attachment_button() {
    let file = FileEntry::new(
        Uuid::from_u128(17),
        "cobalt.txt".into(),
        12,
        "text/plain".into(),
        Uuid::from_u128(1),
        String::new(),
        Some(Uuid::from_u128(2)),
        false,
    );
    let html = format!(
        r##"<p>Review &amp; <strong>reply</strong></p><p><a data-reference-attachment="{}" href="#">cobalt.txt</a></p>"##,
        file.id
    );
    let clean = display::without_attachment_links(&html, &[file]);
    assert!(!clean.contains("cobalt.txt"));
    let body = structured::Document::native_display(&clean);
    assert!(body.contains("<strong>reply</strong>"));
    let text = composer::from_html(&body).0;
    assert_eq!(text.trim(), "Review & reply");
}

pub(super) fn scheduled_plain_text(html: &str) -> String {
    structured::Document::native_display(html)
}

fn civil_date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

pub(super) fn schedule_picker<T: 'static>(
    session: &Session,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<DatePickerState> {
    use crate::session::DateFieldOrder;
    let format = match session.date_field_order() {
        DateFieldOrder::MonthDayYear => "%m/%d/%Y %H:%M",
        DateFieldOrder::DayMonthYear => "%d/%m/%Y %H:%M",
        DateFieldOrder::YearMonthDay => "%Y-%m-%d %H:%M",
    };
    let state = cx.new(|cx| {
        DatePickerState::new(window, cx)
            .date_format(format)
            .time_precision(TimePrecision::Minute)
            .hour_cycle(HourCycle::H23)
    });
    cx.observe(&state, |_, _, cx| cx.notify()).detach();
    state
}

fn schedule_timestamp(millis: i64) -> String {
    let minutes = millis.div_euclid(60_000);
    let (year, month, day) = civil_date(minutes.div_euclid(1440));
    let hour = minutes.rem_euclid(1440) / 60;
    let minute = minutes.rem_euclid(60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:00")
}

pub(super) fn set_schedule_picker(
    session: &Session,
    picker: &Entity<DatePickerState>,
    raw: &str,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    let local = crate::inbox::instant_millis(raw).and_then(|instant| {
        let offset = i64::from(session.utc_offset_minutes_at(instant).unwrap_or(0));
        schedule_timestamp(instant + offset * 60_000).parse().ok()
    });
    picker.update(cx, |state, cx| {
        state.set_date_time(DateTime::Single(local), window, cx)
    });
}

fn scheduled_utc(session: &Session, wall: i64) -> String {
    let offset = |instant| i64::from(session.utc_offset_minutes_at(instant).unwrap_or(0)) * 60_000;
    let before = offset(wall - 86_400_000);
    let after = offset(wall + 86_400_000);
    // datetime-local picks the earlier occurrence of a repeated time and
    // moves a skipped wall clock forward by the daylight saving gap.
    let instant = [before, after]
        .into_iter()
        .filter(|&candidate| offset(wall - candidate) == candidate)
        .map(|candidate| wall - candidate)
        .min()
        .unwrap_or(wall - before);
    schedule_timestamp(instant) + "Z"
}

pub(super) fn schedule_value(
    session: &Session,
    picker: &Entity<DatePickerState>,
    cx: &gpui_kit::App,
) -> Option<String> {
    let local = picker
        .read(cx)
        .date_time()
        .start()?
        .strftime("%Y-%m-%dT%H:%M:00Z")
        .to_string();
    Some(scheduled_utc(
        session,
        crate::inbox::instant_millis(&local)?,
    ))
}

/// Tomorrow or next Monday at 09:00 in the device's local zone, as UTC RFC3339.
fn scheduled_preset(session: &Session, monday: bool) -> String {
    let now = crate::inbox::now_millis();
    let offset = i64::from(session.utc_offset_minutes_at(now).unwrap_or(0));
    let local_minutes = now.div_euclid(60_000) + offset;
    let day = local_minutes.div_euclid(1440);
    let weekday = (day + 4).rem_euclid(7);
    let add = if monday {
        let days = (8 - weekday).rem_euclid(7);
        if days == 0 { 7 } else { days }
    } else {
        1
    };
    scheduled_utc(session, ((day + add) * 1440 + 9 * 60) * 60_000)
}

fn display_scheduled_time(session: &Session, raw: &str) -> String {
    let Some(instant) = crate::inbox::instant_millis(raw) else {
        return raw.to_owned();
    };
    let offset = i64::from(session.utc_offset_minutes_at(instant).unwrap_or(0));
    let local_minutes = instant.div_euclid(60_000) + offset;
    let day = local_minutes.div_euclid(1440);
    let (year, month, date) = civil_date(day);
    let clock = format!(
        "{:02}:{:02}",
        local_minutes.rem_euclid(1440) / 60,
        local_minutes.rem_euclid(60)
    );
    crate::item_value::local_timestamp_caption(
        &format!("{year:04}-{month:02}-{date:02}"),
        &clock,
        &session.user_presentation(),
        false,
    )
    .unwrap_or_else(|| raw.to_owned())
}

/// One table composition for editable and accepted rich update content.
fn table_surface(
    layout: &structured::TableLayout<'_>,
    children: Vec<AnyElement>,
    cx: &gpui_kit::App,
) -> AnyElement {
    let fixed = layout.fixed_tracks();
    let mut table = div()
        .grid()
        .min_w_0()
        .grid_cols(
            fixed
                .as_ref()
                .map_or(layout.columns.max(1), |(_, tracks, _)| *tracks),
        )
        .grid_rows_max_content(layout.rows.max(1))
        .items_stretch()
        .border_t_1()
        .border_l_1()
        .border_color(cx.theme().border);
    table = if let Some((_, _, width)) = &fixed {
        table.w(px(*width))
    } else {
        table.w_full()
    };
    for (cell, content) in layout.cells.iter().zip(children) {
        let (column, end) = fixed.as_ref().map_or(
            (cell.column, cell.column + cell.colspan),
            |(boundaries, _, _)| {
                (
                    boundaries[cell.column as usize],
                    boundaries[(cell.column + cell.colspan) as usize],
                )
            },
        );
        let header = matches!(cell.node, structured::Node::Container { tag, .. } if tag == "th");
        table = table.child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .col_start(column as i16 + 1)
                .col_end(end as i16 + 1)
                .row_start(cell.row as i16 + 1)
                .row_end((cell.row + cell.rowspan) as i16 + 1)
                .min_h(px(34.))
                .p(px(6.))
                .border_r_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .when(header, |cell| {
                    cell.font_weight(FontWeight::BOLD).bg(cx.theme().muted)
                })
                .child(content),
        );
    }
    table.into_any_element()
}

fn editable_post_source(post: &ConversationPost) -> String {
    if post.body_format == "editor" {
        post.body.clone()
    } else {
        composer::accepted_editor_html(&post.html.clone().unwrap_or_else(|| {
            if post.body_format == "html" {
                post.body.clone()
            } else {
                composer::literal_document(&post.body)
            }
        }))
    }
}

fn first_document_block(node: &structured::Node) -> Option<Uuid> {
    match node {
        structured::Node::Text { id, .. } => Some(*id),
        structured::Node::Container { children, .. } => {
            children.iter().find_map(first_document_block)
        }
        _ => None,
    }
}

/// Paint the actual attachment glyph through GPUI on every host. The Android
/// SVG adapter cannot currently paint the shared asset in these controls.
fn paperclip(edge: f32) -> AnyElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let unit = bounds.size.width / 24.;
            let at = |x: f32, y: f32| bounds.origin + point(unit * x, unit * (y + 1.));
            let mut path = gpui_kit::PathBuilder::stroke(unit * 1.7);
            path.move_to(at(21.4, 11.1));
            path.line_to(at(12.2, 20.2));
            path.cubic_bezier_to(at(3.8, 20.2), at(9.9, 22.5), at(6.1, 22.5));
            path.cubic_bezier_to(at(3.8, 11.8), at(1.5, 17.9), at(1.5, 14.1));
            path.line_to(at(14.4, 1.2));
            path.cubic_bezier_to(at(20.1, 1.2), at(16., -0.4), at(18.5, -0.4));
            path.cubic_bezier_to(at(20.1, 6.9), at(21.7, 2.8), at(21.7, 5.3));
            path.line_to(at(9.5, 17.5));
            path.cubic_bezier_to(at(6.6, 17.5), at(8.7, 18.3), at(7.4, 18.3));
            path.cubic_bezier_to(at(6.6, 14.6), at(5.8, 16.7), at(5.8, 15.4));
            path.line_to(at(15.8, 5.4));
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(edge))
    .into_any_element()
}

fn quick_emoji_icon() -> AnyElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let unit = bounds.size.width / 18.;
            let at = |x, y| bounds.origin + point(unit * x, unit * y);
            let mut face = gpui_kit::PathBuilder::stroke(unit * 1.3);
            face.move_to(at(9., 2.));
            face.cubic_bezier_to(at(16., 9.), at(12.87, 2.), at(16., 5.13));
            face.cubic_bezier_to(at(9., 16.), at(16., 12.87), at(12.87, 16.));
            face.cubic_bezier_to(at(2., 9.), at(5.13, 16.), at(2., 12.87));
            face.cubic_bezier_to(at(9., 2.), at(2., 5.13), at(5.13, 2.));
            face.close();
            face.move_to(at(6.2, 6.2));
            face.line_to(at(6.2, 7.6));
            face.move_to(at(11.8, 6.2));
            face.line_to(at(11.8, 7.6));
            face.move_to(at(5.4, 10.1));
            face.cubic_bezier_to(at(12.6, 10.1), at(6.7, 13.7), at(11.3, 13.7));
            if let Ok(path) = face.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(18.))
    .into_any_element()
}

#[derive(Clone, Serialize, Deserialize)]
struct PendingAttachment {
    id: Uuid,
    name: String,
    size: u64,
    #[serde(skip)]
    selected: Option<crate::session::SelectedFile>,
}

pub(crate) enum UpdatesEvent {
    DocumentChanged,
    OpenFile(FileEntry),
    OpenPost(Uuid),
    PostAccepted,
    PostScheduled,
    OpenScheduled,
    CloseLinked,
}

impl EventEmitter<UpdatesEvent> for Updates {}

#[derive(Clone, Serialize, Deserialize)]
struct Draft {
    id: Uuid,
    parent_id: Option<Uuid>,
    body: String,
    editing: bool,
    revision: i64,
    #[serde(default)]
    rich: bool,
    #[serde(default)]
    marks: Vec<Mark>,
    #[serde(default)]
    mentions: Vec<Mention>,
    #[serde(default)]
    attachments: Vec<PendingAttachment>,
    #[serde(default)]
    accepted_source: Option<String>,
    #[serde(default)]
    accepted_format: Option<String>,
    #[serde(default)]
    document: Option<structured::Document>,
    #[serde(default)]
    scheduled_at: Option<String>,
}

impl Draft {
    fn blank(id: Uuid, parent_id: Option<Uuid>, revision: i64) -> Self {
        Self {
            id,
            parent_id,
            body: String::new(),
            editing: false,
            revision,
            rich: false,
            marks: Vec::new(),
            mentions: Vec::new(),
            attachments: Vec::new(),
            accepted_source: None,
            accepted_format: None,
            document: None,
            scheduled_at: None,
        }
    }

    fn content(&self) -> InputContent {
        let mut content = InputContent::new(self.body.clone());
        if !self.rich && self.document.is_none() {
            return content;
        }
        for mention in &self.mentions {
            if let Ok(next) = content.clone().with_token(
                mention.start..mention.end,
                InlineToken::new(mention.id.to_string(), mention.label.clone()),
            ) {
                content = next;
            }
        }
        content
    }

    fn source(&self) -> String {
        self.accepted_source.clone().unwrap_or_else(|| {
            if let Some(document) = &self.document {
                document.source(&self.body, &self.marks, &self.mentions)
            } else if self.rich {
                composer::html(&self.body, &self.marks, &self.mentions)
            } else {
                self.body.clone()
            }
        })
    }

    fn has_text(&self) -> bool {
        if self.document.is_some() {
            !composer::from_html(&self.source()).0.trim().is_empty()
        } else {
            !self.body.trim().is_empty()
        }
    }

    fn retained(&self) -> bool {
        !self.body.is_empty()
            || !self.attachments.is_empty()
            || self
                .document
                .as_ref()
                .is_some_and(|_| self.source() != "<p></p>")
    }

    fn ensure_document(&mut self) {
        if self.document.is_none() {
            let source = self
                .accepted_source
                .clone()
                .unwrap_or_else(|| composer::html(&self.body, &self.marks, &self.mentions));
            let document = structured::Document::new(&source);
            (self.body, self.marks, self.mentions) = document.active_content();
            self.document = Some(document);
            self.rich = true;
        }
    }

    fn select_block(&mut self, id: Uuid) {
        if let Some(document) = &mut self.document {
            document.commit(&self.body, &self.marks, &self.mentions);
            if document.select(id) {
                (self.body, self.marks, self.mentions) = document.active_content();
            }
        }
    }
}

#[derive(Default)]
struct DraftJournal {
    loaded: bool,
    stored: Option<String>,
    wanted: Option<String>,
    writing: bool,
    failed: bool,
}

#[derive(Clone)]
struct EditorSnapshot {
    draft: Draft,
    selection: std::ops::Range<usize>,
    active_marks: Vec<MarkKind>,
    document_selection: Option<(editor::Position, editor::Position)>,
}

#[derive(Default)]
struct EditorHistory {
    undo: Vec<EditorSnapshot>,
    redo: Vec<EditorSnapshot>,
    typing: Option<TypingRun>,
}

struct TypingRun {
    block: Option<Uuid>,
    caret: usize,
    deletion: bool,
    marks: Vec<MarkKind>,
    time: web_time::Instant,
}

struct DraftControl {
    generation: Uuid,
    input: Entity<TextareaState>,
    scope: FocusHandle,
    _change: Subscription,
    _edits: Subscription,
    color: Entity<ColorPickerState>,
    _color: Subscription,
    _focus: Subscription,
    _blur: Subscription,
    expanded: bool,
    formatting: bool,
    marks: Vec<MarkKind>,
    selection: Option<(editor::Position, editor::Position)>,
    composition: Option<editor::Composition>,
    committed_composition: Option<String>,
    commands: BTreeMap<&'static str, FocusHandle>,
}

#[derive(Clone)]
struct MediaResize {
    key: String,
    generation: Uuid,
    file: Uuid,
    start: gpui_kit::Pixels,
    width: u16,
    touch: bool,
}

struct PreparedCopy {
    key: String,
    generation: Uuid,
    source: String,
    selection: std::ops::Range<usize>,
    reversed: bool,
    payload: crate::session::ClipboardPaste,
}

struct NativeOrigin {
    key: String,
    generation: Uuid,
    expanded: bool,
    thread: Option<Uuid>,
    scroll: gpui_kit::Point<gpui_kit::Pixels>,
}

#[derive(Clone)]
struct ScheduledEdit {
    id: Uuid,
    revision: u32,
    key: String,
}

pub(crate) struct Updates {
    document_editable: Option<bool>,
    log_root: Option<Uuid>,
    log_path: String,
    log_clock: Option<crate::activity::ActivityClock>,
    log_expanded: bool,
    log_clipped: bool,
    dont_miss_root: Option<Uuid>,
    session: Session,
    board: Uuid,
    item: Uuid,
    actor: Option<Uuid>,
    desktop: bool,
    page: Option<ConversationPage>,
    loading: bool,
    writing: bool,
    error: Option<String>,
    request: Option<Task<()>>,
    reply_requests: BTreeMap<Uuid, Task<()>>,
    reply_epoch: u64,
    linked_post: Option<Uuid>,
    linked: Option<LinkedUpdate>,
    linked_only_ids: Vec<Uuid>,
    linked_request: Option<Task<()>>,
    linked_loading: bool,
    linked_error: Option<String>,
    linked_epoch: u64,
    linked_focus: FocusHandle,
    linked_reveal: bool,
    linked_reveal_force: bool,
    linked_automatic_reveal: bool,
    write: Option<Task<()>>,
    upload: Option<Upload>,
    thread: Option<Uuid>,
    editor: String,
    expanded: bool,
    input: Entity<TextareaState>,
    drafts: BTreeMap<String, Draft>,
    journal: Rc<RefCell<DraftJournal>>,
    controls: BTreeMap<String, DraftControl>,
    rich_paste_events: Option<Box<dyn std::any::Any>>,
    _drop_events: Option<Box<dyn std::any::Any>>,
    drop_targets: Rc<RefCell<BTreeMap<String, gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    rich_copy_events: Option<Box<dyn std::any::Any>>,
    prepared_copy: Option<PreparedCopy>,
    rich_origin: Option<NativeOrigin>,
    scroll: ScrollHandle,
    conflict: bool,
    focus: FocusHandle,
    item_title: String,
    board_title: String,
    people: Vec<DirectoryUser>,
    picking: bool,
    pick: Option<Task<()>>,
    show_formatting: bool,
    active_marks: Vec<MarkKind>,
    mention_query: Option<(usize, String)>,
    mention_index: usize,
    link: Entity<InputState>,
    schedule_time: Entity<DatePickerState>,
    schedule_menu: Option<String>,
    schedule_custom: Option<String>,
    scheduled_notice: bool,
    scheduled_edit: Option<ScheduledEdit>,
    reaction_picker: Option<Uuid>,
    reaction_people: Option<(Uuid, String)>,
    reaction_people_leave: Option<Task<()>>,
    reaction_hover: Option<Uuid>,
    reaction_leave: Option<Task<()>>,
    reaction_search: Entity<InputState>,
    reaction_category: Option<&'static str>,
    seen: BTreeMap<Uuid, seen::Receipt>,
    readers: Option<Uuid>,
    link_range: Option<std::ops::Range<usize>>,
    pending_write: bool,
    rich_mobile: bool,
    pending_rich: bool,
    rich_transition: Option<Task<()>>,
    histories: BTreeMap<String, EditorHistory>,
    editor_geometry: Option<Rc<editor::Geometry>>,
    reveal_caret: Cell<bool>,
    editor_drag_anchor: Option<editor::Position>,
    editor_selection: Option<(editor::Position, editor::Position)>,
    block_geometries: BTreeMap<Uuid, Rc<editor::Geometry>>,
    media_images: BTreeMap<Uuid, Option<(gpui_kit::ImageSource, f32)>>,
    media_tasks: BTreeMap<Uuid, Task<()>>,
    documents: BTreeMap<Uuid, crate::groups::files::InlineDocument>,
    media_resizing: Option<MediaResize>,
}

impl Updates {
    fn new_control(
        key: String,
        generation: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DraftControl {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8));
        let edit_key = key.clone();
        let edits = cx.subscribe_in(
            &input,
            window,
            move |view, _, event: &InputEditsEvent, _, cx| {
                if !view
                    .drafts
                    .get(&edit_key)
                    .is_some_and(|draft| draft.id == generation)
                {
                    return;
                }
                let composition = view
                    .controls
                    .get_mut(&edit_key)
                    .and_then(|control| control.composition.take());
                let committed = view
                    .controls
                    .get_mut(&edit_key)
                    .and_then(|control| control.committed_composition.take());
                let marks = if view.editor == edit_key {
                    view.active_marks.clone()
                } else {
                    view.controls
                        .get(&edit_key)
                        .map(|control| control.marks.clone())
                        .unwrap_or_default()
                };
                for (index, (edit, text)) in event.edits().iter().enumerate() {
                    let text = text.to_string();
                    if index == 0 && committed.as_deref() == Some(text.as_str()) {
                        continue;
                    }
                    let mut edit = *edit;
                    if index == 0 {
                        if let (Some(composition), Some(draft)) =
                            (&composition, view.drafts.get(&edit_key))
                        {
                            let (range, inserted) = editor::composition_edit(
                                &draft.body,
                                &text,
                                composition.original.clone(),
                            );
                            edit.start_byte = range.start;
                            edit.old_end_byte = range.end;
                            edit.new_end_byte = range.start + inserted;
                        }
                        if !composition
                            .as_ref()
                            .is_some_and(|composition| composition.remembered)
                        {
                            view.remember_edit(&edit_key, &edit, cx);
                        }
                    }
                    if let Some(draft) = view.drafts.get_mut(&edit_key) {
                        composer::adjust(
                            &mut draft.marks,
                            edit.start_byte..edit.old_end_byte,
                            edit.new_end_byte - edit.start_byte,
                        );
                        for kind in marks.iter().filter(|kind| kind.accepts_new_text()) {
                            if edit.new_end_byte > edit.start_byte {
                                draft.marks.push(Mark {
                                    start: edit.start_byte,
                                    end: edit.new_end_byte,
                                    kind: kind.clone(),
                                });
                            }
                        }
                        composer::compact(&mut draft.marks);
                        draft.body = text;
                        draft.accepted_source = None;
                        if draft.rich {
                            draft.accepted_format = None;
                        }
                    }
                }
            },
        );
        let color_key = key.clone();
        let focus_key = key.clone();
        let change = cx.subscribe_in(&input, window, move |view, input, event, _, cx| {
            if !matches!(event, InputEvent::Change)
                || !view
                    .drafts
                    .get(&key)
                    .is_some_and(|draft| draft.id == generation)
            {
                return;
            }
            if let Some(draft) = view.drafts.get_mut(&key) {
                // Immutable edit events own text in order. Reading the input
                // here can see a later queued keystroke and corrupt undo's
                // intermediate snapshots and inline mark ranges.
                draft.mentions = if !draft.rich {
                    composer::native_mentions(&draft.body, &draft.mentions)
                } else {
                    input
                        .read(cx)
                        .tokens()
                        .iter()
                        .map(|span| {
                            let range = span.range();
                            Mention {
                                start: range.start,
                                end: range.end,
                                id: span.token().id().to_string(),
                                label: span.token().text().to_string(),
                            }
                        })
                        .collect()
                };
            }
            if view.editor == key {
                view.update_mention_query(cx);
                view.decorate(cx);
            }
            view.persist(cx);
            cx.notify();
        });
        let color = cx.new(|cx| ColorPickerState::new(window, cx));
        let color_subscription =
            cx.subscribe_in(&color, window, move |view, _, event, window, cx| {
                if !view
                    .drafts
                    .get(&color_key)
                    .is_some_and(|draft| draft.id == generation)
                {
                    return;
                }
                if let ColorPickerEvent::Change(Some(color)) = event {
                    view.activate_composer(&color_key, window, cx);
                    view.format(MarkKind::Color(color.to_hex()), window, cx);
                }
            });
        let scope = cx.focus_handle().tab_stop(false);
        let actual_scope = scope.clone();
        let blur_key = focus_key.clone();
        let focused = cx.on_focus_in(&scope, window, move |view, window, cx| {
            if view
                .drafts
                .get(&focus_key)
                .is_some_and(|draft| draft.id == generation)
                && actual_scope.contains_focused(window, cx)
            {
                if view.editor != focus_key {
                    view.activate_control(&focus_key, window, cx);
                }
                if view.input_focused(window, cx) {
                    view.expanded = true;
                }
                cx.notify();
            }
        });
        let blurred = cx.on_focus_out(&scope, window, move |view, _, window, cx| {
            if view.editor == blur_key
                && view
                    .drafts
                    .get(&blur_key)
                    .is_some_and(|draft| draft.id == generation)
            {
                view.finish_composition(window, cx);
            }
            cx.notify();
        });
        DraftControl {
            generation,
            input,
            scope,
            _change: change,
            _edits: edits,
            color,
            _color: color_subscription,
            _focus: focused,
            _blur: blurred,
            expanded: false,
            formatting: false,
            marks: Vec::new(),
            selection: None,
            composition: None,
            committed_composition: None,
            commands: [
                "updates-submit",
                "updates-cancel",
                "updates-attach",
                "updates-formatting",
                "updates-mention",
                "updates-emoji",
                "updates-format-heading",
                "updates-format-bold",
                "updates-format-italic",
                "updates-format-underline",
                "updates-format-strike",
                "updates-format-size",
                "updates-format-ordered",
                "updates-format-bullet",
                "updates-format-table",
                "updates-format-link",
                "updates-format-alignment",
                "updates-format-line",
                "updates-format-direction",
                "updates-format-checklist",
                "updates-format-code",
            ]
            .into_iter()
            .map(|id| (id, cx.focus_handle().tab_stop(true)))
            .collect(),
        }
    }

    fn retain_control_state(&mut self) {
        if let Some(control) = self.controls.get_mut(&self.editor) {
            control.expanded = self.expanded;
            control.formatting = self.show_formatting;
            control.marks = self.active_marks.clone();
            control.selection = self.editor_selection;
        }
    }

    fn activate_control(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.prepared_copy = None;
        if self.editor != key {
            self.finish_composition(window, cx);
        }
        self.retain_control_state();
        let Some(draft) = self.drafts.get(key) else {
            return;
        };
        let generation = draft.id;
        let content = draft.content();
        if self
            .controls
            .get(key)
            .is_none_or(|control| control.generation != generation)
        {
            let control = Self::new_control(key.to_owned(), generation, window, cx);
            control
                .input
                .update(cx, |input, cx| input.set_value(content, window, cx));
            self.controls.insert(key.to_owned(), control);
        }
        let control = &self.controls[key];
        self.input = control.input.clone();
        self.expanded = control.expanded;
        self.show_formatting = control.formatting;
        self.active_marks = control.marks.clone();
        self.editor_selection = control.selection;
        self.editor = key.to_owned();
        self.editor_geometry = None;
        self.editor_drag_anchor = None;
        self.mention_query = None;
        self.link_range = None;
    }

    pub(crate) fn new(
        session: Session,
        board: Uuid,
        item: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        composer::register_fonts(cx);
        let mut drafts = BTreeMap::new();
        let draft = Draft::blank(Uuid::new_v4(), None, 0);
        let control = Self::new_control("new".into(), draft.id, window, cx);
        let input = control.input.clone();
        let mut controls = BTreeMap::new();
        controls.insert("new".into(), control);
        drafts.insert("new".into(), draft);
        let link = cx.new(|cx| InputState::new(window, cx).placeholder("https://"));
        let schedule_time = schedule_picker(&session, window, cx);
        let reaction_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search reactions"));
        cx.subscribe(&reaction_search, |_, _, _: &InputEvent, cx| {
            cx.notify();
        })
        .detach();
        let owner = cx.weak_entity();
        let drop_context = window.to_async(cx);
        let drop_targets = Rc::new(RefCell::new(BTreeMap::<
            String,
            gpui_kit::Bounds<gpui_kit::Pixels>,
        >::new()));
        let targets = drop_targets.clone();
        let _drop_events = session.subscribe_file_drop(Rc::new(move |x, y, files| {
            let Some(key) = targets.borrow().iter().find_map(|(key, bounds)| {
                bounds.contains(&point(px(x), px(y))).then(|| key.clone())
            }) else {
                return false;
            };
            let Some(files) = files else { return true };
            drop_context
                .clone()
                .update(|window, cx| {
                    owner
                        .update(cx, |view, cx| {
                            view.drop_attachments(
                                &key,
                                Box::pin(async move { Ok(Some(files)) }),
                                window,
                                cx,
                            );
                        })
                        .is_ok()
                })
                .unwrap_or(false)
        }));
        let owner = cx.weak_entity();
        let paste_context = window.to_async(cx);
        let rich_paste_events = session.subscribe_rich_paste(Rc::new(move |paste| {
            let mut context = paste_context.clone();
            context
                .update(|window, cx| {
                    owner
                        .update(cx, |view, cx| view.paste_content(paste, window, cx))
                        .unwrap_or(false)
                })
                .unwrap_or(false)
        }));
        let owner = cx.weak_entity();
        let copy_context = window.to_async(cx);
        let rich_copy_events = session.subscribe_rich_copy(Rc::new(move |cut| {
            let mut context = copy_context.clone();
            context
                .update(|window, cx| {
                    owner
                        .update(cx, |view, cx| view.copy_content(cut, window, cx))
                        .ok()
                        .flatten()
                })
                .ok()
                .flatten()
        }));

        Self {
            document_editable: None,
            session,
            board,
            item,
            actor: None,
            desktop: false,
            page: None,
            loading: false,
            writing: false,
            upload: None,
            error: None,
            request: None,
            reply_requests: BTreeMap::new(),
            reply_epoch: 0,
            linked_post: None,
            log_root: None,
            log_path: String::new(),
            log_clock: None,
            log_expanded: false,
            log_clipped: false,
            dont_miss_root: None,
            linked: None,
            linked_only_ids: Vec::new(),
            linked_request: None,
            linked_loading: false,
            linked_error: None,
            linked_epoch: 0,
            linked_focus: cx.focus_handle(),
            linked_reveal: false,
            linked_reveal_force: false,
            linked_automatic_reveal: false,
            write: None,
            thread: None,
            editor: "new".into(),
            expanded: false,
            input,
            drafts,
            journal: Rc::new(RefCell::new(DraftJournal::default())),
            controls,
            rich_paste_events,
            _drop_events,
            drop_targets,
            rich_copy_events,
            prepared_copy: None,
            rich_origin: None,
            scroll: ScrollHandle::new(),
            conflict: false,
            focus: cx.focus_handle().tab_stop(true),
            item_title: String::new(),
            board_title: String::new(),
            people: Vec::new(),
            picking: false,
            pick: None,
            show_formatting: true,
            active_marks: Vec::new(),
            mention_query: None,
            mention_index: 0,
            link,
            schedule_time,
            schedule_menu: None,
            schedule_custom: None,
            scheduled_notice: false,
            scheduled_edit: None,
            reaction_search,
            reaction_picker: None,
            reaction_people: None,
            reaction_people_leave: None,
            reaction_hover: None,
            reaction_leave: None,
            reaction_category: None,
            seen: BTreeMap::new(),
            readers: None,
            link_range: None,
            pending_write: false,
            rich_mobile: false,
            pending_rich: false,
            rich_transition: None,
            histories: BTreeMap::new(),
            editor_geometry: None,
            reveal_caret: Cell::new(false),
            editor_drag_anchor: None,
            editor_selection: None,
            block_geometries: BTreeMap::new(),
            media_images: BTreeMap::new(),
            media_tasks: BTreeMap::new(),
            documents: BTreeMap::new(),
            media_resizing: None,
        }
    }

    pub(crate) fn new_document(
        session: Session,
        board: Uuid,
        item: Uuid,
        html: String,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::new(session, board, item, window, cx);
        view.document_editable = Some(editable);
        view._drop_events = None;
        view.journal.borrow_mut().loaded = true;
        view.drafts.clear();
        view.controls.clear();
        let mut draft = Draft::blank(Uuid::new_v4(), None, 0);
        draft.accepted_source = Some(html);
        draft.accepted_format = Some("html".into());
        draft.ensure_document();
        let control = Self::new_control("document".into(), draft.id, window, cx);
        view.input = control.input.clone();
        view.controls.insert("document".into(), control);
        view.drafts.insert("document".into(), draft);
        view.editor = "document".into();
        view.expanded = true;
        view.show_formatting = true;
        view.sync_input(window, cx);
        view
    }

    pub(crate) fn document_html(&self) -> String {
        self.drafts["document"].source()
    }

    pub(crate) fn set_document_editable(&mut self, editable: bool, cx: &mut Context<Self>) {
        if self.document_editable != Some(editable) {
            self.document_editable = Some(editable);
            cx.notify();
        }
    }

    #[cfg(test)]
    fn focus_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_write() {
            self.activate_composer("document", window, cx);
        }
    }

    pub(super) fn set_actor(&mut self, actor: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if actor.is_nil() || self.actor == Some(actor) {
            return;
        }
        if self.actor.is_some() {
            let linked_post = self.linked_post;
            self.clear_linked_update(cx);
            self.linked_post = linked_post;
            self.linked_automatic_reveal = linked_post.is_some();
            self.pick = None;
            self.picking = false;
            self.media_images.clear();
            self.media_tasks.clear();
            self.documents.clear();
            self.media_resizing = None;
            self.editor_selection = None;
            self.editor_drag_anchor = None;
            self.block_geometries.clear();
            self.editor_geometry = None;
            self.histories.clear();
            self.controls.clear();
            self.prepared_copy = None;
            self.rich_origin = None;
            self.drafts.clear();
            self.drafts
                .insert("new".into(), Draft::blank(Uuid::new_v4(), None, 0));
            self.editor = "new".into();
            self.activate_control("new", window, cx);
            self.expanded = false;
            self.rich_mobile = false;
            self.pending_rich = false;
            self.rich_transition = None;
            self.thread = None;
            self.page = None;
            self.reset_reply_pages();
            self.input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.actor = Some(actor);
        self.journal = Rc::new(RefCell::new(DraftJournal::default()));
        let session = self.session.clone();
        let key = self.journal_key().expect("accepted actor");
        cx.spawn_in(window, async move |owner, cx| {
            let loaded = session.read_cell_draft(key).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                if view.actor != Some(actor) {
                    return;
                }
                view.journal.borrow_mut().loaded = true;
                match loaded {
                    Ok(saved) => {
                        if let Some(saved) = &saved
                            && let Ok(drafts) =
                                serde_json::from_str::<BTreeMap<String, Draft>>(saved)
                        {
                            for (key, draft) in drafts {
                                if view
                                    .drafts
                                    .get(&key)
                                    .is_none_or(|current| !current.retained())
                                {
                                    view.drafts.insert(key, draft);
                                }
                            }
                        }
                        view.journal.borrow_mut().stored = saved;
                        let text = view
                            .drafts
                            .get(&view.editor)
                            .map(Draft::content)
                            .unwrap_or_else(|| InputContent::new(""));
                        let key = view.editor.clone();
                        view.activate_control(&key, window, cx);
                        if view.dont_miss_root.is_some() {
                            view.input.update(cx, |input, cx| {
                                input.set_placeholder("Write a reply", window, cx);
                                input.set_auto_grow(1, 4, cx);
                            });
                        }
                        view.input
                            .update(cx, |input, cx| input.set_value(text, window, cx));
                        view.decorate(cx);
                        view.persist(cx);
                    }
                    Err(()) => view.journal.borrow_mut().failed = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.readers.take().is_some()
            || self.reaction_people.take().is_some()
            || self.reaction_picker.take().is_some()
            || self.reaction_hover.take().is_some()
        {
            cx.notify();
            return true;
        }
        if self.writing || self.pending_rich {
            return true;
        }
        self.finish_composition(window, cx);
        if self.desktop {
            if self.mention_query.take().is_some() || self.link_range.take().is_some() {
                cx.notify();
                return true;
            }
            return false;
        }
        if self.rich_mobile {
            return self.rich_back(window, cx);
        }
        if self.expanded {
            self.cancel_editor(window, cx);
            return true;
        }
        if self.thread.take().is_some() {
            self.scroll.set_offset(Default::default());
            self.focus.focus(window, cx);
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn use_desktop(&mut self, cx: &mut Context<Self>) {
        self.desktop = true;
        cx.notify();
    }

    pub(super) fn set_context(
        &mut self,
        item_title: String,
        board_title: String,
        people: Vec<DirectoryUser>,
        cx: &mut Context<Self>,
    ) {
        self.item_title = item_title;
        self.board_title = board_title;
        self.people = people
            .into_iter()
            .filter(|person| person.active && person.role != "Imported")
            .collect();
        cx.notify();
    }

    pub(super) fn write_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.is_none() {
            self.pending_write = true;
            self.activate(window, cx);
        } else {
            self.open_editor(None, None, window, cx);
        }
    }

    pub(super) fn composing(&self) -> bool {
        self.expanded
    }

    pub(super) fn rich_composing(&self) -> bool {
        self.rich_mobile
    }

    pub(super) fn rich_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.rich_mobile {
            return false;
        }
        if self.writing || self.pending_rich {
            return true;
        }
        self.finish_composition(window, cx);
        self.persist(cx);
        self.rich_mobile = false;
        if let Some(origin) = self.rich_origin.take()
            && self
                .drafts
                .get(&origin.key)
                .is_some_and(|draft| draft.id == origin.generation)
        {
            self.activate_control(&origin.key, window, cx);
            self.expanded = origin.expanded;
            self.thread = origin.thread;
            self.scroll.set_offset(origin.scroll);
            if origin.expanded && !self.native_preview(&origin.key) {
                self.input.update(cx, |input, cx| input.focus(window, cx));
            } else {
                self.focus.focus(window, cx);
            }
            cx.notify();
            return true;
        }
        self.cancel_editor(window, cx);
        true
    }

    pub(super) fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.writing || self.pending_rich {
            return false;
        }
        self.pick = None;
        self.rich_origin = None;
        self.readers = None;
        self.reaction_picker = None;
        self.reaction_people = None;
        self.reaction_hover = None;
        self.seen.clear();
        self.picking = false;
        self.rich_mobile = false;
        self.thread = None;
        self.cancel_editor(window, cx);
        self.persist(cx);
        true
    }

    fn rich_presentation(&self) -> bool {
        self.document_editable.is_some() || self.desktop || self.rich_mobile
    }

    fn native_preview(&self, key: &str) -> bool {
        !self.rich_presentation()
            && self.drafts.get(key).is_some_and(|draft| {
                draft.rich
                    || draft.document.is_some()
                    || matches!(draft.accepted_format.as_deref(), Some("editor" | "html"))
            })
    }

    fn root_editor(&self) -> &'static str {
        if self.rich_mobile { "rich-new" } else { "new" }
    }

    fn input_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    fn request_rich(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document_editable.is_some()
            || self.desktop
            || self.rich_mobile
            || self.writing
            || self.pending_rich
        {
            return;
        }
        self.finish_composition(window, cx);
        window.dismiss_virtual_keyboard();
        if self.journal.borrow().failed
            || self
                .drafts
                .get(&self.editor)
                .is_some_and(|draft| draft.has_text() || !draft.attachments.is_empty())
        {
            let open = cx.weak_entity();
            window.open_dialog(cx, move |dialog, _, _| {
                let open = open.clone();
                dialog.title("Open rich editor?")
                    .child("The rich editor keeps a separate draft. Your native draft stays saved here and is not copied or posted. Return with Back and reopen the native composer to resume it; selected files may need selecting again.")
                    .child(div().flex().justify_end().gap_2()
                        .child(Button::new("updates-rich-keep-writing").label("Keep writing here").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("updates-rich-open").primary().label("Open rich editor").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = open.update(cx, |view, cx| view.preserve_and_open_rich(false,window, cx));
                        })))
            });
        } else {
            self.enter_rich(window, cx);
        }
    }

    pub(super) fn open_rich_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.writing || self.pending_rich {
            return false;
        }
        if self.rich_mobile {
            return true;
        }
        self.finish_composition(window, cx);
        self.rich_origin = Some(NativeOrigin {
            key: self.editor.clone(),
            generation: self.drafts[&self.editor].id,
            expanded: self.expanded,
            thread: self.thread,
            scroll: self.scroll.offset(),
        });
        self.persist(cx);
        let settled = self.actor.is_none() || {
            let journal = self.journal.borrow();
            journal.loaded
                && !journal.writing
                && !journal.failed
                && journal.stored == journal.wanted
        };
        if settled {
            self.enter_rich_panel(window, cx);
        } else {
            self.preserve_and_open_rich(true, window, cx);
        }
        true
    }

    fn enter_rich_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drafts.entry("rich-new".into()).or_insert_with(|| {
            let mut draft = Draft::blank(Uuid::new_v4(), None, 0);
            draft.rich = true;
            draft
        });
        self.activate_control("rich-new", window, cx);
        self.rich_mobile = true;
        self.thread = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn preserve_and_open_rich(&mut self, panel: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.persist(cx);
        self.pending_rich = true;
        let journal = self.journal.clone();
        let executor = cx.background_executor().clone();
        let editor = self.editor.clone();
        let actor = self.actor;
        let generation = self.drafts[&editor].id;
        self.rich_transition=Some(cx.spawn_in(window, async move |owner, cx| {
            loop {
                let status = { let journal = journal.borrow();
                    if journal.failed { Some(false) } else if journal.loaded && !journal.writing && journal.stored == journal.wanted { Some(true) } else { None }
                };
                if let Some(saved) = status {
                    let _ = owner.update_in(cx, |view, window, cx| {
                        if view.editor != editor || view.actor != actor || !view.drafts.get(&editor).is_some_and(|draft|draft.id==generation) || !panel&&!view.expanded { cx.notify(); return; }
                        view.pending_rich = false;
                        if saved { if panel{view.enter_rich_panel(window,cx);}else{view.enter_rich(window, cx);} } else {
                            view.error = Some("Your native draft could not be saved. Keep writing here and try again.".into()); cx.notify();
                        }
                    });
                    break;
                }
                executor.timer(std::time::Duration::from_millis(16)).await;
            }
        }));
        cx.notify();
    }

    fn enter_rich(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rich_origin = None;
        let key = format!("rich-{}", self.editor);
        let current = &self.drafts[&self.editor];
        let (id, parent, revision, editing) = (
            current.id,
            current.parent_id,
            current.revision,
            current.editing,
        );
        let accepted = self
            .page
            .as_ref()
            .and_then(|page| page.posts.iter().find(|post| post.id == id))
            .cloned();
        self.drafts.entry(key.clone()).or_insert_with(|| {
            let mut draft =
                Draft::blank(if editing { id } else { Uuid::new_v4() }, parent, revision);
            draft.editing = editing;
            draft.rich = true;
            if let Some(post) = accepted.filter(|_| editing) {
                draft.accepted_source = Some(editable_post_source(&post));
                draft.accepted_format = Some("editor".into());
                draft.rich = true;
                draft.ensure_document();
            }
            draft
        });
        self.activate_control(&key, window, cx);
        self.rich_mobile = true;
        self.expanded = true;
        self.show_formatting = true;
        self.active_marks.clear();
        self.mention_query = None;
        self.link_range = None;
        self.drafts.get_mut(&key).unwrap().ensure_document();
        self.sync_input(window, cx);
        self.focus.focus(window, cx);
        let key = self.editor.clone();
        let generation = self.drafts[&key].id;
        let owner = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = owner.update(cx, |view, cx| {
                if view.rich_mobile
                    && view.editor == key
                    && view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                {
                    view.input.update(cx, |input, cx| input.focus(window, cx));
                    view.notify_document_input(window, cx);
                    cx.notify();
                }
            });
        });
        cx.notify();
    }

    fn sync_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rich = self.rich_presentation();
        if let Some(draft) = self.drafts.get_mut(&self.editor).filter(|_| rich)
            && draft.accepted_source.is_some()
            && matches!(draft.accepted_format.as_deref(), Some("html" | "editor"))
        {
            draft.ensure_document();
        }
        let content = self.drafts[&self.editor].content();
        let placeholder =
            if self.rich_presentation() || self.drafts[&self.editor].document.is_some() {
                ""
            } else if self.drafts[&self.editor].parent_id.is_some() {
                "Write a reply"
            } else {
                "Write an update"
            };
        let (min_rows, max_rows) = if self.rich_presentation() {
            (1, 100_000)
        } else {
            (3, 8)
        };
        self.input.update(cx, |input, cx| {
            input.set_auto_grow(min_rows, max_rows, cx);
            input.set_placeholder(placeholder, window, cx);
            input.set_value(content, window, cx);
        });
        self.notify_document_input(window, cx);
        self.decorate(cx);
    }

    fn notify_document_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_caret.set(true);
        let focus = self.input.read(cx).focus_handle(cx);
        window.notify_text_input_changed(&focus);
        let key = self.editor.clone();
        let generation = self.drafts[&key].id;
        let owner = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = owner.update(cx, |view, cx| {
                if view.editor == key
                    && view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                    && view.input_focused(window, cx)
                {
                    window.notify_text_input_changed(&focus);
                }
            });
        });
    }

    fn notify_document_selection(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_caret.set(true);
        window.notify_text_selection_changed(&self.input.read(cx).focus_handle(cx));
    }

    pub(super) fn reveal_input(&self, cx: &mut Context<Self>) {
        self.reveal_caret.set(true);
        cx.notify();
    }

    fn snapshot(
        &self,
        selection: Option<std::ops::Range<usize>>,
        cx: &gpui_kit::App,
    ) -> Option<EditorSnapshot> {
        self.snapshot_for(&self.editor, selection, cx)
    }

    fn snapshot_for(
        &self,
        key: &str,
        selection: Option<std::ops::Range<usize>>,
        cx: &gpui_kit::App,
    ) -> Option<EditorSnapshot> {
        let active = self.editor == key;
        let control = self.controls.get(key)?;
        Some(EditorSnapshot {
            draft: self.drafts.get(key)?.clone(),
            selection: selection.unwrap_or_else(|| control.input.read(cx).selected_range()),
            active_marks: if active {
                self.active_marks.clone()
            } else {
                control.marks.clone()
            },
            document_selection: if active {
                self.editor_selection
            } else {
                control.selection
            },
        })
    }

    fn remember(&mut self, selection: Option<std::ops::Range<usize>>, cx: &gpui_kit::App) {
        let Some(snapshot) = self.snapshot(selection, cx) else {
            return;
        };
        let history = self.histories.entry(self.editor.clone()).or_default();
        history.undo.push(snapshot);
        if history.undo.len() > 100 {
            history.undo.remove(0);
        }
        history.redo.clear();
        history.typing = None;
    }

    fn remember_edit(
        &mut self,
        key: &str,
        edit: &gpui_kit::component::input::InputEdit,
        cx: &gpui_kit::App,
    ) {
        let Some(snapshot) = self.snapshot_for(key, Some(edit.start_byte..edit.old_end_byte), cx)
        else {
            return;
        };
        let marks = snapshot.active_marks.clone();
        let history = self.histories.entry(key.to_owned()).or_default();
        let block = snapshot
            .draft
            .document
            .as_ref()
            .map(|document| document.active);
        let deletion = edit.new_end_byte == edit.start_byte && edit.old_end_byte > edit.start_byte;
        let insertion = edit.new_end_byte > edit.start_byte;
        let replacement = insertion && edit.old_end_byte > edit.start_byte;
        let coalesced = (deletion || insertion)
            && !replacement
            && history.typing.as_ref().is_some_and(|run| {
                run.block == block
                    && run.deletion == deletion
                    && run.marks == marks
                    && run.time.elapsed() < std::time::Duration::from_millis(500)
                    && (run.caret == edit.start_byte || deletion && run.caret == edit.old_end_byte)
            });
        if !coalesced {
            history.undo.push(snapshot);
            if history.undo.len() > 100 {
                history.undo.remove(0);
            }
        }
        history.redo.clear();
        history.typing = (deletion || insertion).then(|| TypingRun {
            block,
            caret: edit.new_end_byte,
            deletion,
            marks,
            time: web_time::Instant::now(),
        });
    }

    fn restore_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing || !self.expanded || !self.can_write() {
            return;
        }
        let Some(current) = self.snapshot(None, cx) else {
            return;
        };
        let history = self.histories.entry(self.editor.clone()).or_default();
        history.typing = None;
        let snapshot = if redo {
            history.redo.pop()
        } else {
            history.undo.pop()
        };
        let Some(snapshot) = snapshot else {
            return;
        };
        if redo {
            history.undo.push(current);
        } else {
            history.redo.push(current);
        }
        let length = snapshot.draft.body.len();
        let selection = snapshot.selection.start.min(length)..snapshot.selection.end.min(length);
        self.drafts.insert(self.editor.clone(), snapshot.draft);
        self.active_marks = snapshot.active_marks;
        self.editor_selection = snapshot.document_selection;
        self.mention_query = None;
        self.link_range = None;
        self.sync_input(window, cx);
        self.input
            .update(cx, |input, cx| input.set_selected_range(selection, cx));
        self.persist(cx);
        cx.notify();
    }

    fn select_block(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing {
            return;
        }
        self.finish_composition(window, cx);
        self.drafts.get_mut(&self.editor).unwrap().select_block(id);
        if let Some(history) = self.histories.get_mut(&self.editor) {
            history.typing = None;
        }
        self.editor_selection = None;
        self.active_marks.clear();
        self.mention_query = None;
        self.link_range = None;
        self.sync_input(window, cx);
        self.persist(cx);
        cx.notify();
    }

    fn structure(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing || !self.can_write() {
            return;
        }
        self.finish_composition(window, cx);
        if self
            .drafts
            .get(&self.editor)
            .is_some_and(|draft| draft.body != self.input.read(cx).value().as_ref())
        {
            let command = command.to_owned();
            let key = self.editor.clone();
            let generation = self.drafts[&key].id;
            cx.defer_in(window, move |view, window, cx| {
                if view.editor == key
                    && view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                {
                    view.structure(&command, window, cx)
                }
            });
            return;
        }
        self.remember(None, cx);
        let draft = self.drafts.get_mut(&self.editor).unwrap();
        draft.ensure_document();
        let document = draft.document.as_mut().unwrap();
        document.commit(&draft.body, &draft.marks, &draft.mentions);
        match command {
            "heading" => document.tag("h2"),
            "code" => document.tag("pre"),
            "ordered" => document.list("ol", false),
            "bullet" => document.list("ul", false),
            "checklist" => document.list("ul", true),
            "table" => document.insert(true),
            "line" => document.insert(false),
            "direction" => document.direction(),
            "left" | "center" | "right" => document.style("text-align", command),
            _ => return,
        }
        (draft.body, draft.marks, draft.mentions) = document.active_content();
        draft.accepted_source = None;
        draft.accepted_format = None;
        self.sync_input(window, cx);
        self.persist(cx);
        cx.notify();
    }

    fn split_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition(window, cx);
        if self
            .drafts
            .get(&self.editor)
            .is_some_and(|draft| draft.body != self.input.read(cx).value().as_ref())
        {
            let range = self.input.read(cx).selected_range();
            let key = self.editor.clone();
            let generation = self.drafts[&key].id;
            cx.defer_in(window, move |view, window, cx| {
                if view.editor != key
                    || !view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                {
                    return;
                }
                view.input
                    .update(cx, |input, cx| input.set_selected_range(range, cx));
                view.split_block(window, cx);
            });
            return;
        }
        self.replace_document_selection("", window, cx);
        let range = self.input.read(cx).selected_range();
        if self.drafts.get(&self.editor).is_none_or(|draft| {
            !draft.body.is_char_boundary(range.start) || !draft.body.is_char_boundary(range.end)
        }) {
            return;
        }
        self.remember(None, cx);
        let draft = self.drafts.get_mut(&self.editor).unwrap();
        draft.ensure_document();
        let fragment = |range: std::ops::Range<usize>| {
            let marks: Vec<_> = draft
                .marks
                .iter()
                .filter_map(|mark| {
                    let start = mark.start.max(range.start);
                    let end = mark.end.min(range.end);
                    (start < end).then(|| Mark {
                        start: start - range.start,
                        end: end - range.start,
                        kind: mark.kind.clone(),
                    })
                })
                .collect();
            let mentions: Vec<_> = draft
                .mentions
                .iter()
                .filter(|mention| mention.start >= range.start && mention.end <= range.end)
                .map(|mention| Mention {
                    start: mention.start - range.start,
                    end: mention.end - range.start,
                    ..mention.clone()
                })
                .collect();
            let source = composer::html(&draft.body[range], &marks, &mentions);
            source[3..source.len() - 4].to_owned()
        };
        let left = fragment(0..range.start);
        let right = fragment(range.end..draft.body.len());
        let document = draft.document.as_mut().unwrap();
        document.split(left, right);
        (draft.body, draft.marks, draft.mentions) = document.active_content();
        draft.accepted_source = None;
        draft.accepted_format = None;
        self.sync_input(window, cx);
        self.persist(cx);
        cx.notify();
    }

    fn tab_block(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let before = self.snapshot(None, cx);
        let Some(draft) = self.drafts.get_mut(&self.editor) else {
            return false;
        };
        let Some(document) = &mut draft.document else {
            return false;
        };
        document.commit(&draft.body, &draft.marks, &draft.mentions);
        let mut changed = false;
        if document.in_container(&["table"]) {
            let next = document.table_neighbor(reverse).or_else(|| {
                if reverse {
                    None
                } else {
                    let next = document.append_table_row();
                    changed = next.is_some();
                    next
                }
            });
            let Some(next) = next else {
                return false;
            };
            document.select(next);
        } else if document.in_container(&["ul", "ol"]) {
            changed = document.indent_list(reverse);
        } else {
            return false;
        }
        (draft.body, draft.marks, draft.mentions) = document.active_content();
        if changed {
            draft.accepted_source = None;
            draft.accepted_format = None;
        }
        if changed {
            let history = self.histories.entry(self.editor.clone()).or_default();
            if let Some(before) = before {
                history.undo.push(before);
                history.redo.clear();
            }
        }
        self.sync_input(window, cx);
        self.persist(cx);
        cx.notify();
        true
    }

    fn backspace_block(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.replace_document_selection("", window, cx) {
            return true;
        }
        if self.input.read(cx).selected_range() != (0..0) {
            return false;
        }
        let before = self.snapshot(None, cx);
        let Some(draft) = self.drafts.get_mut(&self.editor) else {
            return false;
        };
        let Some(document) = &mut draft.document else {
            return false;
        };
        document.commit(&draft.body, &draft.marks, &draft.mentions);
        let Some(caret) = document.backspace() else {
            return false;
        };
        (draft.body, draft.marks, draft.mentions) = document.active_content();
        draft.accepted_source = None;
        draft.accepted_format = None;
        let history = self.histories.entry(self.editor.clone()).or_default();
        if let Some(before) = before {
            history.undo.push(before);
            history.redo.clear();
        }
        self.sync_input(window, cx);
        self.input
            .update(cx, |input, cx| input.set_selected_range(caret..caret, cx));
        self.persist(cx);
        cx.notify();
        true
    }

    pub(super) fn has_thread(&self) -> bool {
        self.thread.is_some()
    }

    pub(super) fn write_permission(&self) -> Option<bool> {
        self.page.as_ref().map(|page| page.can_write)
    }

    pub(super) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.is_none() && !self.loading {
            self.load(0, window, cx);
        }
    }

    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load(0, window, cx);
    }

    fn draft_references(&self, id: Uuid) -> bool {
        self.drafts
            .values()
            .any(|draft| (draft.editing && draft.id == id) || draft.parent_id == Some(id))
    }

    pub(super) fn clear_linked_update(&mut self, cx: &mut Context<Self>) {
        self.linked_epoch = self.linked_epoch.wrapping_add(1);
        self.linked_request = None;
        self.linked_post = None;
        self.linked = None;
        self.linked_loading = false;
        self.linked_error = None;
        self.linked_reveal = false;
        self.linked_reveal_force = false;
        self.linked_automatic_reveal = false;
        let remove = self
            .linked_only_ids
            .iter()
            .copied()
            .filter(|id| !self.draft_references(*id))
            .collect::<Vec<_>>();
        if let Some(page) = &mut self.page {
            page.posts.retain(|post| !remove.contains(&post.id));
        }
        self.linked_only_ids.clear();
        cx.notify();
    }

    /// Present one board update with the very same rich composer, seen receipts,
    /// attachments and reaction commands as the item conversation.
    pub(crate) fn board_log_card(
        &mut self,
        post: &ConversationPost,
        entry: &boardcraft_client::BoardLogEntry,
        page: &boardcraft_client::BoardLogPage,
        board_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.log_root = Some(post.id);
        self.log_clock = crate::activity::ActivityClock::from_page(page);
        self.log_path = [
            board_name,
            entry.group_name.as_str(),
            entry.item_name.as_str(),
        ]
        .into_iter()
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join("  ›  ");
        self.desktop = true;
        self.item_title = entry.item_name.clone();
        self.board_title = board_name.to_string();
        self.set_actor(page.actor_id, window, cx);
        self.page = Some(ConversationPage {
            board_id: self.board,
            item_id: self.item,
            item_revision: entry.revision,
            total_count: 1,
            offset: 0,
            has_more: false,
            can_write: page.can_write,
            mention_targets: page.mention_targets.clone(),
            posts: vec![post.clone()],
        });
        cx.notify();
    }

    pub(super) fn use_dont_miss_thread(
        &mut self,
        root: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dont_miss_root = Some(root);
        self.thread = Some(root);
        self.prepare_dont_miss_reply(root, window, cx);
        if self.actor.is_some() {
            self.open_linked_update(root, window, cx);
        }
    }

    fn prepare_dont_miss_reply(&mut self, root: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let key = format!("reply-{root}");
        let revision = self.page.as_ref().map_or(0, |page| page.item_revision);
        self.drafts
            .entry(key.clone())
            .or_insert_with(|| Draft::blank(Uuid::new_v4(), Some(root), revision));
        self.activate_control(&key, window, cx);
        self.input.update(cx, |input, cx| {
            input.set_auto_grow(1, 4, cx);
            input.set_placeholder("Write a reply", window, cx);
        });
        self.expanded = true;
    }

    fn load_initial_replies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.dont_miss_root
            && self
                .page
                .as_ref()
                .is_some_and(|page| !page.posts.iter().any(|post| post.parent_id == Some(root)))
        {
            self.load_more_replies(root, window, cx);
        }
    }

    pub(super) fn open_linked_update(
        &mut self,
        post: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.linked_post != Some(post) {
            self.clear_linked_update(cx);
            self.linked_post = Some(post);
        }
        self.linked_automatic_reveal = true;
        self.activate(window, cx);
        self.load_linked_update(window, cx);
    }

    fn merge_linked(&mut self) {
        let Some(page) = &mut self.page else {
            return;
        };
        let Some(linked) = self
            .linked
            .as_ref()
            .filter(|linked| linked.item_revision == page.item_revision)
        else {
            return;
        };
        for post in &linked.posts {
            if let Some(accepted) = page
                .posts
                .iter_mut()
                .find(|accepted| accepted.id == post.id)
            {
                *accepted = post.clone();
            } else {
                self.linked_only_ids.push(post.id);
                page.posts.push(post.clone());
            }
        }
    }

    fn load_linked_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(post) = self.linked_post else {
            return;
        };
        if self.linked_loading {
            return;
        }
        self.linked_loading = true;
        self.linked_error = None;
        self.linked_epoch = self.linked_epoch.wrapping_add(1);
        let epoch = self.linked_epoch;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.linked_request = Some(cx.spawn_in(window, async move |owner, cx| {
            let result =
                crate::session::read_linked_update(&session, board, item, post, &executor).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                if view.linked_epoch != epoch || view.linked_post != Some(post) {
                    return;
                }
                view.linked_request = None;
                view.linked_loading = false;
                match result {
                    Ok(linked)
                        if view
                            .page
                            .as_ref()
                            .is_some_and(|page| linked.item_revision < page.item_revision) =>
                    {
                        view.linked = None;
                        view.linked_error = Some(format!(
                            "This update cannot be opened here. {}",
                            crate::home::reason(&EditError::Conflict)
                        ));
                    }
                    Ok(linked) => {
                        if let Some(page) = &mut view.page {
                            // Both reads are authorized item snapshots; a linked
                            // read can legitimately observe a newer revision.
                            if linked.item_revision >= page.item_revision {
                                page.item_revision = linked.item_revision;
                            }
                        }
                        view.linked = Some(linked);
                        view.merge_linked();
                        view.load_initial_replies(window, cx);
                        view.linked_reveal = view.linked_automatic_reveal;
                        view.linked_reveal_force = false;
                        view.linked_automatic_reveal = false;
                    }
                    Err(error) => {
                        view.linked = None;
                        view.linked_error = Some(format!(
                            "This update cannot be opened here. {}",
                            crate::home::reason(&error)
                        ));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn linked_status(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.linked_post.is_none() {
            return div().into_any_element();
        }
        let status = if self.linked_loading {
            "Loading linked update…".to_owned()
        } else if let Some(error) = &self.linked_error {
            error.clone()
        } else {
            "Linked update".into()
        };
        div()
            .id("updates-linked-state")
            .test_support()
            .role(if self.linked_error.is_some() {
                gpui_kit::Role::Alert
            } else {
                gpui_kit::Role::Status
            })
            .aria_label(status.clone())
            .p(px(12.))
            .mb(px(16.))
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(6.))
            .bg(cx.theme().muted)
            .child(div().mb(px(8.)).child(status))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .when(self.linked_error.is_some(), |row| {
                        row.child(
                            Button::new("updates-linked-retry")
                                .outline()
                                .label("Retry update")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.load_linked_update(window, cx)
                                })),
                        )
                    })
                    .when(!self.linked_loading && self.linked.is_some(), |row| {
                        row.child(
                            Button::new("updates-linked-show")
                                .outline()
                                .label("Show update")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.linked_reveal = true;
                                    view.linked_reveal_force = true;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("updates-linked-back")
                            .outline()
                            .label("Back to item")
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(UpdatesEvent::CloseLinked)),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn count(&self) -> Option<u32> {
        self.page.as_ref().map(|page| page.total_count)
    }

    fn journal_key(&self) -> Option<String> {
        if let Some(root) = self.log_root {
            return self.actor.map(|actor| {
                format!(
                    "board-log-reply:{actor}:{}:{}:{root}",
                    self.board, self.item
                )
            });
        }
        if let Some(root) = self.dont_miss_root {
            return self
                .actor
                .map(|actor| format!("dont-miss:{actor}:{}:{}:{root}", self.board, self.item));
        }
        self.actor
            .map(|actor| format!("conversation:{actor}:{}:{}", self.board, self.item))
    }

    fn journal_wanted(&self) -> Option<String> {
        let drafts: BTreeMap<_, _> = self
            .drafts
            .iter()
            .filter(|(_, draft)| draft.retained())
            .collect();
        (!drafts.is_empty())
            .then(|| serde_json::to_string(&drafts).ok())
            .flatten()
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        if self.document_editable.is_some() {
            cx.emit(UpdatesEvent::DocumentChanged);
            return;
        }
        for draft in self.drafts.values_mut() {
            if draft.accepted_source.is_none()
                && let Some(document) = &mut draft.document
            {
                document.finish_transaction();
            }
        }
        let documents: Vec<_> = self
            .drafts
            .values()
            .chain(self.histories.values().flat_map(|history| {
                history
                    .undo
                    .iter()
                    .chain(&history.redo)
                    .map(|snapshot| &snapshot.draft)
            }))
            .collect();
        let staged: Vec<_> = documents
            .iter()
            .flat_map(|draft| &draft.attachments)
            .filter(|file| file.selected.is_some())
            .map(|file| file.id)
            .collect();
        let accepted: Vec<_> = self
            .page
            .as_ref()
            .into_iter()
            .flat_map(|page| &page.posts)
            .flat_map(|post| &post.files)
            .map(|file| file.id)
            .collect();
        let referenced: Vec<_> = self
            .drafts
            .values()
            .chain(self.histories.values().flat_map(|history| {
                history
                    .undo
                    .iter()
                    .chain(&history.redo)
                    .map(|snapshot| &snapshot.draft)
            }))
            .flat_map(|draft| {
                draft
                    .document
                    .as_ref()
                    .map(|document| document.media_ids())
                    .unwrap_or_default()
            })
            .collect();
        self.media_images.retain(|id, _| {
            referenced.contains(id) && (staged.contains(id) || accepted.contains(id))
        });
        self.documents.retain(|id, _| accepted.contains(id));
        self.media_tasks.retain(|id, _| {
            accepted.contains(id) || (referenced.contains(id) && staged.contains(id))
        });
        let wanted = self.journal_wanted();
        {
            let mut journal = self.journal.borrow_mut();
            journal.wanted = wanted;
            if !journal.loaded
                || journal.writing
                || journal.failed
                || journal.wanted == journal.stored
            {
                return;
            }
            journal.writing = true;
        }
        let Some(key) = self.journal_key() else {
            return;
        };
        let (session, journal) = (self.session.clone(), self.journal.clone());
        // The serialized latest draft belongs to this screen's journal. This loop
        // finishes pending text even when the screen closes during an older CAS.
        cx.spawn(async move |owner, cx| {
            loop {
                let (expected, wanted) = {
                    let mut journal = journal.borrow_mut();
                    if journal.wanted == journal.stored {
                        journal.writing = false;
                        break;
                    }
                    (journal.stored.clone(), journal.wanted.clone())
                };
                let result = session
                    .update_cell_draft(key.clone(), expected, wanted.clone())
                    .await;
                let mut journal = journal.borrow_mut();
                if result == Ok(true) {
                    journal.stored = wanted;
                } else {
                    journal.failed = true;
                    journal.writing = false;
                    break;
                }
            }
            let _ = owner.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn can_write(&self) -> bool {
        self.document_editable
            .unwrap_or_else(|| self.page.as_ref().is_some_and(|page| page.can_write))
    }

    fn reset_reply_pages(&mut self) {
        self.reply_epoch = self.reply_epoch.wrapping_add(1);
        self.reply_requests.clear();
    }

    fn load_more_replies(&mut self, root: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.reply_requests.contains_key(&root) {
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let Some(post) = page
            .posts
            .iter()
            .find(|post| post.id == root && post.parent_id.is_none())
        else {
            return;
        };
        let offset = page
            .posts
            .iter()
            .filter(|reply| reply.parent_id == Some(root))
            .count() as u32;
        if post.reply_count <= offset {
            return;
        }
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.error = None;
        let epoch = self.reply_epoch;
        self.reply_requests.insert(
            root,
            cx.spawn_in(window, async move |owner, cx| {
                let result = crate::session::read_conversation_replies(
                    &session, board, item, root, offset, &executor,
                )
                .await;
                let _ = owner.update_in(cx, |view, window, cx| {
                    if view.reply_epoch != epoch {
                        return;
                    }
                    view.reply_requests.remove(&root);
                    match result {
                        Ok(replies) => {
                            let Some(page) = view.page.as_ref() else {
                                return;
                            };
                            if replies.board_id != page.board_id
                                || replies.item_id != page.item_id
                                || replies.root_id != root
                                || replies.offset != offset
                            {
                                return;
                            }
                            if replies.item_revision < page.item_revision {
                                view.error = Some(
                                    "Could not load replies. Refresh updates and try again.".into(),
                                );
                                cx.notify();
                                return;
                            }
                            let advanced = replies.item_revision > page.item_revision;
                            let reply_count = replies.reply_count;
                            let page = view.page.as_mut().unwrap();
                            page.item_revision = replies.item_revision;
                            if let Some(root_post) = page
                                .posts
                                .iter_mut()
                                .find(|post| post.id == root && post.parent_id.is_none())
                            {
                                root_post.reply_count = reply_count;
                            }
                            // An accepted post already in the page may be newer
                            // than this slice; only add replies not seen yet.
                            for reply in replies.posts {
                                if !page.posts.iter().any(|accepted| accepted.id == reply.id) {
                                    page.posts.push(reply);
                                }
                            }
                            if advanced
                                && view.linked_post.is_some()
                                && view.linked.as_ref().is_none_or(|linked| {
                                    linked.item_revision != replies.item_revision
                                })
                            {
                                view.load_linked_update(window, cx);
                            }
                        }
                        Err(error) => {
                            view.error = Some(format!(
                                "Could not load replies. {}",
                                crate::home::reason(&error)
                            ));
                        }
                    }
                    cx.notify();
                });
            }),
        );
        cx.notify();
    }

    fn load(&mut self, offset: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.writing {
            return;
        }
        self.loading = true;
        self.error = None;
        self.reset_reply_pages();
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(window, async move |owner, cx| {
            let result =
                crate::session::read_conversation(&session, board, item, offset, &executor).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.loading = false;
                view.request = None;
                match result {
                    Ok(mut page) => {
                        if offset > 0
                            && let Some(previous) = &view.page
                        {
                            let mut posts = previous.posts.clone();
                            for post in page.posts {
                                if let Some(old) = posts.iter_mut().find(|old| old.id == post.id) {
                                    *old = post;
                                } else {
                                    posts.push(post);
                                }
                            }
                            page.posts = posts;
                        }
                        if let Some(previous) = &view.page {
                            for post in &previous.posts {
                                if view.draft_references(post.id)
                                    && !page.posts.iter().any(|accepted| accepted.id == post.id)
                                {
                                    page.posts.push(post.clone());
                                }
                            }
                        }
                        view.linked_only_ids.clear();
                        view.page = Some(page);
                        view.merge_linked();
                        view.load_initial_replies(window, cx);
                        if view.linked_post.is_some()
                            && view.linked.as_ref().is_none_or(|linked| {
                                view.page
                                    .as_ref()
                                    .is_some_and(|page| linked.item_revision != page.item_revision)
                            })
                        {
                            view.load_linked_update(window, cx);
                        }
                        if view.pending_write {
                            view.pending_write = false;
                            view.open_editor(None, None, window, cx);
                        }
                    }
                    Err(error) => {
                        view.error = Some(format!(
                            "Could not load updates. {}",
                            crate::home::reason(&error)
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn decorate(&self, cx: &mut Context<Self>) {
        let Some(draft) = self.drafts.get(&self.editor) else {
            return;
        };
        let accent = cx.theme().primary;
        let muted = cx.theme().muted;
        let decorations = draft
            .marks
            .iter()
            .filter(|mark| {
                mark.start < mark.end
                    && mark.end <= draft.body.len()
                    && mark.kind != MarkKind::AcceptedText
            })
            .map(|mark| TextDecoration::new(mark.start..mark.end, mark.kind.style(accent, muted)))
            .collect();
        self.input
            .update(cx, |input, cx| input.set_decorations(decorations, cx));
    }

    fn format(&mut self, kind: MarkKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing || !self.can_write() {
            return;
        }
        self.finish_composition(window, cx);
        if self
            .drafts
            .get(&self.editor)
            .is_some_and(|draft| draft.body != self.input.read(cx).value().as_ref())
        {
            let range = self.input.read(cx).selected_range();
            let key = self.editor.clone();
            let generation = self.drafts[&key].id;
            cx.defer_in(window, move |view, window, cx| {
                if view.editor != key
                    || !view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                {
                    return;
                }
                view.input
                    .update(cx, |input, cx| input.set_selected_range(range, cx));
                view.format(kind, window, cx);
            });
            return;
        }
        if self.format_document_selection(Some(kind.clone()), window, cx) {
            return;
        }
        if self.drafts.get(&self.editor).and_then(|draft| draft.document.as_ref())
            .is_some_and(|document| matches!(document.active_node(), structured::Node::Text { tag, .. } if tag == "pre")) {
            return;
        }
        let range = self.input.read(cx).selected_range();
        if !range.is_empty() {
            self.remember(None, cx);
        }
        if range.is_empty() {
            if matches!(
                kind,
                MarkKind::Color(_) | MarkKind::Size(_) | MarkKind::Link(_)
            ) {
                self.active_marks
                    .retain(|mark| std::mem::discriminant(mark) != std::mem::discriminant(&kind));
                self.active_marks.push(kind);
                self.input.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
                return;
            }
            if let Some(position) = self.active_marks.iter().position(|mark| mark == &kind) {
                self.active_marks.remove(position);
            } else {
                self.active_marks.push(kind);
            }
        } else if let Some(draft) = self.drafts.get_mut(&self.editor) {
            composer::toggle(&mut draft.marks, range.clone(), kind);
        }
        if let Some(draft) = self.drafts.get_mut(&self.editor) {
            draft.rich = true;
            if !range.is_empty() {
                draft.accepted_source = None;
                draft.accepted_format = None;
            }
        }
        self.decorate(cx);
        self.persist(cx);
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn update_mention_query(&mut self, cx: &mut Context<Self>) {
        let rich = self.rich_presentation();
        let input = self.input.read(cx);
        let range = input.selected_range();
        let value = input.value();
        let before = value.get(..range.start).unwrap_or("");
        let next = if !rich {
            composer::native_query(&value, range.start)
        } else if range.is_empty() {
            before
                .rfind('@')
                .filter(|start| {
                    (*start == 0
                        || before[..*start].chars().next_back().is_some_and(|ch| {
                            if rich {
                                ch.is_whitespace()
                            } else {
                                !ch.is_alphanumeric() && !matches!(ch, '_' | '-' | '.' | '+')
                            }
                        }))
                        && !before[*start + 1..].chars().any(|ch| {
                            if rich {
                                matches!(ch, '@' | '<' | '>' | '\n' | '\r')
                            } else {
                                ch.is_whitespace()
                            }
                        })
                        && (!rich || before[*start + 1..].encode_utf16().count() <= 160)
                        && !input
                            .tokens()
                            .iter()
                            .any(|span| span.range().contains(start))
                })
                .map(|start| (start, before[start + 1..].to_owned()))
        } else {
            None
        };
        if self.mention_query != next {
            self.mention_index = 0;
        }
        self.mention_query = next;
    }

    fn mention_candidates(&self) -> Vec<PostMentionTarget> {
        let Some((_, query)) = &self.mention_query else {
            return Vec::new();
        };
        let query = query.to_lowercase();
        self.page
            .as_ref()
            .into_iter()
            .flat_map(|page| &page.mention_targets)
            .filter(|person| {
                person.can_mention
                    && !matches!(person.kind.as_str(), "imported" | "imported_team")
                    && person.label.to_lowercase().contains(&query)
            })
            .take(if self.rich_presentation() {
                8
            } else {
                usize::MAX
            })
            .cloned()
            .collect()
    }

    fn mention_label(&self, person: &PostMentionTarget) -> String {
        let label = person.label.trim();
        let ambiguous = !self.rich_presentation()
            && (self.page.as_ref().is_some_and(|page| {
                page.mention_targets.iter().any(|other| {
                    other.id != person.id
                        && other.label.trim().to_lowercase() == label.to_lowercase()
                })
            }) || self.drafts.get(&self.editor).is_some_and(|draft| {
                draft.mentions.iter().any(|other| {
                    other.id != person.id
                        && other.label.trim_start_matches('@').to_lowercase()
                            == label.to_lowercase()
                })
            }));
        if ambiguous {
            format!("{label} ({})", person.id)
        } else {
            label.to_owned()
        }
    }

    fn choose_mention(
        &mut self,
        person: PostMentionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing || !self.can_write() {
            return;
        }
        if !self.page.as_ref().is_some_and(|page| {
            page.mention_targets.iter().any(|target| {
                target.id == person.id
                    && target.can_mention
                    && !matches!(target.kind.as_str(), "imported" | "imported_team")
            })
        }) {
            return;
        }
        self.finish_composition(window, cx);
        if self.drafts[&self.editor].body != self.input.read(cx).value().as_ref() {
            let key = self.editor.clone();
            let generation = self.drafts[&key].id;
            cx.defer_in(window, move |view, window, cx| {
                if view.editor == key
                    && view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                {
                    view.choose_mention(person, window, cx);
                }
            });
            return;
        }
        let Some((mut start, query)) = self.mention_query.clone() else {
            return;
        };
        let rich = self.rich_presentation();
        let mut end = if rich {
            self.input.read(cx).selected_range().end
        } else {
            start + 1 + query.len()
        };
        if !rich && self.drafts[&self.editor].body.get(start..start + 1) != Some("@") {
            start = self.drafts[&self.editor].body.len();
            end = start;
        }
        if start > end || self.drafts[&self.editor].body.get(start..end).is_none() {
            return;
        }
        self.remember(None, cx);
        let label = format!(
            "@{}",
            if rich {
                person.label.clone()
            } else {
                self.mention_label(&person)
            }
        );
        let insertion = format!("{label} ");
        let draft = self.drafts.get_mut(&self.editor).unwrap();
        composer::adjust(&mut draft.marks, start..end, insertion.len());
        let delta = insertion.len() as isize - (end - start) as isize;
        draft.mentions.retain_mut(|mention| {
            if mention.end <= start {
                true
            } else if mention.start >= end {
                mention.start = mention.start.saturating_add_signed(delta);
                mention.end = mention.end.saturating_add_signed(delta);
                true
            } else {
                false
            }
        });
        draft.body.replace_range(start..end, &insertion);
        if rich
            || !draft
                .mentions
                .iter()
                .any(|mention| mention.id == person.id && mention.label == label)
        {
            draft.mentions.push(Mention {
                start,
                end: start + label.len(),
                id: person.id,
                label,
            });
        }
        draft.rich = rich;
        if !rich {
            draft.mentions = composer::native_mentions(&draft.body, &draft.mentions);
        }
        draft.accepted_source = None;
        if rich {
            draft.accepted_format = None;
        }
        self.mention_query = None;
        self.sync_input(window, cx);
        self.input.update(cx, |input, cx| {
            input.set_selected_range(start + insertion.len()..start + insertion.len(), cx);
            input.focus(window, cx);
        });
        self.persist(cx);
        cx.notify();
    }

    fn ensure_accepted_image(
        &mut self,
        file: FileEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = file.id;
        if self.media_images.contains_key(&id)
            || self.media_tasks.contains_key(&id)
            || !self.page.as_ref().is_some_and(|page| {
                page.posts
                    .iter()
                    .any(|post| post.files.iter().any(|owned| owned.id == id))
            })
        {
            return;
        }
        self.media_images.insert(id, None);
        if file.size > crate::groups::files::MAX_PREVIEW_BYTES {
            return;
        }
        let session = self.session.clone();
        let (board, item, actor) = (self.board, self.item, self.actor);
        let executor = cx.background_executor().clone();
        let svg = cx.svg_renderer();
        self.media_tasks.insert(
            id,
            cx.spawn_in(window, async move |owner, cx| {
                let image = match crate::session::read_item_file(
                    &session, board, item, id, &executor,
                )
                .await
                {
                    Ok(bytes) => {
                        crate::groups::files::attachment_image(
                            &session,
                            &file.content_type,
                            bytes,
                            svg,
                            &executor,
                        )
                        .await
                    }
                    Err(_) => None,
                };
                let _ = owner.update(cx, |view, cx| {
                    if view.actor == actor {
                        view.media_images.insert(id, image);
                        view.media_tasks.remove(&id);
                        cx.notify();
                    }
                });
            }),
        );
    }

    fn preview_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.drafts.get(&self.editor) else {
            return;
        };
        let ids = draft
            .document
            .as_ref()
            .map(|document| document.media_ids())
            .unwrap_or_default();
        for id in ids {
            if self.media_images.contains_key(&id) {
                continue;
            }
            let pending = draft.attachments.iter().find(|file| file.id == id);
            if pending.is_some_and(|file| file.selected.is_none()) {
                continue;
            }
            let accepted = self.page.as_ref().and_then(|page| {
                page.posts
                    .iter()
                    .flat_map(|post| &post.files)
                    .find(|file| file.id == id)
            });
            let (name, mime, selected) = if let Some(file) = pending {
                (file.name.clone(), String::new(), file.selected.clone())
            } else if let Some(file) = accepted {
                (file.name.clone(), file.content_type.clone(), None)
            } else {
                continue;
            };
            let extension = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if !mime.starts_with("image/")
                && !matches!(
                    extension.as_str(),
                    "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "avif"
                )
            {
                continue;
            }
            self.media_images.insert(id, None);
            let binding = self.session.clone();
            let board = self.board;
            let item = self.item;
            let actor = self.actor;
            let executor = cx.background_executor().clone();
            let svg = cx.svg_renderer();
            self.media_tasks.insert(
                id,
                cx.spawn_in(window, async move |owner, cx| {
                    let bytes = if let Some(selected) = selected {
                        selected.read().await.map_err(|_| ())
                    } else {
                        crate::session::read_item_file(&binding, board, item, id, &executor)
                            .await
                            .map_err(|_| ())
                    };
                    let image = if let Ok(bytes) = bytes {
                        crate::groups::files::attachment_image(
                            &binding, &mime, bytes, svg, &executor,
                        )
                        .await
                    } else {
                        None
                    };
                    let _ = owner.update(cx, |view, cx| {
                        if view.actor == actor {
                            view.media_images.insert(id, image);
                            view.media_tasks.remove(&id);
                            cx.notify();
                        }
                    });
                }),
            );
        }
    }

    fn insert_pending_media(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rich_presentation() {
            return;
        }
        let range = self.input.read(cx).selected_range();
        let draft = self.drafts.get_mut(&self.editor).unwrap();
        draft.ensure_document();
        let file = draft.attachments.iter().find(|file| file.id == id).unwrap();
        let image = matches!(
            file.name
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "avif"
        );
        let source = if image {
            format!(
                "<img data-reference-attachment=\"{id}\" alt=\"{}\" width=\"480\">",
                composer::escape(&file.name)
            )
        } else {
            format!(
                "<a data-reference-attachment=\"{id}\" href=\"#\">{}</a>",
                composer::escape(&file.name)
            )
        };
        let left = composer::fragment(&draft.body, &draft.marks, &draft.mentions, 0..range.start);
        let right = composer::fragment(
            &draft.body,
            &draft.marks,
            &draft.mentions,
            range.end..draft.body.len(),
        );
        let document = draft.document.as_mut().unwrap();
        document.insert_media(left, right, source);
        (draft.body, draft.marks, draft.mentions) = document.active_content();
        draft.accepted_source = None;
        draft.accepted_format = None;
        self.sync_input(window, cx);
    }

    fn remove_media(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.remember(None, cx);
        if let Some(draft) = self.drafts.get_mut(&self.editor) {
            if let Some(document) = &mut draft.document {
                document.remove_media(id);
            }
            draft.attachments.retain(|file| file.id != id);
            draft.accepted_source = None;
            draft.accepted_format = None;
        }
        self.persist(cx);
        cx.notify();
    }

    fn resize_media(&mut self, id: Uuid, width: u16, record: bool, cx: &mut Context<Self>) {
        if record {
            self.remember(None, cx);
        }
        if let Some(draft) = self.drafts.get_mut(&self.editor)
            && let Some(document) = &mut draft.document
            && document.media_width(id, width)
        {
            draft.accepted_source = None;
            draft.accepted_format = None;
        }
        self.persist(cx);
        cx.notify();
    }

    fn drop_attachments(
        &mut self,
        key: &str,
        files: crate::session::FilePickFuture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document_editable.is_some()
            || self.writing
            || self.picking
            || self.pending_rich
            || !self.can_write()
            || !self.rich_presentation()
        {
            return;
        }
        self.activate_composer(key, window, cx);
        self.accept_pasted_files(files, window, cx);
    }

    fn pick_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing || self.picking || !self.can_write() {
            return;
        }
        let selection = self.session.pick_column_files(cx);
        self.accept_pasted_files(selection, window, cx);
    }
    fn paste_content(
        &mut self,
        paste: crate::session::ClipboardPaste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.writing
            || self.picking
            || !self.expanded
            || !self.can_write()
            || !self.input.read(cx).focus_handle(cx).is_focused(window)
        {
            return false;
        }
        if self.document_editable.is_some()
            && (!paste.files.is_empty() || paste.deferred_files.is_some())
        {
            return false;
        }
        if !paste.files.is_empty() {
            self.accept_pasted_files(Box::pin(async move { Ok(Some(paste.files)) }), window, cx);
            return true;
        }
        if let Some(files) = paste.deferred_files {
            self.accept_pasted_files(files(), window, cx);
            return true;
        }
        if !self.rich_presentation() {
            self.input
                .update(cx, |input, cx| input.replace(paste.text, window, cx));
            return true;
        }
        let markup_in_text = paste.text.match_indices('<').any(|(at, _)| {
            let rest = paste.text[at + 1..]
                .strip_prefix('/')
                .unwrap_or(&paste.text[at + 1..]);
            rest.chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic())
                && rest.contains('>')
        });
        let source = if let Some(html) = paste
            .html
            .filter(|html| !html.is_empty() && !markup_in_text)
        {
            structured::paste_html(&html)
        } else {
            paste
                .text
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .split('\n')
                .map(|line| format!("<p>{}</p>", composer::escape(line)))
                .collect::<String>()
        };
        if !self.replace_document_selection("", window, cx) {
            self.remember(None, cx);
        }
        let range = self.input.read(cx).selected_range();
        let draft = self.drafts.get_mut(&self.editor).unwrap();
        draft.ensure_document();
        let document = draft.document.as_mut().unwrap();
        document.commit(&draft.body, &draft.marks, &draft.mentions);
        if let Some(caret) = document.paste(range, &source) {
            (draft.body, draft.marks, draft.mentions) = document.active_content();
            draft.accepted_source = None;
            draft.accepted_format = None;
            self.sync_input(window, cx);
            self.input
                .update(cx, |input, cx| input.set_selected_range(caret..caret, cx));
            self.preview_media(window, cx);
            self.persist(cx);
            cx.notify();
        }
        true
    }

    fn accept_pasted_files(
        &mut self,
        selection: crate::session::FilePickFuture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.editor.clone();
        let generation = self.drafts[&key].id;
        let actor = self.actor;
        self.picking = true;
        self.pick = Some(cx.spawn_in(window, async move |owner, cx| {
            let mut resolved = Vec::new();
            let mut failure = None;
            let files = match selection.await {
                Ok(Some(files)) => files,
                Ok(None) => Vec::new(),
                Err(error) => {
                    failure = Some(error);
                    Vec::new()
                }
            };
            for file in files {
                if file.size() == 0 {
                    match file.read().await {
                        Ok(bytes)
                            if !bytes.is_empty() && bytes.len() as u64 <= MAXIMUM_FILE_BYTES =>
                        {
                            let bytes = Rc::new(bytes);
                            resolved.push(crate::session::SelectedFile::new(
                                file.name().to_owned(),
                                bytes.len() as u64,
                                move || {
                                    let bytes = bytes.clone();
                                    Box::pin(async move { Ok((*bytes).clone()) })
                                },
                            ));
                        }
                        Ok(_) => {
                            failure = Some(format!(
                                "{} must be between 1 byte and {} MiB.",
                                file.name(),
                                MAXIMUM_FILE_BYTES / 1024 / 1024
                            ));
                            break;
                        }
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                } else {
                    resolved.push(file);
                }
            }
            let _ = owner.update_in(cx, |view, window, cx| {
                if view.actor != actor
                    || !view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                {
                    return;
                }
                view.picking = false;
                view.pick = None;
                if let Some(error) = failure {
                    view.error = Some(error);
                    cx.notify();
                    return;
                }
                if resolved.is_empty() {
                    cx.notify();
                    return;
                }
                let mut next = view.drafts[&key].attachments.clone();
                let mut inserted = Vec::new();
                let mut reselected = Vec::new();
                for file in resolved {
                    if let Some(retained) = next.iter_mut().find(|old| {
                        old.selected.is_none()
                            && old.name == file.name()
                            && (old.size == 0 || old.size == file.size())
                    }) {
                        reselected.push(retained.id);
                        retained.size = file.size();
                        retained.selected = Some(file);
                    } else {
                        let id = Uuid::new_v4();
                        inserted.push(id);
                        next.push(PendingAttachment {
                            id,
                            name: file.name().to_owned(),
                            size: file.size(),
                            selected: Some(file),
                        });
                    }
                }
                if next.len() > MAX_POST_ATTACHMENTS
                    || next
                        .iter()
                        .any(|file| file.size == 0 || file.size > MAXIMUM_FILE_BYTES)
                    || next.iter().map(|file| file.size).sum::<u64>()
                        > POST_ATTACHMENTS_LIMIT as u64
                {
                    view.error = Some(format!(
                        "Attach up to {} files, {} MiB each and {} MiB in total.",
                        MAX_POST_ATTACHMENTS,
                        MAXIMUM_FILE_BYTES / 1024 / 1024,
                        POST_ATTACHMENTS_LIMIT / 1024 / 1024
                    ));
                    cx.notify();
                    return;
                }
                let previous = view.editor.clone();
                let previous_focus = window.focused(cx);
                if view.editor != key {
                    view.activate_control(&key, window, cx);
                }
                view.remember(None, cx);
                view.drafts.get_mut(&key).unwrap().attachments = next;
                view.error = None;
                for id in reselected {
                    view.media_images.remove(&id);
                    view.media_tasks.remove(&id);
                }
                for id in inserted {
                    view.insert_pending_media(id, window, cx);
                }
                view.preview_media(window, cx);
                view.persist(cx);
                if previous != key {
                    view.activate_control(&previous, window, cx);
                    if let Some(focus) = previous_focus {
                        focus.focus(window, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn activate_composer(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.drafts.contains_key(key) {
            let parent = key
                .trim_start_matches("rich-")
                .strip_prefix("reply-")
                .and_then(|id| id.parse().ok());
            self.open_editor(None, parent, window, cx);
            return;
        }
        if self.editor != key {
            self.activate_control(key, window, cx);
        }
        if self.rich_presentation() {
            self.drafts.get_mut(key).unwrap().ensure_document();
        }
        self.expanded = true;
        self.input.update(cx, |input, cx| input.focus(window, cx));
        self.decorate(cx);
        self.preview_media(window, cx);
        cx.notify();
    }

    fn remove_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing || !self.can_write() {
            return;
        }
        let Some(range) = self.link_range.take() else {
            return;
        };
        self.active_marks
            .retain(|mark| !matches!(mark, MarkKind::Link(_)));
        if !self.format_document_selection(None, window, cx) {
            if !range.is_empty() {
                self.remember(Some(range.clone()), cx);
                let draft = self.drafts.get_mut(&self.editor).unwrap();
                composer::apply(&mut draft.marks, range.clone(), None);
                draft.accepted_source = None;
                draft.accepted_format = None;
                self.decorate(cx);
                self.persist(cx);
            }
            self.input
                .update(cx, |input, cx| input.set_selected_range(range, cx));
        }
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn insert_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.link.read(cx).value().trim().to_owned();
        if !composer::safe_link(&url) {
            self.error = Some("Use an https://, http:// or mailto: link.".into());
            cx.notify();
            return;
        }
        if let Some(range) = self.link_range.take() {
            self.input
                .update(cx, |input, cx| input.set_selected_range(range, cx));
            self.format(MarkKind::Link(url), window, cx);
        }
    }

    fn activate_rendered_composer(
        &mut self,
        key: &str,
        generation: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if generation.is_some() && self.drafts.get(key).map(|draft| draft.id) != generation {
            return false;
        }
        self.activate_composer(key, window, cx);
        true
    }

    fn activate_command(
        &mut self,
        key: &str,
        generation: Option<Uuid>,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if generation.is_some() && self.drafts.get(key).map(|draft| draft.id) != generation {
            return false;
        }
        if !self.drafts.contains_key(key) {
            return false;
        }
        if self.editor != key {
            self.activate_control(key, window, cx);
        }
        if self.rich_presentation() {
            self.drafts.get_mut(key).unwrap().ensure_document();
        }
        if self.rich_presentation()
            && let Some(focus) = self
                .controls
                .get(key)
                .and_then(|control| control.commands.get(id))
        {
            focus.focus(window, cx);
        }
        true
    }

    fn command_button(
        &self,
        key: &str,
        id: &'static str,
        button: Button,
        cx: &mut Context<Self>,
    ) -> Button {
        let Some(control) = self.controls.get(key) else {
            return button;
        };
        let Some(focus) = control.commands.get(id) else {
            return button;
        };
        let button = button.track_focus(focus);
        if !self.rich_presentation() {
            return button;
        }
        let focus = focus.clone();
        let key = key.to_owned();
        let generation = control.generation;
        button.capture_any_mouse_down(cx.listener(
            move |view, event: &gpui_kit::MouseDownEvent, window, cx| {
                if event.button == gpui_kit::MouseButton::Left
                    && view
                        .drafts
                        .get(&key)
                        .is_some_and(|draft| draft.id == generation)
                {
                    focus.focus(window, cx);
                }
            },
        ))
    }

    fn open_editor(
        &mut self,
        post: Option<ConversationPost>,
        parent: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_write() || self.writing {
            return;
        }
        let editing = post.is_some();
        let id = post.as_ref().map_or_else(Uuid::new_v4, |post| post.id);
        let parent_id = post.as_ref().map_or(parent, |post| post.parent_id);
        let mut key = if editing {
            format!("edit-{id}")
        } else if let Some(parent) = parent_id {
            format!("reply-{parent}")
        } else {
            "new".into()
        };
        if self.rich_mobile {
            if !self.drafts.contains_key(&format!("rich-{key}"))
                && self.drafts.get(&key).is_some_and(|draft| {
                    matches!(draft.accepted_format.as_deref(), Some("html" | "editor"))
                })
            {
                let retained = self.drafts.remove(&key).expect("retained rich draft");
                self.drafts.insert(format!("rich-{key}"), retained);
            }
            key = format!("rich-{key}");
        }
        let rich = self.rich_presentation();
        let revision = self.page.as_ref().map_or(0, |page| page.item_revision);
        self.drafts.entry(key.clone()).or_insert_with(|| {
            let mut draft = Draft::blank(id, parent_id, revision);
            draft.editing = editing;
            draft.rich = rich;
            if let Some(post) = post {
                if rich {
                    let source = editable_post_source(&post);
                    (draft.body, draft.marks, draft.mentions) = composer::from_html(&source);
                    draft.rich = true;

                    draft.accepted_source = Some(source);
                    draft.accepted_format = Some("editor".into());
                    draft.ensure_document();
                } else if matches!(post.body_format.as_str(), "editor" | "html")
                    || post.body.contains("data-reference-attachment")
                    || post.body.contains("data-checked")
                    || post.body.contains("taskItem")
                {
                    draft.rich = true;
                    draft.accepted_source = Some(post.body);
                    draft.accepted_format = Some(post.body_format);
                } else {
                    draft.body = post.body;
                    draft.accepted_format = Some(post.body_format);
                }
            }
            draft
        });
        let had_control = self.controls.get(&key).is_some_and(|control| {
            self.drafts
                .get(&key)
                .is_some_and(|draft| draft.id == control.generation)
        });
        self.activate_control(&key, window, cx);
        if let Some(draft) = self.drafts.get_mut(&self.editor).filter(|_| rich)
            && draft.accepted_source.is_some()
            && matches!(draft.accepted_format.as_deref(), Some("html" | "editor"))
        {
            draft.ensure_document();
        }
        if rich {
            let draft = self.drafts.get_mut(&self.editor).unwrap();
            draft.rich = true;
            draft.ensure_document();
        }
        self.expanded = true;
        self.conflict = false;
        self.error = None;
        self.active_marks.clear();
        self.mention_query = None;
        self.link_range = None;
        if !rich {
            self.show_formatting = false;
        } else if !had_control {
            self.show_formatting = parent_id.is_none();
        }
        let body = self.drafts[&self.editor].content();
        let structured = self.drafts[&self.editor].document.is_some();
        let preview = self.native_preview(&self.editor);
        self.input.update(cx, |input, cx| {
            input.set_auto_grow(if rich { 1 } else { 3 }, if rich { 100_000 } else { 8 }, cx);
            input.set_placeholder(
                if structured || rich {
                    ""
                } else if parent_id.is_some() {
                    "Write a reply"
                } else if self.desktop {
                    "Write an update and mention others with @"
                } else {
                    "Write an update"
                },
                window,
                cx,
            );
            input.set_value(body, window, cx);
            let length = input.value().len();
            input.set_selected_range(length..length, cx);
            if !preview {
                input.focus(window, cx);
            }
        });
        if preview {
            self.focus.focus(window, cx);
        }
        self.decorate(cx);
        self.preview_media(window, cx);
        cx.notify();
    }

    fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition(window, cx);
        if self.writing {
            return;
        }
        let collapse_root = !self.rich_presentation() || self.editor == self.root_editor();
        self.expanded = false;
        self.conflict = false;
        let key = self.root_editor().to_owned();
        let rich = self.rich_presentation();
        self.drafts.entry(key.clone()).or_insert_with(|| {
            let mut draft = Draft::blank(Uuid::new_v4(), None, 0);
            draft.rich = rich;
            draft
        });
        self.activate_control(&key, window, cx);
        if collapse_root {
            self.expanded = false;
        }
        self.active_marks.clear();
        self.mention_query = None;
        self.link_range = None;
        let text = self.drafts[&self.editor].content();
        self.input.update(cx, |input, cx| {
            input.set_auto_grow(if rich { 1 } else { 3 }, if rich { 100_000 } else { 8 }, cx);
            input.set_value(text, window, cx);
        });
        self.decorate(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn has_files(&self, draft: &Draft) -> bool {
        !draft.attachments.is_empty()
            || (draft.editing
                && self.page.as_ref().is_some_and(|page| {
                    page.posts
                        .iter()
                        .any(|post| post.id == draft.id && !post.files.is_empty())
                }))
    }

    fn schedule_preset(&mut self, monday: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.schedule_menu = None;
        let when = scheduled_preset(&self.session, monday);
        self.schedule_at(when, window, cx);
    }

    fn schedule_at(&mut self, when: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_write() || self.writing || self.conflict || self.native_preview(&self.editor) {
            return;
        }
        let Some(draft) = self.drafts.get(&self.editor).cloned() else {
            return;
        };
        if draft.editing {
            return;
        }
        if draft.attachments.len() > 1 {
            self.error = Some(
                "Scheduled updates currently accept one attachment. Send now to attach multiple files."
                    .into(),
            );
            cx.notify();
            return;
        }
        if crate::inbox::instant_millis(&when)
            .is_none_or(|instant| instant <= crate::inbox::now_millis())
        {
            self.error = Some("Choose a time in the future.".into());
            cx.notify();
            return;
        }
        if let Some(draft) = self.drafts.get_mut(&self.editor) {
            draft.scheduled_at = Some(when);
        }
        self.persist(cx);
        self.submit(window, cx);
    }

    fn open_schedule_custom(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.schedule_menu = None;
        self.schedule_custom = Some(key.to_owned());
        let value = self
            .drafts
            .get(key)
            .and_then(|draft| draft.scheduled_at.clone())
            .unwrap_or_default();
        set_schedule_picker(&self.session, &self.schedule_time, &value, window, cx);
        cx.notify();
    }

    fn confirm_schedule_custom(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor != key || self.schedule_custom.as_deref() != Some(key) {
            return;
        }
        let value = schedule_value(&self.session, &self.schedule_time, cx).unwrap_or_default();
        let Some(draft) = self.drafts.get(key) else {
            return;
        };
        if draft.attachments.len() > 1 {
            self.error = Some(
                "Scheduled updates currently accept one attachment. Send now to attach multiple files."
                    .into(),
            );
            cx.notify();
            return;
        }
        match crate::inbox::instant_millis(&value) {
            Some(instant) if instant > crate::inbox::now_millis() => {
                self.schedule_custom = None;
                self.error = None;
                self.schedule_at(value, window, cx);
            }
            _ => {
                self.error = Some("Choose a time in the future.".into());
                cx.notify();
            }
        }
    }

    pub(super) fn scheduled_edit_id(&self) -> Option<Uuid> {
        self.scheduled_edit.as_ref().map(|edit| edit.id)
    }

    pub(super) fn begin_scheduled_edit(
        &mut self,
        post: ScheduledPost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_write() || self.writing {
            return;
        }
        if !matches!(
            post.state,
            ScheduledPostState::Pending | ScheduledPostState::Failed
        ) {
            return;
        }
        let key = format!("scheduled-{}", post.id);
        if let Some(previous) = self.scheduled_edit.take()
            && previous.key != key
        {
            self.drafts.remove(&previous.key);
            self.controls.remove(&previous.key);
            self.histories.remove(&previous.key);
        }
        let source = if post.body_format == "editor" || post.html.trim().is_empty() {
            post.body_source.clone()
        } else {
            post.html.clone()
        };
        let format = if post.body_format == "editor" {
            "editor"
        } else {
            "html"
        };
        if !self.drafts.contains_key(&key) {
            let mut draft = Draft::blank(post.id, post.parent_id, 0);
            draft.editing = true;
            draft.rich = true;
            (draft.body, draft.marks, draft.mentions) = composer::from_html(&source);
            draft.accepted_source = Some(source);
            draft.accepted_format = Some(format.to_owned());
            draft.ensure_document();
            self.drafts.insert(key.clone(), draft);
            self.histories.remove(&key);
            self.controls.remove(&key);
        }
        self.scheduled_edit = Some(ScheduledEdit {
            id: post.id,
            revision: post.revision,
            key: key.clone(),
        });
        self.activate_control(&key, window, cx);
        if let Some(draft) = self.drafts.get_mut(&self.editor) {
            draft.rich = true;
            draft.ensure_document();
        }
        self.expanded = true;
        self.conflict = false;
        self.error = None;
        self.active_marks.clear();
        self.mention_query = None;
        self.link_range = None;
        self.show_formatting = true;
        self.schedule_menu = None;
        self.schedule_custom = None;
        let body = self.drafts[&self.editor].content();
        self.input.update(cx, |input, cx| {
            input.set_auto_grow(1, 100_000, cx);
            input.set_placeholder("", window, cx);
            input.set_value(body, window, cx);
            let length = input.value().len();
            input.set_selected_range(length..length, cx);
            input.focus(window, cx);
        });
        self.decorate(cx);
        cx.notify();
    }

    pub(super) fn cancel_scheduled_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.scheduled_edit.take() else {
            return;
        };
        self.drafts.remove(&edit.key);
        self.controls.remove(&edit.key);
        self.histories.remove(&edit.key);
        self.error = None;
        self.conflict = false;
        self.persist(cx);
        self.cancel_editor(window, cx);
        cx.notify();
    }

    pub(super) fn refresh_scheduled_edit(&mut self, posts: &[ScheduledPost]) {
        let Some(edit) = self.scheduled_edit.as_ref() else {
            return;
        };
        match posts.iter().find(|post| post.id == edit.id) {
            Some(post)
                if matches!(
                    post.state,
                    ScheduledPostState::Pending | ScheduledPostState::Failed
                ) =>
            {
                if let Some(edit) = self.scheduled_edit.as_mut() {
                    edit.revision = post.revision;
                }
                self.conflict = false;
            }
            _ => {
                self.error = Some(
                    "This scheduled update changed. Your draft is retained; refresh scheduled updates and retry."
                        .into(),
                );
            }
        }
    }

    fn submit_scheduled_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition(window, cx);
        if !self.can_write() || self.writing || self.conflict || self.native_preview(&self.editor) {
            return;
        }
        let Some(edit) = self.scheduled_edit.clone() else {
            return;
        };
        if self.editor != edit.key {
            return;
        }
        let Some(draft) = self.drafts.get(&self.editor).cloned() else {
            return;
        };
        if !draft.has_text() {
            self.error = Some("Write an update or attach a file before saving.".into());
            cx.notify();
            return;
        }
        let body = draft.source();
        if body.encode_utf16().count() > POST_BODY_LIMIT {
            self.error = Some("Updates are limited to 100,000 characters of source.".into());
            cx.notify();
            return;
        }
        let format = draft
            .accepted_format
            .clone()
            .map(|format| {
                if format == "plain" {
                    "html".to_owned()
                } else {
                    format
                }
            })
            .unwrap_or_else(|| "editor".to_owned());
        self.writing = true;
        self.error = None;
        let (session, board, item, key) = (
            self.session.clone(),
            self.board,
            self.item,
            self.editor.clone(),
        );
        let executor = cx.background_executor().clone();
        self.write = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = crate::session::edit_scheduled_post(
                &session,
                board,
                item,
                edit.id,
                edit.revision,
                body,
                format,
                &executor,
            )
            .await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.writing = false;
                view.write = None;
                match result {
                    Ok(_) => {
                        if view
                            .scheduled_edit
                            .as_ref()
                            .is_some_and(|current| current.id == edit.id)
                        {
                            view.scheduled_edit = None;
                        }
                        view.drafts.remove(&key);
                        view.histories.remove(&key);
                        view.controls.remove(&key);
                        if view.editor == key {
                            view.editor_selection = None;
                            view.editor_drag_anchor = None;
                            view.cancel_editor(window, cx);
                        }
                        view.conflict = false;
                        view.error = None;
                        view.persist(cx);
                        view.load(0, window, cx);
                        cx.emit(UpdatesEvent::PostScheduled);
                    }
                    Err(error) => {
                        let conflict = error == EditError::Conflict;
                        view.conflict = conflict;
                        view.error = Some(if conflict {
                            "This scheduled update changed. Your draft is retained; refresh scheduled updates and retry."
                                .into()
                        } else if let EditError::PostContent(reason) = error {
                            reason.message().into()
                        } else {
                            format!(
                                "Could not save scheduled update. Your draft is retained. {}",
                                crate::home::reason(&error)
                            )
                        });
                        if conflict {
                            cx.emit(UpdatesEvent::PostScheduled);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn scheduled_editor(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(edit) = self.scheduled_edit.as_ref() else {
            return div().into_any_element();
        };
        let mut column = div()
            .id("scheduled-edit-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w_0()
            .child(self.composer(&edit.key, window, cx));
        if let Some(error) = &self.error {
            column = column.child(
                div()
                    .id("scheduled-edit-error")
                    .test_support()
                    .role(gpui_kit::Role::Alert)
                    .aria_label(error.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
                    .child(
                        Button::new("scheduled-edit-retry")
                            .label("Refresh scheduled updates")
                            .disabled(self.loading || self.writing)
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(UpdatesEvent::PostScheduled)),
                            ),
                    ),
            );
        }
        // Scheduled renders the composer outside the Updates feed, so it
        // must mount the same retained text input handler here as well.
        column
            .child(self.retained_document_input(cx))
            .into_any_element()
    }

    fn begin_upload(&mut self, draft: &Draft, cx: &mut Context<Self>) -> Option<Arc<AtomicUsize>> {
        if draft.attachments.is_empty() {
            return None;
        }
        let percent = Arc::new(AtomicUsize::new(0));
        let observed = percent.clone();
        let executor = cx.background_executor().clone();
        let watch = cx.spawn(async move |owner, cx| {
            let mut last = 0;
            while last < 100 {
                executor.timer(std::time::Duration::from_millis(100)).await;
                let current = observed.load(Ordering::Acquire);
                if current != last {
                    if owner.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                    last = current;
                }
            }
        });
        self.upload = Some(Upload {
            percent: percent.clone(),
            collapsed: false,
            _watch: watch,
        });
        Some(percent)
    }

    fn cancel_upload(&mut self, cx: &mut Context<Self>) {
        let Some(upload) = &self.upload else { return };
        // Once the last bytes leave the client the server can already have
        // committed. Never tell the author it was cancelled in that case.
        if upload
            .percent
            .try_update(Ordering::AcqRel, Ordering::Acquire, |p| {
                (p < 100).then_some(usize::MAX)
            })
            .is_err()
        {
            return;
        }
        self.write = None;
        self.upload = None;
        self.writing = false;
        self.error = Some("Upload cancelled. Your draft and files are retained.".into());
        cx.notify();
    }

    fn upload_progress(
        &self,
        draft: &Draft,
        upload: &Upload,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let percent = upload.percent.load(Ordering::Acquire).min(100);
        let status = if percent < 100 { "Uploading" } else { "Saving" };
        let count = draft.attachments.len();
        let noun = if count == 1 { "file" } else { "files" };
        let chevron = if upload.collapsed { "⌃" } else { "⌄" };
        div()
            .id("updates-upload")
            .test_support()
            .aria_label("File uploads")
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .border_1()
            .border_color(cx.theme().border)
            .rounded_md()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("upload-details")
                            .ghost()
                            .small()
                            .label(format!("{status} {count} {noun} {chevron}"))
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(upload) = &mut view.upload {
                                    upload.collapsed = !upload.collapsed;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("upload-cancel")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .disabled(percent >= 100)
                            .on_click(cx.listener(|view, _, _, cx| view.cancel_upload(cx))),
                    ),
            )
            .when(!upload.collapsed, |panel| {
                panel
                    .children(draft.attachments.iter().map(|file| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(paperclip(24.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(file.name.clone())
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "{} KB · {status}…",
                                                file.size.div_ceil(1024)
                                            )),
                                    ),
                            )
                    }))
                    .child(
                        div()
                            .id("upload-total")
                            .test_support()
                            .aria_label(format!("Total upload progress {percent}%"))
                            .w_full()
                            .h(px(4.))
                            .bg(cx.theme().muted)
                            .rounded_full()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui_kit::relative(percent as f32 / 100.))
                                    .bg(gpui_kit::rgb(0x0073ea))
                                    .rounded_full(),
                            ),
                    )
            })
            .into_any_element()
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document_editable.is_some() {
            return;
        }
        if self.scheduled_edit.is_some() && self.editor == self.scheduled_edit.as_ref().unwrap().key
        {
            self.submit_scheduled_edit(window, cx);
            return;
        }
        self.finish_composition(window, cx);
        if !self.can_write() || self.writing || self.conflict || self.native_preview(&self.editor) {
            return;
        }
        let Some(draft) = self.drafts.get(&self.editor).cloned() else {
            return;
        };
        let native_plain = !draft.rich && draft.document.is_none();
        let body = if native_plain {
            let Some(source) = composer::native_source(
                &draft.body,
                &draft.mentions,
                draft.accepted_format.as_deref() == Some("plain"),
                |id| {
                    self.page
                        .as_ref()?
                        .mention_targets
                        .iter()
                        .find(|target| target.id == id)
                        .map(|target| target.label.clone())
                },
            ) else {
                self.error = Some(
                    boardcraft_client::PostContentError::MentionUnavailable
                        .message()
                        .into(),
                );
                cx.notify();
                return;
            };
            source
        } else {
            draft.source()
        };
        if !draft.has_text() && !self.has_files(&draft) {
            self.error = Some(
                if draft.document.is_some() && draft.source() != "<p></p>" {
                    "Write some text or attach a file before saving."
                } else {
                    "Write an update or attach a file before saving."
                }
                .into(),
            );
            cx.notify();
            return;
        }
        if body.encode_utf16().count() > POST_BODY_LIMIT {
            self.error = Some("Updates are limited to 100,000 characters of source.".into());
            cx.notify();
            return;
        }
        if draft.attachments.iter().any(|file| file.selected.is_none()) {
            self.error = Some("Reselect your retained files before posting. Your text and file selection are retained.".into());
            cx.notify();
            return;
        }
        if let Some(scheduled_at) = draft.scheduled_at.clone() {
            if draft.attachments.len() > 1 {
                self.error = Some(
                    "Scheduled updates currently accept one attachment. Send now to attach multiple files."
                        .into(),
                );
                cx.notify();
                return;
            }
            if crate::inbox::instant_millis(&scheduled_at)
                .is_none_or(|instant| instant <= crate::inbox::now_millis())
            {
                self.error = Some("Choose a time in the future.".into());
                cx.notify();
                return;
            }
            let format = draft
                .accepted_format
                .clone()
                .map(|format| {
                    if format == "plain" {
                        "html".to_owned()
                    } else {
                        format
                    }
                })
                .unwrap_or_else(|| {
                    if draft.rich {
                        "editor".to_owned()
                    } else {
                        "markdown".to_owned()
                    }
                });
            let mut input = SchedulePostInput {
                id: draft.id,
                parent_id: draft.parent_id,
                expected_revision: self.page.as_ref().unwrap().item_revision,
                html: body,
                format,
                scheduled_at,
                attachments: Vec::new(),
            };
            self.writing = true;
            self.error = None;
            let (session, board, item, key) = (
                self.session.clone(),
                self.board,
                self.item,
                self.editor.clone(),
            );
            let progress = self.begin_upload(&draft, cx);
            self.write = Some(cx.spawn_in(window, async move |owner, cx| {
                for attachment in &draft.attachments {
                    let bytes = match attachment
                        .selected
                        .as_ref()
                        .expect("checked selection")
                        .read()
                        .await
                    {
                        Ok(bytes)
                            if bytes.len() as u64 == attachment.size
                                && bytes.len() as u64 <= MAXIMUM_FILE_BYTES =>
                        {
                            bytes
                        }
                        _ => {
                            let _ = owner.update_in(cx, |view, _, cx| {
                                view.writing = false;
                                view.write = None;
                                view.upload = None;
                                if let Some(file) = view.drafts.get_mut(&key).and_then(|draft| {
                                    draft
                                        .attachments
                                        .iter_mut()
                                        .find(|file| file.id == attachment.id)
                                }) {
                                    file.selected = None;
                                }
                                view.persist(cx);
                                view.error = Some("A selected file changed or could not be read. Reselect it and retry; your update has not been scheduled.".into());
                                cx.notify();
                            });
                            return;
                        }
                    };
                    input.attachments.push(PostAttachment {
                        id: attachment.id,
                        name: attachment.name.clone(),
                        content: bytes,
                    });
                }
                let result =
                    crate::session::schedule_post(&session, board, item, input, progress).await;
                let _ = owner.update_in(cx, |view, window, cx| {
                    view.writing = false;
                    view.write = None;
                    view.upload = None;
                    match result {
                        Ok(_) => {
                            if view.drafts.get(&key).is_some_and(|current| {
                                current.source() == draft.source()
                                    && current.id == draft.id
                                    && current
                                        .attachments
                                        .iter()
                                        .map(|file| file.id)
                                        .eq(draft.attachments.iter().map(|file| file.id))
                            }) {
                                view.drafts.remove(&key);
                                view.histories.remove(&key);
                                view.controls.remove(&key);
                                if view.editor == key {
                                    view.editor_selection = None;
                                    view.editor_drag_anchor = None;
                                }
                            }
                            if view.editor == key {
                                view.cancel_editor(window, cx);
                            }
                            view.schedule_menu = None;
                            view.schedule_custom = None;
                            view.scheduled_notice = true;
                            view.persist(cx);
                            view.load(0, window, cx);
                            cx.emit(UpdatesEvent::PostScheduled);
                        }
                        Err(error) => {
                            view.error = Some(format!(
                                "Could not schedule. Your draft is retained. {}",
                                crate::home::reason(&error)
                            ));
                        }
                    }
                    cx.notify();
                });
            }));
            cx.notify();
            return;
        }
        let mut input = SavePost {
            id: draft.id,
            parent_id: draft.parent_id,
            body,
            body_format: draft
                .accepted_format
                .clone()
                .map(|format| {
                    if format == "plain" {
                        "html".into()
                    } else {
                        format
                    }
                })
                .unwrap_or_else(|| if draft.rich { "editor" } else { "markdown" }.into()),
            attachments: Vec::new(),
            item_revision: if draft.editing {
                draft.revision
            } else {
                self.page.as_ref().unwrap().item_revision
            },
        };
        self.writing = true;
        self.error = None;
        let (session, board, item, key) = (
            self.session.clone(),
            self.board,
            self.item,
            self.editor.clone(),
        );
        let progress = self.begin_upload(&draft, cx);
        self.write = Some(cx.spawn_in(window, async move |owner, cx| {
            for attachment in &draft.attachments {
                let bytes = match attachment.selected.as_ref().expect("checked selection").read().await {
                    Ok(bytes) if bytes.len() as u64 == attachment.size && bytes.len() as u64 <= MAXIMUM_FILE_BYTES => bytes,
                    _ => {
                        let _ = owner.update_in(cx, |view, _, cx| {
                            view.writing = false;
                            view.write = None;
                            view.upload = None;
                            if let Some(file)=view.drafts.get_mut(&key).and_then(|draft|draft.attachments.iter_mut().find(|file|file.id==attachment.id)) {
                                file.selected=None;
                            }
                            view.persist(cx);
                            view.error = Some("A selected file changed or could not be read. Reselect it and retry; your update has not been posted.".into());
                            cx.notify();
                        });
                        return;
                    }
                };
                input.attachments.push(PostAttachment {id:attachment.id,name:attachment.name.clone(),content:bytes});
            }
            let result = crate::session::save_post(&session, board, item, input, progress).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.writing = false;
                view.write = None;
                view.upload = None;
                match result {
                    Ok(page) => {
                        view.reset_reply_pages();
                        view.page = Some(page);
                        if view.drafts.get(&key).is_some_and(|current| {
                            current.source() == draft.source() && current.id == draft.id
                                && current.attachments.iter().map(|file| file.id).eq(draft.attachments.iter().map(|file|file.id))
                        }) {
                            view.drafts.remove(&key);
                            view.histories.remove(&key);
                            view.controls.remove(&key);
                            if view.editor == key {
                                view.editor_selection=None;
                                view.editor_drag_anchor=None;
                            }
                        }
                        if view.editor == key {
                            if let Some(root)=view.dont_miss_root {
                                view.prepare_dont_miss_reply(root,window,cx);
                                view.load_linked_update(window,cx);
                            } else {view.cancel_editor(window, cx);}
                        }
                        view.persist(cx);
                        cx.emit(UpdatesEvent::PostAccepted);
                    }
                    Err(error) => {
                        view.conflict = error == EditError::Conflict && draft.editing;
                        view.error = Some(if error == EditError::Conflict {
                            "This item changed. Your draft is retained; refresh updates and retry."
                                .into()
                        } else if let EditError::PostContent(reason)=error {
                            reason.message().into()
                        } else {
                            format!(
                                "Could not save. Your draft is retained. {}",
                                crate::home::reason(&error)
                            )
                        });
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn change(
        &mut self,
        id: Uuid,
        action: PostAction,
        value: bool,
        reaction: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_write() || self.writing {
            return;
        }
        self.reaction_picker = None;
        self.reaction_people = None;
        self.reaction_hover = None;
        let input = ChangePost {
            id,
            item_revision: self.page.as_ref().unwrap().item_revision,
            action,
            value,
            reaction,
        };
        self.writing = true;
        self.error = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.write = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = crate::session::change_post(&session, board, item, input, &executor).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.writing = false;
                view.write = None;
                match result {
                    Ok(page) => {
                        let mut discarded_current = false;
                        if action == PostAction::Delete {
                            let deleted: Vec<_> = view
                                .page
                                .as_ref()
                                .into_iter()
                                .flat_map(|page| &page.posts)
                                .filter(|old| !page.posts.iter().any(|post| post.id == old.id))
                                .map(|post| post.id)
                                .collect();
                            view.histories.retain(|_, history| {
                                !history.undo.iter().chain(&history.redo).any(|snapshot| {
                                    deleted.contains(&snapshot.draft.id)
                                        || snapshot
                                            .draft
                                            .parent_id
                                            .is_some_and(|parent| deleted.contains(&parent))
                                })
                            });
                            let discarded: Vec<_> = view
                                .drafts
                                .iter()
                                .filter(|(_, draft)| {
                                    deleted.contains(&draft.id)
                                        || draft
                                            .parent_id
                                            .is_some_and(|parent| deleted.contains(&parent))
                                })
                                .map(|(key, _)| key.clone())
                                .collect();
                            discarded_current = discarded.contains(&view.editor);
                            for key in discarded {
                                view.controls.remove(&key);
                                view.histories.remove(&key);
                            }
                        }
                        if action == PostAction::Delete && view.thread == Some(id) {
                            view.thread = None;
                        }
                        view.reset_reply_pages();
                        view.page = Some(page);
                        if view.log_root.is_some() {
                            cx.emit(UpdatesEvent::PostAccepted);
                        }
                        if view.dont_miss_root.is_some() {
                            view.load_linked_update(window, cx);
                        }
                        if discarded_current {
                            view.cancel_editor(window, cx);
                        }
                        view.persist(cx);
                    }
                    Err(error) => {
                        view.error = Some(format!(
                            "Could not change this update. {}",
                            crate::home::reason(&error)
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn confirm_delete(
        &mut self,
        post: ConversationPost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let owner = owner.clone();
            let post = post.clone();
            alert
                .title(if post.parent_id.is_some() {
                    "Delete this reply?"
                } else {
                    "Delete this update and its replies and attachments?"
                })
                .confirm()
                .ok_text("Delete")
                .on_ok(move |_, window, cx| {
                    let _ = owner.update(cx, |view, cx| {
                        view.change(post.id, PostAction::Delete, true, None, window, cx)
                    });
                    true
                })
        });
    }

    #[inline(never)]
    fn document_node(
        &self,
        key: &str,
        node: &structured::Node,
        active: Uuid,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            structured::Node::Text { .. } => self.document_text(key, node, active, disabled, cx),
            structured::Node::Container {
                tag,
                attrs,
                children,
            } => self.document_container(key, tag, attrs, children, active, disabled, cx),
            structured::Node::Atom(source) => self.document_atom(key, source, cx),
        }
    }

    #[inline(never)]
    fn document_text(
        &self,
        key: &str,
        node: &structured::Node,
        active: Uuid,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let structured::Node::Text {
            id,
            tag,
            attrs,
            inner,
        } = node
        else {
            unreachable!()
        };
        let id = *id;
        let mut block = div()
            .id(SharedString::from(format!("updates-block-{id}")))
            .test_support()
            .min_w_0()
            .w_full()
            .min_h(px(21.));
        if tag.starts_with('h') {
            block = block
                .text_size(px(if tag == "h1" {
                    28.
                } else if tag == "h2" {
                    24.
                } else {
                    20.
                }))
                .font_weight(FontWeight::BOLD);
        }
        if tag == "pre" {
            block = block.font_family("monospace").bg(cx.theme().muted).p_2();
        }
        let styles = composer::attribute(&format!("{tag}{attrs}"), "style")
            .unwrap_or("")
            .to_owned();
        let mut alignment = if composer::attribute(&format!("{tag}{attrs}"), "dir") == Some("rtl") {
            gpui_kit::TextAlign::Right
        } else {
            gpui_kit::TextAlign::Left
        };
        for style in styles.split(';') {
            if let Some((key, value)) = style.split_once(':') {
                if key.trim() == "text-align" {
                    alignment = match value.trim() {
                        "center" => gpui_kit::TextAlign::Center,
                        "right" => gpui_kit::TextAlign::Right,
                        _ => gpui_kit::TextAlign::Left,
                    };
                }
                block = match (key.trim(), value.trim()) {
                    ("text-align", "center") => block.text_center(),
                    ("text-align", "right") => block.text_right(),
                    _ => block,
                };
            }
        }
        let is_active = id == active;
        let (text, marks, mentions) = if is_active {
            let draft = &self.drafts[key];
            let text = self
                .controls
                .get(key)
                .map(|control| control.input.read(cx).value().to_string())
                .unwrap_or_else(|| draft.body.clone());
            let mut marks = draft.marks.clone();
            if let Some(composition) = self
                .controls
                .get(key)
                .and_then(|control| control.composition.as_ref())
            {
                let (range, inserted) =
                    editor::composition_edit(&draft.body, &text, composition.original.clone());
                composer::adjust(&mut marks, range.clone(), inserted);
                let inherited = if self.editor == key {
                    &self.active_marks
                } else {
                    &self.controls[key].marks
                };
                for kind in inherited.iter().filter(|kind| kind.accepts_new_text()) {
                    if inserted > 0 {
                        marks.push(Mark {
                            start: range.start,
                            end: range.start + inserted,
                            kind: kind.clone(),
                        });
                    }
                }
                if inserted > 0 {
                    marks.push(Mark {
                        start: range.start,
                        end: range.start + inserted,
                        kind: MarkKind::Underline,
                    });
                }
            }
            let mentions = self
                .controls
                .get(key)
                .map(|control| {
                    control
                        .input
                        .read(cx)
                        .tokens()
                        .iter()
                        .map(|span| Mention {
                            start: span.range().start,
                            end: span.range().end,
                            id: span.token().id().to_string(),
                            label: span.token().text().to_string(),
                        })
                        .collect()
                })
                .unwrap_or_else(|| draft.mentions.clone());
            (text, marks, mentions)
        } else {
            composer::from_html(inner)
        };
        let paragraph = editor::Paragraph {
            owner: cx.entity(),
            key: key.to_owned(),
            generation: self.drafts[key].id,
            id,
            text: text.clone(),
            placeholder: (text.is_empty() && self.drafts[key].source() == "<p></p>").then(|| {
                if self.drafts[key].parent_id.is_some() {
                    "Write a reply and mention others with @"
                } else {
                    "Write an update and mention others with @"
                }
                .to_owned()
            }),
            marks,
            mentions,
            font_size: px(match tag.as_str() {
                "h1" => 28.,
                "h2" => 24.,
                "h3" => 20.,
                _ => 14.,
            }),
            bold: tag.starts_with('h'),
            code: tag == "pre",
            rtl: composer::attribute(&format!("{tag}{attrs}"), "dir") == Some("rtl"),
            alignment,
            active: is_active && self.editor == key,
            disabled,
        };
        block.cursor_text().child(paragraph).into_any_element()
    }

    #[inline(never)]
    fn document_input(
        &self,
        key: &str,
        value: String,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use gpui_kit::Focusable;
        use gpui_kit::component::input as action;
        let focus_owner = cx.entity();
        let value_owner = focus_owner.clone();
        let focus_key = key.to_owned();
        let value_key = key.to_owned();
        let generation = self.drafts[key].id;
        let pointer_key = key.to_owned();
        let control_input = self
            .controls
            .get(key)
            .map(|control| &control.input)
            .unwrap_or(&self.input);
        let mut input = div()
            .id(Self::composer_control_id("input-state", key))
            .test_support()
            .accessibility_id(Self::composer_control_id("updates-input", key))
            .role(gpui_kit::Role::MultilineTextInput)
            .aria_label(if self.document_editable.is_some() {
                "Document content"
            } else if self.drafts[key].parent_id.is_some() {
                "Write a reply"
            } else {
                "Write an update"
            })
            .aria_value(value)
            .track_focus(&control_input.read(cx).focus_handle(cx))
            .key_context("Input")
            .cursor_text()
            .relative()
            .w_full()
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(move |view, event: &gpui_kit::MouseDownEvent, window, cx| {
                    if window.default_prevented() {
                        return;
                    }
                    if !view.activate_rendered_composer(&pointer_key, Some(generation), window, cx)
                    {
                        return;
                    }
                    let Some(position) = view.document_point(&pointer_key, event.position, cx)
                    else {
                        return;
                    };
                    view.select_document_position(position, event.modifiers.shift, window, cx);
                    view.session.request_virtual_keyboard(window);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|view, event, window, cx| view.editor_key(event, window, cx)))
            .on_a11y_action(gpui_kit::AccessibleAction::Focus, move |_, window, cx| {
                focus_owner.update(cx, |view, cx| {
                    if !view.writing && view.can_write() {
                        if !view.activate_rendered_composer(
                            &focus_key,
                            Some(generation),
                            window,
                            cx,
                        ) {
                            return;
                        }
                        view.input.update(cx, |input, cx| input.focus(window, cx));
                    }
                });
            })
            .on_a11y_action(
                gpui_kit::AccessibleAction::SetValue,
                move |data, window, cx| {
                    if let Some(gpui_kit::accesskit::ActionData::Value(value)) = data {
                        value_owner.update(cx, |view, cx| {
                            if !view.writing && view.can_write() {
                                if !view.activate_rendered_composer(
                                    &value_key,
                                    Some(generation),
                                    window,
                                    cx,
                                ) {
                                    return;
                                }
                                view.replace_editor_value(value, window, cx);
                            }
                        });
                    }
                },
            );
        macro_rules! command {
            ($action:ty,$key:literal,$secondary:expr,$shift:expr) => {
                input = input.on_action(cx.listener(|view, _: &$action, window, cx| {
                    view.editor_action($key, $secondary, $shift, window, cx)
                }));
            };
        }
        command!(action::MoveLeft, "left", false, false);
        command!(action::MoveRight, "right", false, false);
        command!(action::MoveUp, "up", false, false);
        command!(action::MoveDown, "down", false, false);
        command!(action::MoveHome, "home", false, false);
        command!(action::MoveEnd, "end", false, false);
        command!(action::MoveToStart, "home", true, false);
        command!(action::MoveToEnd, "end", true, false);
        command!(action::MoveToStartOfLine, "home", false, false);
        command!(action::MoveToEndOfLine, "end", false, false);
        command!(action::MoveToPreviousWord, "left", true, false);
        command!(action::MoveToNextWord, "right", true, false);
        command!(action::IndentInline, "tab", false, false);
        command!(action::OutdentInline, "tab", false, true);
        command!(gpui_kit::base::actions::SelectLeft, "left", false, true);
        command!(gpui_kit::base::actions::SelectRight, "right", false, true);
        command!(gpui_kit::base::actions::SelectUp, "up", false, true);
        command!(gpui_kit::base::actions::SelectDown, "down", false, true);
        command!(action::SelectToStart, "home", true, true);
        command!(action::SelectToEnd, "end", true, true);
        command!(action::SelectToStartOfLine, "home", false, true);
        command!(action::SelectToEndOfLine, "end", false, true);
        command!(action::SelectToPreviousWordStart, "left", true, true);
        command!(action::SelectToNextWordEnd, "right", true, true);
        command!(action::SelectAll, "a", true, false);
        command!(action::Undo, "z", true, false);
        command!(action::Redo, "y", true, false);
        command!(action::Copy, "c", true, false);
        command!(action::Cut, "x", true, false);
        command!(action::Paste, "v", true, false);
        command!(action::Backspace, "backspace", false, false);
        command!(action::Delete, "delete", false, false);
        command!(action::DeleteToPreviousWordStart, "backspace", true, false);
        command!(action::DeleteToNextWordEnd, "delete", true, false);
        input = input.on_action(cx.listener(|view, action: &action::Enter, window, cx| {
            if !view.input_focused(window, cx) || view.native_composing(window, cx) {
                cx.propagate();
                return;
            }
            if action.shift
                || view.drafts[&view.editor].document.as_ref().is_some_and(
                    |doc| matches!(doc.active_node(),structured::Node::Text{tag,..}if tag=="pre"),
                )
            {
                view.editor_action("enter", false, true, window, cx);
            }
        }));
        input.child(body).into_any_element()
    }

    /// Native text services belong to the retained editor, even when scrolling
    /// or the keyboard clips the active paragraph out of the painted viewport.
    fn retained_document_input(&self, cx: &mut Context<Self>) -> AnyElement {
        let measure_owner = cx.entity();
        let input_owner = measure_owner.clone();
        canvas(
            move |_, window, cx| {
                let view = measure_owner.read(cx);
                if view.reveal_caret.get()
                    && view.input_focused(window, cx)
                    && view
                        .drafts
                        .get(&view.editor)
                        .is_some_and(|draft| draft.document.is_some())
                {
                    view.reveal_caret.set(false);
                    let owner = measure_owner.clone();
                    window.on_next_frame(move |window, cx| {
                        owner.update(cx, |view, cx| {
                            if !view.input_focused(window, cx) {
                                return;
                            }
                            let caret = if let Some((_, head)) = view.editor_selection {
                                view.block_geometries
                                    .get(&head.block)
                                    .map(|geometry| geometry.caret(head.offset))
                            } else {
                                let input = view.input.read(cx);
                                let selection = input.selected_range();
                                view.editor_geometry.as_ref().map(|geometry| {
                                    geometry.caret(if input.is_selection_reversed() {
                                        selection.start
                                    } else {
                                        selection.end
                                    })
                                })
                            };
                            let Some(caret) = caret else {
                                view.reveal_caret.set(true);
                                return;
                            };
                            let viewport = view.scroll.bounds();
                            if viewport.size.height <= px(0.) {
                                view.reveal_caret.set(true);
                                return;
                            }
                            let delta = if caret.bottom() > viewport.bottom() - px(4.) {
                                caret.bottom() - viewport.bottom() + px(4.)
                            } else if caret.top() < viewport.top() + px(4.) {
                                caret.top() - viewport.top() - px(4.)
                            } else {
                                px(0.)
                            };
                            if delta != px(0.) {
                                let mut offset = view.scroll.offset();
                                offset.y = (offset.y - delta)
                                    .max(-view.scroll.max_offset().y)
                                    .min(px(0.));
                                view.scroll.set_offset(offset);
                                cx.notify();
                            }
                        });
                    });
                }
            },
            move |bounds, _, window, cx| {
                let view = input_owner.read(cx);
                if !view.writing
                    && view.can_write()
                    && view.expanded
                    && view
                        .drafts
                        .get(&view.editor)
                        .is_some_and(|draft| draft.document.is_some())
                {
                    let focus = view.input.read(cx).focus_handle(cx);
                    window.handle_input(
                        &focus,
                        gpui_kit::ElementInputHandler::new(bounds, input_owner.clone()),
                        cx,
                    );
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
    #[inline(never)]
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn document_container(
        &self,
        key: &str,
        tag: &str,
        attrs: &str,
        children: &[structured::Node],
        active: Uuid,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if tag == "table" {
            let layout = structured::table_layout(children);
            let content = layout
                .cells
                .iter()
                .map(|cell| self.document_node(key, cell.node, active, disabled, cx))
                .collect();
            return table_surface(&layout, content, cx);
        }
        let mut content = Vec::with_capacity(children.len());
        if matches!(tag, "ul" | "ol") {
            let task =
                composer::attribute(&format!("{tag}{attrs}"), "data-type") == Some("taskList");
            for (index, child) in children.iter().enumerate() {
                content.push(
                    self.document_list_row(key, tag, task, index, child, active, disabled, cx),
                );
            }
        } else {
            for child in children {
                content.push(self.document_node(key, child, active, disabled, cx));
            }
        }
        self.document_container_box(tag, content, cx)
    }

    #[inline(never)]
    fn document_container_box(
        &self,
        tag: &str,
        children: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut container = div().flex().min_w_0().w_full();
        container = if tag == "tr" {
            container.flex_row().items_stretch()
        } else {
            container.flex_col()
        };
        if tag == "blockquote" {
            container = container
                .border_l_2()
                .border_color(cx.theme().border)
                .pl_3();
        }
        container.children(children).into_any_element()
    }

    #[inline(never)]
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn document_list_row(
        &self,
        key: &str,
        tag: &str,
        task: bool,
        index: usize,
        child: &structured::Node,
        active: Uuid,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = self.document_node(key, child, active, disabled, cx);
        let marker = if task {
            let id = first_document_block(child).unwrap_or(active);
            let checked = matches!(child,structured::Node::Container{attrs,..}if composer::attribute(&format!("li{attrs}"),"data-checked")==Some("true"));
            self.document_task(key, id, checked, disabled, cx)
        } else {
            self.document_list_marker(tag, index)
        };
        self.document_list_row_box(marker, content)
    }

    #[inline(never)]
    fn document_list_row_box(&self, marker: AnyElement, content: AnyElement) -> AnyElement {
        div()
            .flex()
            .gap_2()
            .w_full()
            .min_w_0()
            .child(marker)
            .child(content)
            .into_any_element()
    }

    #[inline(never)]
    fn document_list_marker(&self, tag: &str, index: usize) -> AnyElement {
        div()
            .min_w(px(22.))
            .text_right()
            .child(if tag == "ol" {
                format!("{}.", index + 1)
            } else {
                "•".into()
            })
            .into_any_element()
    }

    #[inline(never)]
    fn document_task(
        &self,
        key: &str,
        id: Uuid,
        checked: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let generation = self.drafts[key].id;
        let key = key.to_owned();
        Button::new(SharedString::from(format!("updates-task-{id}")))
            .ghost()
            .small()
            .label(if checked { "☑" } else { "☐" })
            .accessibility_label("Toggle checklist task")
            .selected(checked)
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.activate_rendered_composer(&key, Some(generation), window, cx) {
                    return;
                }
                view.remember(None, cx);
                if let Some(draft) = view.drafts.get_mut(&view.editor)
                    && let Some(document) = &mut draft.document
                {
                    document.toggle_task(id);
                    draft.accepted_source = None;
                    draft.accepted_format = None;
                }
                view.persist(cx);
                cx.notify();
            }))
            .into_any_element()
    }

    #[inline(never)]
    fn document_atom(&self, key: &str, source: &str, cx: &mut Context<Self>) -> AnyElement {
        if let Some(id) =
            composer::attribute(source, "data-reference-attachment").and_then(|id| id.parse().ok())
        {
            self.document_media(key, source, id, cx)
        } else if source.starts_with("<hr") {
            div()
                .h(px(1.))
                .my_2()
                .w_full()
                .bg(cx.theme().border)
                .into_any_element()
        } else {
            TextView::html(
                SharedString::from(format!("updates-atom-{}", source.len())),
                source.to_owned(),
            )
            .into_any_element()
        }
    }

    #[inline(never)]
    fn document_media(
        &self,
        key: &str,
        source: &str,
        id: Uuid,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pending = self
            .drafts
            .get(key)
            .and_then(|draft| draft.attachments.iter().find(|file| file.id == id));
        let accepted = self.page.as_ref().and_then(|page| {
            page.posts
                .iter()
                .flat_map(|post| &post.files)
                .find(|file| file.id == id)
        });
        let (name, size) = if let Some(file) = pending {
            (file.name.clone(), file.size)
        } else if let Some(file) = accepted {
            (file.name.clone(), file.size)
        } else {
            (
                composer::attribute(source, "alt")
                    .unwrap_or("Attached file")
                    .to_owned(),
                0,
            )
        };
        let width = composer::attribute(source, "width")
            .and_then(|width| width.parse::<u16>().ok())
            .unwrap_or(480)
            .clamp(160, 1200);
        let disabled = self.writing || !self.can_write();
        let generation = self.drafts[key].id;
        let mut media = div()
            .id(SharedString::from(format!("updates-media-{id}")))
            .test_support()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .w_full()
            .my_2();
        if let Some(Some((image, ratio))) = self
            .media_images
            .get(&id)
            .filter(|_| pending.is_none_or(|file| file.selected.is_some()))
        {
            let pointer_key = key.to_owned();
            let keyboard_key = key.to_owned();
            let touch_key = key.to_owned();
            let touch_owner = cx.entity();
            let displayed_width = Rc::new(std::cell::Cell::new(width));
            let pointer_width = displayed_width.clone();
            let touch_width = displayed_width.clone();
            let measured_width = displayed_width.clone();
            let touch = canvas(
                |bounds, window, _| window.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
                move |_, hitbox, window, _| {
                    let owner = touch_owner.clone();
                    let key = touch_key.clone();
                    let width = touch_width.clone();
                    window.on_mouse_event(
                        move |event: &gpui_kit::TouchDragEvent, phase, window, cx| {
                            if !phase.bubble() {
                                return;
                            }
                            owner.update(cx, |view, cx| {
                                if disabled
                                    || !view
                                        .drafts
                                        .get(&key)
                                        .is_some_and(|draft| draft.id == generation)
                                {
                                    return;
                                }
                                if event.phase == gpui_kit::TouchPhase::Started {
                                    if window.default_prevented() || !hitbox.is_hovered(window) {
                                        return;
                                    }
                                    if view.editor != key {
                                        view.activate_control(&key, window, cx);
                                    }
                                    view.remember(None, cx);
                                    view.media_resizing = Some(MediaResize {
                                        key: key.clone(),
                                        generation,
                                        file: id,
                                        start: event.start_position.x,
                                        width: width.get(),
                                        touch: true,
                                    });
                                }
                                let Some(resize) = view.media_resizing.clone().filter(|resize| {
                                    resize.touch
                                        && resize.key == key
                                        && resize.generation == generation
                                        && resize.file == id
                                        && resize.start == event.start_position.x
                                }) else {
                                    return;
                                };
                                window.prevent_default();
                                cx.stop_propagation();
                                if matches!(
                                    event.phase,
                                    gpui_kit::TouchPhase::Moved | gpui_kit::TouchPhase::Ended
                                ) {
                                    let next = (f32::from(resize.width)
                                        + f32::from(event.position.x - resize.start))
                                    .round()
                                    .clamp(160., 1200.)
                                        as u16;
                                    view.resize_media(id, next, false, cx);
                                }
                                if matches!(
                                    event.phase,
                                    gpui_kit::TouchPhase::Ended | gpui_kit::TouchPhase::Cancelled
                                ) {
                                    view.media_resizing = None;
                                }
                            });
                        },
                    );
                },
            )
            .absolute()
            .inset_0();
            let handle = Button::new(SharedString::from(format!("updates-resize-media-{id}")))
                .ghost()
                .size(px(14.))
                .p_0()
                .border_2()
                .border_color(gpui_kit::rgb(0xffffff))
                .rounded(px(3.))
                .bg(gpui_kit::rgb(0x0073ea))
                .accessibility_label(format!("Resize {name}"))
                .tooltip("Drag to resize image")
                .disabled(disabled)
                .absolute()
                .bottom(px(-5.))
                .right(px(-5.))
                .capture_any_mouse_down(cx.listener(
                    move |view, event: &gpui_kit::MouseDownEvent, window, cx| {
                        if event.button == gpui_kit::MouseButton::Left && !disabled {
                            if !view
                                .drafts
                                .get(&pointer_key)
                                .is_some_and(|draft| draft.id == generation)
                            {
                                return;
                            }
                            if view.editor != pointer_key {
                                view.activate_control(&pointer_key, window, cx);
                            }
                            view.remember(None, cx);
                            view.media_resizing = Some(MediaResize {
                                key: pointer_key.clone(),
                                generation,
                                file: id,
                                start: event.position.x,
                                width: pointer_width.get(),
                                touch: false,
                            });
                            window.prevent_default();
                        }
                    },
                ))
                .on_key_down(cx.listener(
                    move |view, event: &gpui_kit::KeyDownEvent, window, cx| {
                        let next = match event.keystroke.key.as_str() {
                            "left" => width.saturating_sub(20),
                            "right" => width.saturating_add(20),
                            _ => return,
                        };
                        if !view
                            .drafts
                            .get(&keyboard_key)
                            .is_some_and(|draft| draft.id == generation)
                        {
                            return;
                        }
                        if view.editor != keyboard_key {
                            view.activate_control(&keyboard_key, window, cx);
                        }
                        view.resize_media(id, next, true, cx);
                        cx.stop_propagation();
                        window.prevent_default();
                    },
                ))
                .child(touch);
            media = media.child(
                div()
                    .id(SharedString::from(format!("updates-media-image-{id}")))
                    .test_support()
                    .relative()
                    .w(px(f32::from(width)))
                    .max_w_full()
                    .aspect_ratio(*ratio)
                    .on_prepaint(move |bounds, _, _| {
                        measured_width
                            .set(f32::from(bounds.size.width).round().clamp(160., 1200.) as u16)
                    })
                    .child(
                        gpui_kit::img(image.clone())
                            .w_full()
                            .h_full()
                            .object_fit(gpui_kit::ObjectFit::Contain)
                            .rounded_lg(),
                    )
                    .child(handle),
            );
        } else if self.media_tasks.contains_key(&id) {
            media = media.child(Spinner::new());
        }
        if let Some(file) = accepted.filter(|f| !f.content_type.starts_with("image/")) {
            media = media.child(self.accepted_document(file, cx));
        }
        let size = if size == 0 {
            String::new()
        } else if size < 1024 {
            format!("{size} B")
        } else if size < 1024 * 1024 {
            format!("{:.1} KB", size as f64 / 1024.)
        } else {
            format!("{:.1} MB", size as f64 / (1024. * 1024.))
        };
        let remove_key = key.to_owned();
        media
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(paperclip(16.))
                    .child(div().min_w_0().text_sm().child(name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(size),
                    )
                    .child(
                        Button::new(SharedString::from(format!("updates-remove-file-{id}")))
                            .ghost()
                            .small()
                            .label("×")
                            .accessibility_label(format!("Remove {name}"))
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if !view
                                    .drafts
                                    .get(&remove_key)
                                    .is_some_and(|draft| draft.id == generation)
                                {
                                    return;
                                }
                                if view.editor != remove_key {
                                    view.activate_control(&remove_key, window, cx);
                                }
                                view.remove_media(id, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn media_resize_events(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let owner = owner.clone();
                let release = owner.clone();
                window.on_mouse_event(move |event: &gpui_kit::MouseMoveEvent, phase, _, cx| {
                    if !phase.bubble() || !event.dragging() {
                        return;
                    }
                    owner.update(cx, |view, cx| {
                        if let Some(resize) =
                            view.media_resizing.clone().filter(|resize| !resize.touch)
                        {
                            if view.editor != resize.key
                                || !view
                                    .drafts
                                    .get(&resize.key)
                                    .is_some_and(|draft| draft.id == resize.generation)
                            {
                                view.media_resizing = None;
                                return;
                            }
                            let width = (f32::from(resize.width)
                                + f32::from(event.position.x - resize.start))
                            .round()
                            .clamp(160., 1200.) as u16;
                            view.resize_media(resize.file, width, false, cx);
                        }
                    });
                });
                window.on_mouse_event(move |event: &gpui_kit::MouseUpEvent, phase, _, cx| {
                    if phase.bubble() && event.button == gpui_kit::MouseButton::Left {
                        release.update(cx, |view, _| {
                            if view
                                .media_resizing
                                .as_ref()
                                .is_some_and(|resize| !resize.touch)
                            {
                                view.media_resizing = None;
                            }
                        });
                    }
                });
            },
        )
        .size(px(0.))
        .into_any_element()
    }

    // These type-erased boundaries keep the shared debug renderer within the
    // native activity thread's stack budget, including the collapsed branch.
    #[inline(never)]
    fn composer_submit(
        &self,
        key: &str,
        draft: Option<&Draft>,
        rich: bool,
        label: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scheduled = draft.is_some_and(|draft| draft.scheduled_at.is_some());
        let reply = label == "Reply" || key.contains("reply-");
        let send_label = if scheduled {
            if reply {
                "Schedule reply"
            } else {
                "Schedule update"
            }
        } else {
            label
        };
        let generation = draft.map(|draft| draft.id);
        let key = key.to_owned();
        self.command_button(
            &key,
            "updates-submit",
            Button::new(Self::composer_control_id("updates-submit", &key)),
            cx,
        )
        .map(|button| {
            if rich {
                button
                    .primary()
                    .bg(gpui_kit::rgb(0x0073ea))
                    .text_color(gpui_kit::rgb(0xffffff))
            } else {
                button.ghost()
            }
        })
        .when(rich, |button| button.label(send_label.to_owned()))
        .when(!rich, |button| {
            button.child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child(if scheduled { send_label } else { "Update" }),
            )
        })
        .accessibility_label(if rich || scheduled {
            send_label.to_owned()
        } else {
            "Update".to_owned()
        })
        .when(!rich, |button| {
            button
                .h(px(44.))
                .px(px(14.))
                .py(px(10.))
                .text_size(px(16.))
                .font_weight(FontWeight::BOLD)
        })
        .loading(self.writing)
        .disabled(
            disabled
                || self.native_preview(&key)
                || self.conflict
                || draft.is_none_or(|draft| {
                    (!rich && !draft.has_text() && !self.has_files(draft))
                        || draft.attachments.iter().any(|file| file.selected.is_none())
                }),
        )
        .on_click(cx.listener(move |view, _, window, cx| {
            if !view.activate_command(&key, generation, "updates-submit", window, cx) {
                return;
            }
            view.submit(window, cx)
        }))
        .into_any_element()
    }

    #[inline(never)]
    fn composer_schedule_toggle(
        &self,
        key: &str,
        reply: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key_owned = key.to_owned();
        let generation = self.drafts.get(key).map(|draft| draft.id);
        Button::new(Self::composer_control_id("updates-schedule-summary", key))
            .ghost()
            .small()
            .w(px(24.))
            .p_0()
            .child(Icon::new(gpui_kit::assets::IconName::ChevronDown).size(px(16.)))
            .accessibility_label(if reply {
                "Schedule reply"
            } else {
                "Schedule update"
            })
            .tooltip(if reply {
                "Schedule reply"
            } else {
                "Schedule update"
            })
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.activate_rendered_composer(&key_owned, generation, window, cx) {
                    return;
                }
                view.schedule_menu = if view.schedule_menu.as_deref() == Some(key_owned.as_str()) {
                    None
                } else {
                    Some(key_owned.clone())
                };
                cx.notify();
            }))
            .into_any_element()
    }

    #[inline(never)]
    fn composer_schedule_menu(&self, key: &str, cx: &mut Context<Self>) -> AnyElement {
        let personal = self.session.user_presentation();
        let morning = crate::groups::hour_caption("09:00", &personal);
        let key_owned = key.to_owned();
        let mut menu = div()
            .id(Self::composer_control_id("updates-schedule-menu", key))
            .test_support()
            .role(gpui_kit::Role::Menu)
            .aria_label("Schedule")
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .px(px(16.))
            .pb(px(8.));
        menu = menu.child(
            Button::new("updates-schedule-tomorrow")
                .ghost()
                .label(format!("Tomorrow at {morning} (browser local)"))
                .disabled(self.writing)
                .on_click(
                    cx.listener(|view, _, window, cx| view.schedule_preset(false, window, cx)),
                ),
        );
        menu = menu.child(
            Button::new("updates-schedule-monday")
                .ghost()
                .label(format!("Monday at {morning} (browser local)"))
                .disabled(self.writing)
                .on_click(
                    cx.listener(|view, _, window, cx| view.schedule_preset(true, window, cx)),
                ),
        );
        menu = menu.child(
            Button::new("updates-schedule-custom")
                .ghost()
                .label("Custom time")
                .disabled(self.writing)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_schedule_custom(&key_owned, window, cx)
                })),
        );
        menu.into_any_element()
    }

    #[inline(never)]
    fn composer_schedule_custom(
        &self,
        key: &str,
        reply: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key_owned = key.to_owned();
        let label = if reply {
            "Schedule reply"
        } else {
            "Schedule update"
        };
        div()
            .id(Self::composer_control_id(
                "updates-schedule-custom-panel",
                key,
            ))
            .test_support()
            .flex()
            .flex_col()
            .gap_1()
            .px(px(16.))
            .pb(px(10.))
            .child(div().text_size(px(12.)).child("Send at"))
            .child(
                div()
                    .id(Self::composer_control_id("updates-schedule-time", key))
                    .test_support()
                    .aria_label("Scheduled date and time")
                    .child(
                        DatePicker::new(&self.schedule_time)
                            .placeholder("Select date and time")
                            .disabled(disabled)
                            .w_full()
                            .when(!self.desktop, |picker| picker.large()),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(cx.theme().muted_foreground)
                    .child("Enter a future date and time in your device’s time zone."),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new(Self::composer_control_id("updates-schedule-confirm", key))
                            .label(label)
                            .disabled(
                                disabled
                                    || self.schedule_time.read(cx).date_time().start().is_none(),
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.confirm_schedule_custom(&key_owned, window, cx)
                            })),
                    )
                    .child(
                        Button::new(Self::composer_control_id("updates-schedule-cancel", key))
                            .label("Cancel")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.schedule_custom = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn composer_schedule_status(
        &self,
        key: &str,
        draft: &Draft,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let when = draft.scheduled_at.as_deref().unwrap_or_default();
        let formatted = display_scheduled_time(&self.session, when);
        let key_owned = key.to_owned();
        let change_key = key.to_owned();
        div()
            .id(Self::composer_control_id("updates-scheduled-at", key))
            .test_support()
            .role(gpui_kit::Role::Status)
            .aria_label(format!("Send at {formatted}."))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px(px(16.))
            .pb(px(8.))
            .text_size(px(12.))
            .child(format!("Send at {formatted}."))
            .child(
                Button::new(Self::composer_control_id("updates-schedule-change", key))
                    .ghost()
                    .small()
                    .label("Change time")
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_schedule_custom(&change_key, window, cx)
                    })),
            )
            .child(
                Button::new(Self::composer_control_id("updates-schedule-now", key))
                    .ghost()
                    .small()
                    .label("Send now instead")
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(draft) = view.drafts.get_mut(&key_owned) {
                            draft.scheduled_at = None;
                        }
                        view.schedule_menu = None;
                        view.schedule_custom = None;
                        view.error = None;
                        view.persist(cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn composer_cancel(&self, key: &str, rich: bool, cx: &mut Context<Self>) -> AnyElement {
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let key = key.to_owned();
        self.command_button(
            &key,
            "updates-cancel",
            Button::new(Self::composer_control_id("updates-cancel", &key)),
            cx,
        )
        .ghost()
        .when(rich, |button| button.label("Cancel"))
        .when(!rich, |button| {
            button.child(
                div()
                    .text_size(px(30.))
                    .text_color(cx.theme().muted_foreground)
                    .child("×"),
            )
        })
        .when(!rich, |button| {
            button.w(px(56.)).h(px(56.)).p_0().text_size(px(30.))
        })
        .accessibility_label("Close without posting")
        .disabled(self.writing)
        .on_click(cx.listener(move |view, _, window, cx| {
            if !view.activate_command(&key, generation, "updates-cancel", window, cx) {
                return;
            }
            if view
                .scheduled_edit
                .as_ref()
                .is_some_and(|edit| edit.key == key)
            {
                view.cancel_scheduled_edit(window, cx);
            } else if !rich || view.drafts.get(&key).is_some_and(|draft| draft.editing) {
                view.cancel_editor(window, cx);
            } else {
                cx.notify();
            }
        }))
        .into_any_element()
    }

    #[inline(never)]
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn composer_surface(
        &self,
        key: &str,
        id: SharedString,
        rich: bool,
        root: bool,
        reply: bool,
        focus: Option<FocusHandle>,
        focused: bool,
        children: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let surface = div()
            .id(id)
            .test_support()
            .flex()
            .flex_col()
            .w_full()
            .when_some(focus, |surface, focus| surface.track_focus(&focus))
            .when(rich && self._drop_events.is_some(), |surface| {
                let key = key.to_owned();
                let targets = self.drop_targets.clone();
                surface.relative().child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            targets
                                .borrow_mut()
                                .insert(key, bounds.intersect(&window.content_mask().bounds));
                        },
                    )
                    .absolute()
                    .size_full(),
                )
            });
        #[cfg(target_os = "windows")]
        let surface = surface.when(rich, |surface| {
            let key = key.to_owned();
            surface.on_drop(cx.listener(
                move |view, files: &gpui_kit::ExternalPaths, window, cx| {
                    let selected =
                        crate::session::native_selected_files(files.paths().to_vec(), cx);
                    view.drop_attachments(&key, selected, window, cx);
                },
            ))
        });
        surface
            .when(rich, |surface| {
                surface
                    .p_0()
                    .gap_0()
                    .mt(px(if root { 4. } else if reply { 0. } else { 10. }))
                    .mb(px(if root { 16. } else if reply { 0. } else { 28. }))
                    .border_1()
                    .border_color(if focused { gpui_kit::rgb(0x0073ea).into() } else { cx.theme().border })
                    .rounded_lg()
            })
            .when(!rich, |surface| {
                surface.p_0().gap_0().flex_1().min_h_0().font_family("Open Sans")
            })
            .capture_action(cx.listener(|view, _: &gpui_kit::component::input::Undo, window, cx| {
                if view.rich_presentation() && view.expanded && !view.writing && view.input_focused(window,cx) {
                    view.restore_history(false, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::component::input::Redo, window, cx| {
                if view.rich_presentation() && view.expanded && !view.writing && view.input_focused(window,cx) {
                    view.restore_history(true, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(
                |view, action: &gpui_kit::component::input::Enter, window, cx| {
                    if !view.expanded
                        || view.writing
                        || !view.input_focused(window,cx)
                        || action.shift
                        || view.link_range.is_some()
                        || view.native_composing(window,cx)
                    {
                        return;
                    }
                    if view.rich_presentation() && view.mention_query.is_some() {
                        let candidates = view.mention_candidates();
                        if let Some(person) = candidates.get(view.mention_index.min(candidates.len().saturating_sub(1))) {
                            view.choose_mention(person.clone(), window, cx);
                            cx.stop_propagation();
                        }
                    } else if action.secondary {
                        view.submit(window,cx);
                        cx.stop_propagation();
                        window.prevent_default();
                    } else if view.rich_presentation() {
                        let code = view.drafts.get(&view.editor).and_then(|draft| draft.document.as_ref())
                            .is_some_and(|document| matches!(document.active_node(), structured::Node::Text { tag, .. } if tag == "pre"));
                        if !code {
                            view.split_block(window, cx);
                            cx.stop_propagation();
                        }
                    }
                },
            ))
            .capture_action(cx.listener(|view, _: &gpui_kit::component::input::Backspace, window, cx| {
                if view.rich_presentation() && !view.writing && view.expanded && view.input_focused(window,cx) && view.backspace_block(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::component::input::IndentInline, window, cx| {
                if view.rich_presentation() && !view.writing && view.expanded && view.input_focused(window,cx) && view.tab_block(false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::component::input::OutdentInline, window, cx| {
                if view.rich_presentation() && !view.writing && view.expanded && view.input_focused(window,cx) && view.tab_block(true, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(
                cx.listener(|view, _: &gpui_kit::component::input::MoveDown, window, cx| {
                    if view.rich_presentation() && view.mention_query.is_some() && !view.writing && view.input_focused(window,cx) {
                        let count = view.mention_candidates().len();
                        if count > 0 {
                            view.mention_index = (view.mention_index + 1) % count;
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }
                }),
            )
            .capture_action(
                cx.listener(|view, _: &gpui_kit::component::input::MoveUp, window, cx| {
                    if view.rich_presentation() && view.mention_query.is_some() && !view.writing && view.input_focused(window,cx) {
                        let count = view.mention_candidates().len();
                        if count > 0 {
                            view.mention_index = (view.mention_index + count - 1) % count;
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }
                }),
            )
            .capture_action(
                cx.listener(|view, _: &gpui_kit::component::input::Escape, window, cx| {
                    if view.rich_presentation() && view.input_focused(window,cx) && view.mention_query.take().is_some() {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .capture_key_down(
                cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if !view.expanded || view.writing || !view.input_focused(window,cx) {
                        return;
                    }
                    let normalized_key = event.keystroke.key.to_lowercase();
                    let key = normalized_key.as_str();
                    if key=="enter" && view.native_composing(window,cx) {return;}
                    if key=="enter" && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
                        && !event.keystroke.modifiers.shift && !event.keystroke.modifiers.alt
                        && view.mention_query.is_none() && view.link_range.is_none() {
                        cx.stop_propagation();
                        window.prevent_default();
                        if !event.is_held { view.submit(window,cx); }
                        return;
                    }
                    if view.rich_presentation() && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
                        && matches!(key, "z" | "я" | "y") && view.link_range.is_none() {
                        view.restore_history(key == "y" || event.keystroke.modifiers.shift, window, cx);
                        cx.stop_propagation(); window.prevent_default(); return;
                    }
                    if view.rich_presentation() && view.mention_query.is_none() && view.link_range.is_none() {
                        if key == "tab" && view.tab_block(event.keystroke.modifiers.shift, window, cx) {
                            cx.stop_propagation(); window.prevent_default(); return;
                        }
                        if key == "backspace" && !event.keystroke.modifiers.control && !event.keystroke.modifiers.platform
                            && view.backspace_block(window, cx) {
                            cx.stop_propagation(); window.prevent_default(); return;
                        }
                        if key == "enter" && !event.keystroke.modifiers.shift {
                            let code=view.drafts.get(&view.editor).and_then(|draft|draft.document.as_ref()).is_some_and(|document|matches!(document.active_node(),structured::Node::Text {tag,..} if tag=="pre"));
                            if !code {view.split_block(window,cx);cx.stop_propagation();window.prevent_default();return;}
                        }
                    }
                    if view.rich_presentation() && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform) {
                        let kind = match key {
                            "b" => Some(MarkKind::Bold),
                            "i" => Some(MarkKind::Italic),
                            "u" => Some(MarkKind::Underline),
                            _ => None,
                        };
                        if let Some(kind) = kind {
                            view.format(kind, window, cx);
                            cx.stop_propagation();
                            window.prevent_default();
                            return;
                        }
                    }
                    if view.rich_presentation() && view.mention_query.is_some() {
                        let candidates = view.mention_candidates();
                        match key {
                            "down" if !candidates.is_empty() => {
                                view.mention_index = (view.mention_index + 1) % candidates.len();
                            }
                            "up" if !candidates.is_empty() => {
                                view.mention_index =
                                    (view.mention_index + candidates.len() - 1) % candidates.len();
                            }
                            "enter" if !candidates.is_empty() => view.choose_mention(
                                candidates[view.mention_index.min(candidates.len() - 1)].clone(),
                                window,
                                cx,
                            ),
                            "escape" => view.mention_query = None,
                            _ => return,
                        }
                        cx.stop_propagation();
                        window.prevent_default();
                        cx.notify();
                    }
                }),
            )
            .children(children)
            .into_any_element()
    }

    #[inline(never)]
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn composer_body(
        &self,
        key: &str,
        draft: Option<&Draft>,
        rich: bool,
        collapsed: bool,
        label: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.native_preview(key) {
            let retained = draft.is_some_and(Draft::retained);
            let notice = if retained {
                "Your rich native draft is retained unchanged. Use the rich editor to edit the accepted update visually; the native draft is not copied there."
            } else {
                "This update contains rich content. Open the rich editor to edit it without losing formatting, images or checklist tasks."
            };
            div()
                .id(Self::composer_control_id("updates-rich-preview", key))
                .test_support()
                .mx(px(16.))
                .mt(px(4.))
                .mb(px(6.))
                .font_family("Open Sans")
                .text_size(px(16.))
                .line_height(gpui_kit::relative(1.5))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .id(Self::composer_control_id("updates-rich-notice", key))
                        .test_support()
                        .aria_label(notice)
                        .text_size(px(14.))
                        .text_color(cx.theme().muted_foreground)
                        .child(notice),
                )
                .when_some(
                    draft.and_then(|draft| {
                        self.page
                            .as_ref()?
                            .posts
                            .iter()
                            .find(|post| post.id == draft.id)
                    }),
                    |body, post| {
                        body.child(self.accepted_body(
                            Self::composer_control_id("updates-rich-preview-body", key),
                            post,
                            true,
                            cx,
                        ))
                    },
                )
                .into_any_element()
        } else if collapsed {
            let reply =
                draft.is_some_and(|draft| draft.parent_id.is_some()) || key.contains("reply-");
            let placeholder = if reply {
                "Write a reply and mention others with @"
            } else {
                "Write an update and mention others with @"
            };
            let generation = draft.map(|draft| draft.id);
            let key = key.to_owned();
            Button::new(Self::composer_control_id("updates-write", &key))
                .ghost()
                .accessibility_label(placeholder)
                .child(div().w_full().text_left().child(placeholder))
                .w_full()
                .h(px(if reply { 54. } else { 52. }))
                .px(px(if reply { 16. } else { 12. }))
                .justify_start()
                .text_left()
                .text_color(cx.theme().muted_foreground)
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.activate_rendered_composer(&key, generation, window, cx);
                }))
                .into_any_element()
        } else if let Some(document) = draft.and_then(|draft| draft.document.as_ref()) {
            let body = div()
                .id(Self::composer_control_id("updates-document", key))
                .test_support()
                .flex()
                .flex_col()
                .w_full()
                .gap_0()
                .min_h(px(if key.contains("reply-") { 92. } else { 110. }))
                .p(px(if key.contains("reply-") { 16. } else { 12. }))
                .children(
                    document
                        .nodes
                        .iter()
                        .map(|node| self.document_node(key, node, document.active, disabled, cx)),
                )
                .into_any_element();
            self.document_input(key, self.document_value(key, cx), body, cx)
        } else {
            let control_input = self
                .controls
                .get(key)
                .map(|control| &control.input)
                .unwrap_or(&self.input);
            let input = Textarea::new(control_input)
                .accessibility_id(Self::composer_control_id("updates-input", key))
                .aria_label(if label == "Reply" {
                    "Write a reply"
                } else {
                    "Write an update"
                })
                .w_full()
                .token(|context, _, cx| {
                    div()
                        .px_1()
                        .rounded_sm()
                        .text_color(cx.theme().primary)
                        .bg(cx.theme().muted)
                        .child(context.token().label().clone())
                })
                .appearance(false)
                .when(rich, |input| {
                    input
                        .p(px(12.))
                        .min_h(px(110.))
                        .text_size(px(14.))
                        .line_height(gpui_kit::relative(1.5))
                })
                .when(!rich, |input| input.text_size(px(16.)).p_0())
                .disabled(disabled);
            if rich {
                input.into_any_element()
            } else {
                div()
                    .mx(px(16.))
                    .mt(px(4.))
                    .mb(px(6.))
                    .min_w_0()
                    .child(input)
                    .into_any_element()
            }
        }
    }

    #[inline(never)]
    fn composer_link(&self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .items_center()
            .child(
                Input::new(&self.link)
                    .accessibility_id("updates-link-url")
                    .aria_label("Link URL")
                    .flex_1(),
            )
            .child(
                Button::new("updates-link-insert")
                    .small()
                    .label("Insert link")
                    .disabled(disabled)
                    .on_click(cx.listener(|view, _, window, cx| view.insert_link(window, cx))),
            )
            .child(
                Button::new("updates-link-remove")
                    .small()
                    .label("Remove link")
                    .disabled(disabled)
                    .on_click(cx.listener(|view, _, window, cx| view.remove_link(window, cx))),
            )
            .child(
                Button::new("updates-link-cancel")
                    .small()
                    .ghost()
                    .label("Cancel")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.link_range = None;
                        view.input.update(cx, |input, cx| input.focus(window, cx));
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn composer_mentions(&self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let candidates = self.mention_candidates();
        let mut list = div()
            .id("updates-mention-options")
            .test_support()
            .role(gpui_kit::Role::ListBox)
            .aria_label("Mention suggestions")
            .flex()
            .flex_col()
            .p_1()
            .border_1()
            .border_color(cx.theme().border)
            .rounded_lg()
            .bg(cx.theme().popover);
        if candidates.is_empty() {
            let empty = if self.rich_presentation() {
                "No matching people or teams".to_owned()
            } else if self.page.as_ref().is_none_or(|page| {
                !page.mention_targets.iter().any(|target| {
                    target.can_mention
                        && !matches!(target.kind.as_str(), "imported" | "imported_team")
                })
            }) {
                "No people or teams are available to mention.".to_owned()
            } else {
                format!(
                    "No people or teams match \"{}\".",
                    self.mention_query
                        .as_ref()
                        .map_or("", |(_, query)| query.as_str())
                )
            };
            list = list.child(
                div()
                    .p_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(empty),
            );
        }
        for (position, person) in candidates.into_iter().enumerate() {
            let id = person.id.clone();
            let label = if self.rich_presentation() {
                person.label.clone()
            } else {
                self.mention_label(&person)
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("updates-mention-option-{id}")))
                    .role(gpui_kit::Role::ListBoxOption)
                    .aria_selected(position == self.mention_index)
                    .child(
                        Button::new(SharedString::from(format!("updates-mention-{id}")))
                            .ghost()
                            .label(label)
                            .when(person.kind == "team", |button| {
                                button.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Team"),
                                )
                            })
                            .selected(position == self.mention_index)
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.choose_mention(person.clone(), window, cx)
                            })),
                    ),
            );
        }
        list.when(!self.rich_presentation(), |list| {
            list.max_h(px(300.)).overflow_y_scroll()
        })
        .into_any_element()
    }

    #[inline(never)]
    fn composer_attachment(
        &self,
        key: &str,
        file: &PendingAttachment,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = file.id;
        let key = key.to_owned();
        let missing = file.selected.is_none();
        let row = div()
            .id(SharedString::from(format!("updates-pending-file-{id}")))
            .test_support()
            .aria_label(file.name.clone())
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .bg(cx.theme().muted)
            .rounded_lg()
            .child(paperclip(18.))
            .child(div().flex_1().min_w_0().text_sm().child(format!(
                "{} · {} bytes{}",
                file.name,
                file.size,
                if missing { " · Reselect file" } else { "" }
            )))
            .child(
                Button::new(SharedString::from(format!("updates-remove-file-{id}")))
                    .ghost()
                    .small()
                    .label("×")
                    .accessibility_label(format!("Remove {}", file.name))
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(draft) = view.drafts.get_mut(&key) {
                            draft.attachments.retain(|file| file.id != id);
                        }
                        view.persist(cx);
                        cx.notify();
                    })),
            );
        row.into_any_element()
    }

    #[inline(never)]
    fn composer_native_header(
        &self,
        key: &str,
        draft: Option<&Draft>,
        label: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = self.composer_cancel(key, false, cx);
        let submit = self.composer_submit(key, draft, false, label, disabled, cx);
        let title = div()
            .flex_1()
            .text_center()
            .text_size(px(16.))
            .text_color(cx.theme().muted_foreground)
            .child(match label {
                "Reply" => "Reply",
                "Save" => "Edit update",
                _ => "Update",
            })
            .into_any_element();
        div()
            .flex()
            .items_center()
            .h(px(56.))
            .pl(px(4.))
            .pr(px(8.))
            .child(close)
            .child(title)
            .child(submit)
            .into_any_element()
    }

    #[inline(never)]
    fn composer_item_context(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = div()
            .font_weight(FontWeight::BOLD)
            .text_size(px(16.))
            .line_height(gpui_kit::relative(1.2))
            .child(self.item_title.clone())
            .into_any_element();
        let board = div()
            .text_size(px(13.))
            .line_height(gpui_kit::relative(1.2))
            .text_color(cx.theme().muted_foreground)
            .child(self.board_title.clone())
            .into_any_element();
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .mx(px(16.))
            .mb(px(8.))
            .px(px(12.))
            .py(px(9.))
            .border_l(px(8.2))
            .border_color(cx.theme().primary)
            .bg(cx.theme().muted)
            .rounded_lg()
            .child(title)
            .child(board)
            .into_any_element()
    }

    #[inline(never)]
    fn composer_toolbar_button(
        &self,
        key: &str,
        id: &'static str,
        label: &'static str,
        title: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        self.command_button(key, id, Button::new(Self::composer_control_id(id, key)), cx)
            .ghost()
            .small()
            .h(px(30.))
            .min_w(px(30.))
            .px(px(3.))
            .py(px(3.))
            .text_size(px(13.))
            .label(label)
            .accessibility_label(title)
            .disabled(disabled)
    }

    #[inline(never)]
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn composer_structure_button(
        &self,
        key: &str,
        command: &'static str,
        id: &'static str,
        label: &'static str,
        title: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = self.composer_toolbar_button(key, id, label, title, disabled, cx);
        let selected = self
            .drafts
            .get(key)
            .and_then(|draft| draft.document.as_ref())
            .is_some_and(|document| document.structure_active(command));
        // The mobile theme uses the toolbar surface for selected ghost
        // buttons too, so give active formatting its own contrasting fill.
        let button = if selected { button.primary() } else { button };
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let key = key.to_owned();
        button
            .tooltip(title)
            .selected(selected)
            .when(command != "line", |button| button.toggled(selected))
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.activate_rendered_composer(&key, generation, window, cx) {
                    return;
                }
                view.structure(command, window, cx)
            }))
            .into_any_element()
    }

    #[inline(never)]
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn composer_mark_button(
        &self,
        key: &str,
        draft: Option<&Draft>,
        id: &'static str,
        label: &'static str,
        title: &'static str,
        kind: MarkKind,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let control = self.controls.get(key);
        let range = control
            .map(|control| control.input.read(cx).selected_range())
            .unwrap_or(0..0);
        let marks = if self.editor == key {
            &self.active_marks
        } else {
            control
                .map(|control| &control.marks)
                .unwrap_or(&self.active_marks)
        };
        let selected = marks.contains(&kind)
            || draft.is_some_and(|draft| {
                !range.is_empty()
                    && draft.marks.iter().any(|mark| {
                        mark.kind == kind && mark.start <= range.start && mark.end >= range.end
                    })
            });
        let button = self.composer_toolbar_button(key, id, label, title, disabled, cx);
        let button = if selected { button.primary() } else { button };
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let key = key.to_owned();
        button
            .tooltip(title)
            .selected(selected)
            .toggled(selected)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.activate_rendered_composer(&key, generation, window, cx) {
                    return;
                }
                view.format(kind.clone(), window, cx)
            }))
            .into_any_element()
    }

    #[inline(never)]
    fn composer_color(&self, key: &str, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        if disabled || !self.controls.contains_key(key) {
            self.composer_toolbar_button(key, "updates-color-disabled", "A", "Text color", true, cx)
                .into_any_element()
        } else {
            ColorPicker::new(&self.controls[key].color)
                .label("A")
                .accessibility_label("Text color")
                .into_any_element()
        }
    }

    #[inline(never)]
    fn composer_size(&self, key: &str, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let button = self.composer_toolbar_button(
            key,
            "updates-format-size",
            "Size",
            "Text size",
            disabled,
            cx,
        );
        let key = key.to_owned();
        button
            .dropdown_menu(move |mut menu, _, _| {
                for (label, size) in [("Small", 12), ("Normal", 16), ("Large", 20), ("Huge", 28)] {
                    let owner = owner.clone();
                    let key = key.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |view, cx| {
                            if !view.activate_rendered_composer(&key, generation, window, cx) {
                                return;
                            }
                            view.format(MarkKind::Size(size), window, cx)
                        });
                    }));
                }
                menu
            })
            .into_any_element()
    }

    #[inline(never)]
    fn composer_alignment(
        &self,
        key: &str,
        draft: Option<&Draft>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let alignment = draft
            .and_then(|draft| draft.document.as_ref())
            .and_then(|document| match document.active_node() {
                structured::Node::Text { attrs, .. } => {
                    composer::attribute(&format!("p{attrs}"), "style").map(str::to_owned)
                }
                _ => None,
            })
            .unwrap_or_default();
        let alignment = alignment.replace(' ', "");
        let label = if alignment.contains("text-align:center") {
            "Center"
        } else if alignment.contains("text-align:right") {
            "Right"
        } else {
            "Left"
        };
        let button = self.composer_toolbar_button(
            key,
            "updates-format-alignment",
            label,
            "Align text",
            disabled,
            cx,
        );
        let key = key.to_owned();
        button
            .dropdown_menu(move |mut menu, _, _| {
                for (label, command) in [("Left", "left"), ("Center", "center"), ("Right", "right")]
                {
                    let owner = owner.clone();
                    let key = key.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |view, cx| {
                            if !view.activate_rendered_composer(&key, generation, window, cx) {
                                return;
                            }
                            view.structure(command, window, cx)
                        });
                    }));
                }
                menu
            })
            .into_any_element()
    }

    #[inline(never)]
    fn composer_link_button(
        &self,
        key: &str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let button =
            self.composer_toolbar_button(key, "updates-format-link", "Link", "Link", disabled, cx);
        let key = key.to_owned();
        button
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.activate_command(&key, generation, "updates-format-link", window, cx) {
                    return;
                }
                let mut range = view.input.read(cx).selected_range();
                let mut url = String::new();
                for mark in &view.drafts[&key].marks {
                    if let MarkKind::Link(href) = &mark.kind
                        && mark.start <= range.start
                        && range.start < mark.end
                    {
                        url = href.clone();
                        if range.is_empty() {
                            range = mark.start..mark.end;
                        }
                        break;
                    }
                }
                view.link_range = Some(range);
                view.link.update(cx, |input, cx| {
                    input.set_value(url, window, cx);
                    input.focus(window, cx);
                });
                cx.notify();
            }))
            .into_any_element()
    }

    #[inline(never)]
    fn composer_toolbar(
        &self,
        key: &str,
        draft: Option<&Draft>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut controls = Vec::new();
        controls.push(self.composer_structure_button(
            key,
            "heading",
            "updates-format-heading",
            "Aa",
            "Format / heading",
            disabled,
            cx,
        ));
        for (id, title, label, kind) in [
            ("updates-format-bold", "Bold (Ctrl+B)", "B", MarkKind::Bold),
            (
                "updates-format-italic",
                "Italic (Ctrl+I)",
                "I",
                MarkKind::Italic,
            ),
            (
                "updates-format-underline",
                "Underline (Ctrl+U)",
                "U",
                MarkKind::Underline,
            ),
            (
                "updates-format-strike",
                "Strikethrough",
                "S",
                MarkKind::Strike,
            ),
        ] {
            controls
                .push(self.composer_mark_button(key, draft, id, label, title, kind, disabled, cx));
        }
        controls.push(self.composer_color(key, disabled, cx));
        controls.push(self.composer_size(key, disabled, cx));
        for (command, id, label, title) in [
            ("ordered", "updates-format-ordered", "1.", "Numbered list"),
            ("bullet", "updates-format-bullet", "•", "Bullet list"),
            ("table", "updates-format-table", "Table", "Table"),
        ] {
            controls
                .push(self.composer_structure_button(key, command, id, label, title, disabled, cx));
        }
        controls.push(self.composer_link_button(key, disabled, cx));
        controls.push(self.composer_alignment(key, draft, disabled, cx));
        for (command, id, label, title) in [
            ("line", "updates-format-line", "—", "Line"),
            (
                "direction",
                "updates-format-direction",
                "⇆",
                "Change direction",
            ),
            ("checklist", "updates-format-checklist", "☑", "Checklist"),
            ("code", "updates-format-code", "</>", "Code block"),
        ] {
            controls
                .push(self.composer_structure_button(key, command, id, label, title, disabled, cx));
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(1.))
            .p(px(5.))
            .bg(cx.theme().muted)
            .children(controls)
            .into_any_element()
    }

    fn composer_control_id(id: &'static str, key: &str) -> SharedString {
        if matches!(key, "new" | "rich-new") {
            id.into()
        } else {
            format!("{key}-{id}").into()
        }
    }

    #[inline(never)]
    fn composer_attach(
        &self,
        key: &str,
        rich: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let key = key.to_owned();
        self.command_button(
            &key,
            "updates-attach",
            Button::new(Self::composer_control_id("updates-attach", &key)),
            cx,
        )
        .ghost()
        .when(!rich, |button| button.w(px(48.)).h(px(44.)).p_0())
        .child(paperclip(if rich { 18. } else { 24. }))
        .accessibility_label("Attach files")
        .loading(self.picking)
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, window, cx| {
            if !view.activate_command(&key, generation, "updates-attach", window, cx) {
                return;
            }
            view.pick_attachments(window, cx);
        }))
        .into_any_element()
    }

    #[inline(never)]
    fn composer_formatting(
        &self,
        key: &str,
        rich: bool,
        collapsed: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let formatting = if self.editor == key {
            self.show_formatting
        } else {
            self.controls
                .get(key)
                .is_some_and(|control| control.formatting)
        };
        let key = key.to_owned();
        self.command_button(
            &key,
            "updates-formatting",
            Button::new(Self::composer_control_id("updates-formatting", &key)),
            cx,
        )
        .ghost()
        .when(rich, |button| button.label("Aa"))
        .when(!rich, |button| {
            button.child(div().text_size(px(20.)).child("Aa"))
        })
        .when(!rich, |button| {
            button.w(px(48.)).h(px(44.)).p_0().text_size(px(20.))
        })
        .accessibility_label(if rich {
            "Text formatting"
        } else {
            "Open rich editor"
        })
        .selected(formatting && !collapsed)
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, window, cx| {
            if !view.activate_command(&key, generation, "updates-formatting", window, cx) {
                return;
            }
            if !rich {
                view.request_rich(window, cx);
                return;
            }
            let show = collapsed || !formatting;
            view.expanded = true;
            view.show_formatting = show;
            cx.notify();
        }))
        .into_any_element()
    }

    #[inline(never)]
    fn composer_mention(
        &self,
        key: &str,
        rich: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let key = key.to_owned();
        self.command_button(
            &key,
            "updates-mention",
            Button::new(Self::composer_control_id("updates-mention", &key)),
            cx,
        )
        .ghost()
        .when(rich, |button| button.label("@"))
        .when(!rich, |button| {
            button.child(div().text_size(px(24.)).child("@"))
        })
        .when(!rich, |button| {
            button.w(px(48.)).h(px(44.)).p_0().text_size(px(24.))
        })
        .accessibility_label("Mention")
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, window, cx| {
            if !view.activate_rendered_composer(&key, generation, window, cx) {
                return;
            }
            view.input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.replace("@", window, cx);
            });
            if let Some(draft) = view.drafts.get_mut(&view.editor) {
                draft.body = view.input.read(cx).value().to_string();
            }
            view.update_mention_query(cx);
            view.persist(cx);
            cx.notify();
        }))
        .into_any_element()
    }

    #[inline(never)]
    fn composer_emoji(&self, key: &str, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let generation = self.drafts.get(key).map(|draft| draft.id);
        let key = key.to_owned();
        self.command_button(
            &key,
            "updates-emoji",
            Button::new(Self::composer_control_id("updates-emoji", &key)),
            cx,
        )
        .ghost()
        .child(quick_emoji_icon())
        .accessibility_label("Add emoji")
        .disabled(disabled)
        .dropdown_menu(move |mut menu, _, _| {
            for (symbol, label) in [
                ("👍", "Thumbs up"),
                ("👏", "Clap"),
                ("🙏", "Thanks"),
                ("❤️", "Heart"),
                ("😃", "Smile"),
                ("✅", "Done"),
            ] {
                let owner = owner.clone();
                let key = key.clone();
                menu = menu.item(PopupMenuItem::new(format!("{symbol} {label}")).on_click(
                    move |_, window, cx| {
                        let _ = owner.update(cx, |view, cx| {
                            if !view.activate_rendered_composer(&key, generation, window, cx) {
                                return;
                            }
                            view.input.update(cx, |input, cx| {
                                input.focus(window, cx);
                                input.replace(symbol, window, cx);
                            });
                        });
                    },
                ));
            }
            menu
        })
        .into_any_element()
    }

    #[inline(never)]
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn composer_footer(
        &self,
        key: &str,
        draft: Option<&Draft>,
        rich: bool,
        collapsed: bool,
        label: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mention = self.composer_mention(key, rich, disabled, cx);
        let scheduled_edit = self
            .scheduled_edit
            .as_ref()
            .is_some_and(|edit| edit.key == key);
        let attach = self.composer_attach(key, rich, disabled || scheduled_edit, cx);
        let formatting = self.composer_formatting(key, rich, collapsed, disabled, cx);
        let preview = self.native_preview(key);
        let schedulable = draft.is_some_and(|draft| !draft.editing) && !preview;
        let reply = label == "Reply" || key.contains("reply-");
        let mut tools = div()
            .flex()
            .items_center()
            .gap_1()
            .when(rich, |tools| tools.min_h(px(48.)).p(px(8.)).gap(px(6.)))
            .when(!preview, |tools| tools.child(mention));
        if rich {
            tools = tools
                .child(attach)
                .child(self.composer_emoji(key, disabled, cx))
                .child(formatting)
                .child(div().flex_1());
            if !collapsed {
                if draft.is_some_and(|draft| draft.editing || draft.parent_id.is_some())
                    || key.contains("reply-")
                {
                    tools = tools.child(self.composer_cancel(key, true, cx));
                }
                tools = tools.child(self.composer_submit(key, draft, true, label, disabled, cx));
                if schedulable {
                    tools = tools.child(self.composer_schedule_toggle(key, reply, disabled, cx));
                }
            }
        } else {
            tools = tools
                .mx(px(16.))
                .mb(px(16.))
                .child(div().flex_1())
                .child(formatting);
            if !preview {
                tools = tools.child(attach);
            }
            if schedulable {
                tools = tools.child(self.composer_schedule_toggle(key, reply, disabled, cx));
            }
        }
        tools.into_any_element()
    }

    #[inline(never)]
    fn composer_recovery(
        &self,
        key: &str,
        draft: &Draft,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let generation = draft.id;
        let key = key.to_owned();
        let remove_key = key.clone();
        let names = draft
            .attachments
            .iter()
            .filter(|file| file.selected.is_none())
            .map(|file| file.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .text_sm()
            .text_color(cx.theme().danger)
            .child(format!(
                "Pending attachments: {names}. Select them again before saving."
            ))
            .child(
                Button::new(SharedString::from(format!("{key}-updates-reselect-files")))
                    .ghost()
                    .small()
                    .label("Select file")
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.activate_rendered_composer(&key, Some(generation), window, cx) {
                            return;
                        }
                        view.pick_attachments(window, cx);
                    })),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "{remove_key}-updates-remove-pending"
                )))
                .ghost()
                .small()
                .label("Remove from draft")
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view
                        .drafts
                        .get(&remove_key)
                        .is_some_and(|draft| draft.id == generation)
                    {
                        return;
                    }
                    if view.editor != remove_key {
                        view.activate_control(&remove_key, window, cx);
                    }
                    view.remember(None, cx);
                    if let Some(draft) = view.drafts.get_mut(&view.editor) {
                        if let Some(document) = &mut draft.document {
                            for id in draft.attachments.iter().map(|file| file.id) {
                                while document.remove_media(id) {}
                            }
                        }
                        draft.attachments.clear();
                        draft.accepted_source = None;
                        draft.accepted_format = None;
                    }
                    view.persist(cx);
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn composer(&self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rich = self.rich_presentation();
        let disabled = self.writing || self.picking || self.pending_rich || !self.can_write();
        let control = self.controls.get(key);
        let active = self.editor == key;
        let expanded = if active {
            self.expanded
        } else {
            control.is_some_and(|control| control.expanded)
        };
        let formatting = if active {
            self.show_formatting
        } else {
            control.is_some_and(|control| control.formatting)
        };
        let draft = self.drafts.get(key);
        let reply = key.contains("reply-")
            || draft.is_some_and(|draft| draft.parent_id.is_some() && !draft.editing);
        let focused = control.is_some_and(|control| {
            control.scope.contains_focused(window, cx)
                || control.input.read(cx).focus_handle(cx).is_focused(window)
        });
        let collapsed = rich
            && if reply {
                !focused && draft.is_none_or(|draft| !draft.retained())
            } else {
                !expanded
            };
        let label = if draft.is_some_and(|draft| draft.editing) {
            "Save"
        } else if draft.is_some_and(|draft| draft.parent_id.is_some()) {
            "Reply"
        } else {
            "Update"
        };
        let mut children = Vec::new();
        if !rich {
            children.push(self.composer_native_header(key, draft, label, disabled, cx));
            children.push(self.composer_item_context(cx));
        }
        if rich && formatting && !collapsed {
            children.push(self.composer_toolbar(key, draft, disabled, cx));
        }
        if active && self.link_range.is_some() && !collapsed {
            children.push(self.composer_link(disabled, cx));
        }
        children.push(self.composer_body(key, draft, rich, collapsed, label, disabled, cx));
        if active && self.mention_query.is_some() && !collapsed {
            children.push(self.composer_mentions(disabled, cx));
        }
        if let Some(draft) = draft.filter(|_| !collapsed) {
            for file in &draft.attachments {
                if !rich
                    || draft
                        .document
                        .as_ref()
                        .is_none_or(|document| !document.media_ids().contains(&file.id))
                {
                    children.push(self.composer_attachment(key, file, disabled, cx));
                }
            }
        }
        if !collapsed && active {
            children.push(self.media_resize_events(cx));
        }
        if !rich {
            children.push(div().flex_1().into_any_element());
        }
        if !reply || !collapsed {
            children.push(self.composer_footer(key, draft, rich, collapsed, label, disabled, cx));
        }
        if !collapsed && draft.is_some_and(|draft| !draft.editing) && !self.native_preview(key) {
            if self.schedule_menu.as_deref() == Some(key) {
                children.push(self.composer_schedule_menu(key, cx));
            }
            if self.schedule_custom.as_deref() == Some(key) {
                children.push(self.composer_schedule_custom(key, reply, disabled, cx));
            }
            if let Some(draft) = draft.filter(|draft| draft.scheduled_at.is_some()) {
                children.push(self.composer_schedule_status(key, draft, disabled, cx));
            }
        }
        if rich
            && !collapsed
            && let Some(draft) =
                draft.filter(|draft| draft.attachments.iter().any(|file| file.selected.is_none()))
        {
            children.push(self.composer_recovery(key, draft, disabled, cx));
        }
        if active && let (Some(upload), Some(draft)) = (&self.upload, draft) {
            children.push(self.upload_progress(draft, upload, cx));
        }
        self.composer_surface(
            key,
            Self::composer_control_id("updates-composer", key),
            rich,
            matches!(key, "new" | "rich-new"),
            reply,
            control.map(|control| control.scope.clone()),
            focused,
            children,
            cx,
        )
    }

    fn post_card(
        &self,
        post: &ConversationPost,
        children: Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = post.id;
        let is_reply = post.parent_id.is_some();
        let long_update = self.log_root.is_some() && self.log_clipped;
        let disabled = !self.can_write() || self.writing;
        let liked = post
            .reactions
            .iter()
            .find(|reaction| reaction.kind == "like");
        let selected = liked.is_some_and(|reaction| reaction.selected);
        let initials = post
            .author_name
            .split_whitespace()
            .take(2)
            .filter_map(|part| part.chars().next())
            .collect::<String>()
            .to_uppercase();
        let now = self
            .log_clock
            .map_or_else(crate::inbox::now_millis, |clock| clock.now());
        let time = crate::inbox::relative_time(Some(&post.created_at), now / 1000);
        let pin = post.pinned;
        let edit_post = post.clone();
        let delete_post = post.clone();
        let pin_post = post.clone();
        let owner = cx.weak_entity();
        let options = Button::new(SharedString::from(format!("update-options-{id}")))
            .ghost()
            .icon(gpui_kit::assets::IconName::Ellipsis)
            .accessibility_label("Update options")
            .disabled(disabled)
            .dropdown_menu(move |menu, _, _| {
                let edit_owner = owner.clone();
                let pin_owner = owner.clone();
                let delete_owner = owner.clone();
                let edit_post = edit_post.clone();
                let delete_post = delete_post.clone();
                let pin_post = pin_post.clone();
                menu.item(PopupMenuItem::new("Edit").on_click(move |_, window, cx| {
                    let _ = edit_owner.update(cx, |view, cx| {
                        view.open_editor(Some(edit_post.clone()), None, window, cx)
                    });
                }))
                .when(!is_reply, |menu| {
                    menu.item(
                        PopupMenuItem::new(if pin { "Unpin" } else { "Pin to top" }).on_click(
                            move |_, window, cx| {
                                let _ = pin_owner.update(cx, |view, cx| {
                                    view.change(
                                        pin_post.id,
                                        PostAction::Pin,
                                        !pin,
                                        None,
                                        window,
                                        cx,
                                    )
                                });
                            },
                        ),
                    )
                })
                .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                    let _ = delete_owner.update(cx, |view, cx| {
                        view.confirm_delete(delete_post.clone(), window, cx)
                    });
                }))
            });
        let reply_post = post.clone();
        let body = div()
            .id(SharedString::from(format!("update-{id}")))
            .test_support()
            .aria_label(format!("Update by {}", post.author_name))
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_2()
            .p_4()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(if self.rich_presentation() {
                px(8.)
            } else {
                px(22.)
            })
            .when(self.rich_presentation(), |card| card.p_0().gap_0())
            .when(is_reply && self.rich_presentation(), |card| {
                card.ml(px(48.))
                    .mr(px(16.))
                    .mt(px(8.))
                    .mb(px(18.))
                    .w_auto()
                    .border_0()
                    .bg(gpui_kit::transparent_black())
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(self.rich_presentation(), |header| {
                        header
                            .relative()
                            .px(px(if is_reply { 12. } else { 24. }))
                            .pt(px(if is_reply { 10. } else { 20. }))
                            .pb(px(if is_reply { 0. } else { 12. }))
                            .gap(px(10.))
                    })
                    .when(self.rich_presentation() && is_reply, |header| {
                        header.bg(cx.theme().muted).rounded_t_lg()
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(if self.rich_presentation() {
                                px(if is_reply { 26. } else { 30. })
                            } else {
                                px(48.)
                            })
                            .rounded_full()
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_sm()
                            .when(self.rich_presentation() && is_reply, |avatar| {
                                avatar.absolute().left(px(-34.)).top(px(6.))
                            })
                            .child(initials),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .when(self.rich_presentation(), |author| {
                                author.flex_row().items_baseline().gap(px(6.)).flex_wrap()
                            })
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .truncate()
                                    .when(self.rich_presentation(), |name| name.text_size(px(14.)))
                                    .child(post.author_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .when(self.rich_presentation(), |time| time.text_size(px(13.)))
                                    .text_color(cx.theme().muted_foreground)
                                    .flex()
                                    .items_baseline()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("update-time-{id}")))
                                            .test_support()
                                            .child(time)
                                            .when(!is_reply && self.rich_presentation(), |link| {
                                                link.role(gpui_kit::Role::Link)
                                                    .aria_label(format!(
                                                        "Open update from {}",
                                                        post.created_at
                                                    ))
                                                    .cursor_pointer()
                                                    .hover(|style| style.underline())
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.emit(UpdatesEvent::OpenPost(id));
                                                        cx.stop_propagation();
                                                    }))
                                            }),
                                    )
                                    .when(post.edited, |row| row.child(" · Edited"))
                                    .when(post.pinned, |row| row.child(" · Pinned")),
                            ),
                    )
                    .when(post.can_edit && self.log_root.is_none(), |header| {
                        header.child(options)
                    }),
            )
            .when(self.log_root.is_some(), |card| {
                card.child(
                    Button::new(SharedString::from(format!("activity-path-{id}")))
                        .ghost()
                        .small()
                        .label(self.log_path.clone())
                        .tooltip("Open update")
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(UpdatesEvent::OpenPost(id))),
                        ),
                )
            })
            .child(
                if self.rich_presentation()
                    && self.expanded
                    && self
                        .drafts
                        .get(&self.editor)
                        .is_some_and(|draft| draft.editing && draft.id == id)
                {
                    self.composer(&self.editor, window, cx)
                } else {
                    div()
                        .id(SharedString::from(format!("update-body-{id}")))
                        .test_support()
                        .min_w_0()
                        .when(!self.rich_presentation(), |content| {
                            content
                                .font_family("Open Sans")
                                .text_size(px(16.))
                                .line_height(gpui_kit::relative(1.5))
                        })
                        .when(self.rich_presentation(), |content| {
                            content
                                .px(px(if is_reply { 12. } else { 24. }))
                                .pt(px(if is_reply { 2. } else { 4. }))
                                .pb(px(if is_reply { 6. } else { 18. }))
                                .text_size(px(14.))
                                .line_height(gpui_kit::relative(1.5))
                        })
                        .when(self.rich_presentation() && is_reply, |content| {
                            content.bg(cx.theme().muted).rounded_b_lg()
                        })
                        .when(self.log_root.is_some() && !self.log_expanded, |d| {
                            d.max_h(px(250.)).overflow_hidden()
                        })
                        .child({
                            let body = self.accepted_body(
                                SharedString::from(format!("update-html-{id}")),
                                post,
                                !self.rich_presentation(),
                                cx,
                            );
                            if self.log_root.is_some() {
                                let owner = cx.weak_entity();
                                let clipped = self.log_clipped;
                                div()
                                    .relative()
                                    .flex_shrink_0()
                                    .child(body)
                                    .child(
                                        canvas(
                                            move |bounds, w, _| {
                                                let needed = bounds.size.height > px(250.);
                                                if needed != clipped {
                                                    w.on_next_frame(move |_, cx| {
                                                        _ = owner.update(cx, |view, cx| {
                                                            view.log_clipped = needed;
                                                            cx.notify();
                                                        });
                                                    });
                                                }
                                            },
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .into_any_element()
                            } else {
                                body
                            }
                        })
                        .into_any_element()
                },
            )
            .when(long_update, |card| {
                card.child(
                    Button::new(SharedString::from(format!("activity-expand-{id}")))
                        .ghost()
                        .small()
                        .label(if self.log_expanded {
                            "See less"
                        } else {
                            "… See more"
                        })
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.log_expanded = !view.log_expanded;
                            cx.notify();
                        })),
                )
            })
            .children(self.post_attachments(post, cx))
            .when(self.log_root.is_some() && post.reply_count > 0, |card| {
                card.child(
                    Button::new(SharedString::from(format!("activity-replies-{id}")))
                        .ghost()
                        .small()
                        .label(format!(
                            "{} {}",
                            post.reply_count,
                            if post.reply_count == 1 {
                                "reply"
                            } else {
                                "replies"
                            }
                        ))
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(UpdatesEvent::OpenPost(id))),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(self.reaction_chips(post, window, cx))
                    .child(self.seen_trigger(id, cx)),
            )
            .when(self.readers == Some(id), |card| {
                card.child(self.reader_list(id, cx))
            })
            .when(self.reaction_picker == Some(id), |card| {
                card.child(self.reaction_choices(post, cx))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_2()
                    .when(self.rich_presentation(), |footer| {
                        footer
                            .min_h(px(if is_reply { 32. } else { 48. }))
                            .px(px(if is_reply { 0. } else { 16. }))
                            .py(px(if is_reply { 3. } else { 4. }))
                            .gap(px(2.))
                    })
                    .when(self.rich_presentation() && is_reply, |footer| {
                        footer.border_0()
                    })
                    .when(!post.historical, |footer| {
                        footer.child(
                            div()
                                .id(SharedString::from(format!("like-trigger-{id}")))
                                .relative()
                                .when(self.rich_presentation() && !disabled, |el| {
                                    el.on_hover(cx.listener(move |view, over: &bool, w, cx| {
                                        if !w.last_input_was_touch() {
                                            view.hover_reactions(id, *over, cx)
                                        }
                                    }))
                                    .when(
                                        self.reaction_hover == Some(id)
                                            && self.reaction_picker.is_none(),
                                        |el| el.child(self.quick_reactions(post, cx)),
                                    )
                                })
                                .child(
                                    Button::new(SharedString::from(format!("update-like-{id}")))
                                        .ghost()
                                        .label("Like")
                                        .selected(selected)
                                        .disabled(disabled)
                                        .on_click(cx.listener(
                                            move |view,
                                                  event: &gpui_kit::ClickEvent,
                                                  window,
                                                  cx| {
                                                if view.log_root.is_none()
                                                    && (!view.desktop
                                                        || event.is_keyboard()
                                                        || window.last_input_was_touch())
                                                {
                                                    view.toggle_reactions(id, window, cx);
                                                } else {
                                                    view.change(
                                                        id,
                                                        PostAction::React,
                                                        !selected,
                                                        Some("like".into()),
                                                        window,
                                                        cx,
                                                    )
                                                }
                                            },
                                        )),
                                ),
                        )
                    })
                    .child(
                        Button::new(SharedString::from(format!("update-reply-{id}")))
                            .ghost()
                            .label("Reply")
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let root = reply_post.parent_id.unwrap_or(reply_post.id);
                                if !view.rich_presentation() {
                                    view.thread = Some(root);
                                    view.scroll.set_offset(Default::default());
                                }
                                view.open_editor(None, Some(root), window, cx);
                                if is_reply
                                    && view.rich_presentation()
                                    && !view.drafts[&view.editor].retained()
                                {
                                    let author = reply_post.author_id.to_string();
                                    if let Some(person) = view.page.as_ref().and_then(|page| {
                                        page.mention_targets
                                            .iter()
                                            .find(|target| {
                                                target.id == author
                                                    && target.can_mention
                                                    && target.kind == "person"
                                            })
                                            .cloned()
                                    }) {
                                        view.mention_query = Some((0, String::new()));
                                        view.choose_mention(person, window, cx);
                                    }
                                }
                            })),
                    ),
            );
        let linked = self.linked_post == Some(id)
            && self
                .linked
                .as_ref()
                .is_some_and(|linked| linked.target_post_id == id);
        let owner = cx.weak_entity();
        let reveal = self.linked_reveal;
        body.children(children)
            .when(linked, |body| {
                body.relative()
                    .track_focus(&self.linked_focus)
                    .aria_label(if is_reply {
                        "Linked reply"
                    } else {
                        "Linked update"
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("update-outline-{id}")))
                            .test_support()
                            .absolute()
                            // Absolute offsets start inside the card border.
                            .inset(px(if is_reply && self.rich_presentation() {
                                -4.
                            } else {
                                -5.
                            }))
                            .border_2()
                            .border_color(cx.theme().primary)
                            .rounded(px(10.)),
                    )
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                if !reveal {
                                    return;
                                }
                                window.on_next_frame(move |window, cx| {
                                    let _ = owner.update(cx, |view, cx| {
                                        if !view.linked_reveal || view.linked_post != Some(id) {
                                            return;
                                        }
                                        view.linked_reveal = false;
                                        let force = std::mem::take(&mut view.linked_reveal_force);
                                        // Live reads never steal a composer or modal's focus.
                                        if !force
                                            && view.controls.values().any(|control| {
                                                control.scope.contains_focused(window, cx)
                                            })
                                            || window.has_active_dialog(cx)
                                            || window.has_active_sheet(cx)
                                        {
                                            return;
                                        }
                                        let viewport = view.scroll.bounds();
                                        let offset = view.scroll.offset();
                                        view.scroll.set_offset(point(
                                            offset.x,
                                            offset.y + viewport.center().y - bounds.center().y,
                                        ));
                                        view.linked_focus.focus(window, cx);
                                        cx.notify();
                                    });
                                });
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
            })
            .into_any_element()
    }
}

impl Updates {
    // Keep the conversation scroll independent of the fixed composer and the
    // outer horizontal pager. All writes use the item's accepted revision.
    fn dont_miss_conversation(
        &self,
        root: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut surface = div()
            .id("dont-miss-thread")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .track_focus(&self.focus);
        let mut messages = div()
            .id("dont-miss-messages")
            .test_support()
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .track_scroll(&self.scroll)
            .border_t_1()
            .border_color(cx.theme().border);
        if let Some(error) = self.error.as_ref().or(self.linked_error.as_ref()) {
            messages = messages
                .child(div().text_color(cx.theme().danger).child(error.clone()))
                .child(
                    Button::new("dont-miss-retry-thread")
                        .label("Retry")
                        .disabled(self.loading || self.writing || self.linked_loading)
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.load(0, window, cx);
                            view.load_linked_update(window, cx);
                        })),
                );
        }
        let Some((page, post)) = self.page.as_ref().and_then(|page| {
            page.posts
                .iter()
                .find(|post| post.id == root && post.parent_id.is_none())
                .map(|post| (page, post))
        }) else {
            if self.loading || self.linked_loading {
                messages = messages.child("Loading conversation…");
            }
            return surface.child(messages);
        };
        let mut replies: Vec<_> = page
            .posts
            .iter()
            .filter(|reply| reply.parent_id == Some(root))
            .collect();
        replies.sort_by_key(|reply| (&reply.created_at, reply.id));
        let disabled = self.writing || self.loading || !self.can_write();
        for message in std::iter::once(post).chain(replies.iter().copied()) {
            let id = message.id;
            let time = crate::inbox::relative_time(
                Some(&message.created_at),
                crate::inbox::now_millis().div_euclid(1000),
            );
            let mut entry = div()
                .id(SharedString::from(format!("dont-miss-post-{id}")))
                .test_support()
                .flex()
                .flex_col()
                .py_3()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(message.author_name.clone()),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(time),
                        ),
                )
                .child(self.accepted_body(format!("dont-miss-body-{id}").into(), message, true, cx))
                .children(self.post_attachments(message, cx))
                .child(self.reaction_chips(message, window, cx));
            if !message.historical && self.can_write() {
                entry = entry.child(
                    Button::new(SharedString::from(format!("dont-miss-react-{id}")))
                        .ghost()
                        .label("React")
                        .disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.toggle_reactions(id, window, cx)
                        })),
                );
            }
            if self.reaction_picker == Some(id) {
                entry = entry.child(self.reaction_choices(message, cx));
            }
            messages = messages.child(entry);
        }
        if post.reply_count > replies.len() as u32 {
            messages = messages.child(
                Button::new("dont-miss-more-replies")
                    .ghost()
                    .label("More replies")
                    .disabled(
                        self.loading || self.writing || self.reply_requests.contains_key(&root),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.load_more_replies(root, window, cx)
                    })),
            );
        }
        surface = surface.child(messages);
        if !self.can_write() {
            return surface;
        }
        let draft = self.drafts.get(&self.editor);
        if self.journal.borrow().failed {
            surface =
                surface
                    .child(div().text_xs().text_color(cx.theme().danger).child(
                        "Your reply is retained here, but could not be saved on this device.",
                    ))
                    .child(
                        Button::new("dont-miss-retry-draft")
                            .label("Retry draft")
                            .on_click(cx.listener(|view, _, window, cx| {
                                if let Some(actor) = view.actor.take() {
                                    view.set_actor(actor, window, cx);
                                }
                            })),
                    );
        }
        if self.mention_query.is_some() {
            surface = surface.child(self.composer_mentions(disabled, cx));
        }
        let disabled = disabled || !self.journal.borrow().loaded;
        surface.child(
            div()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_1()
                .child(self.composer_body(&self.editor, draft, false, false, "Reply", disabled, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(self.composer_mention(&self.editor, false, disabled, cx))
                        .child(
                            Button::new("dont-miss-send")
                                .ghost()
                                .accessibility_label("Send reply")
                                .label("Send")
                                .h(px(44.))
                                .disabled(disabled || !draft.is_some_and(Draft::has_text))
                                .on_click(
                                    cx.listener(|view, _, window, cx| view.submit(window, cx)),
                                ),
                        ),
                ),
        )
    }
}

impl Render for Updates {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drop_targets.borrow_mut().clear();
        self.block_geometries.clear();
        if let Some(editable) = self.document_editable {
            let draft = self.drafts.get("document");
            let mut field = div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .child(self.composer_toolbar("document", draft, !editable, cx));
            if self.link_range.is_some() {
                field = field.child(self.composer_link(!editable, cx));
            }
            field = field.child(self.composer_body(
                "document",
                draft,
                true,
                false,
                "Document content",
                !editable,
                cx,
            ));
            if self.mention_query.is_some() {
                field = field.child(self.composer_mentions(!editable, cx));
            }
            let scope = self
                .controls
                .get("document")
                .map(|control| control.scope.clone());
            let focused = self.input_focused(window, cx);
            return self.composer_surface(
                "document",
                "doc-rich-editor".into(),
                true,
                false,
                false,
                scope,
                focused,
                vec![
                    field
                        .child(self.retained_document_input(cx))
                        .into_any_element(),
                ],
                cx,
            );
        }
        if let Some(root) = self.log_root {
            let mut card = div()
                .id(SharedString::from(format!("board-update-{root}")))
                .flex()
                .flex_col()
                .gap_2()
                .min_w_0()
                .w_full()
                .py_2()
                .on_key_down(
                    cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" && view.dismiss(window, cx) {
                            cx.stop_propagation();
                        }
                    }),
                );
            if let Some(post) = self
                .page
                .as_ref()
                .and_then(|page| page.posts.iter().find(|p| p.id == root))
            {
                let mut children = Vec::new();
                if self.can_write() {
                    children.push(self.composer(&format!("reply-{root}"), window, cx));
                }
                card = card.child(self.post_card(post, children, window, cx));
            }
            if let Some(error) = &self.error {
                card = card.child(div().text_color(cx.theme().danger).child(error.clone()));
            }
            return card
                .child(self.retained_document_input(cx))
                .into_any_element();
        }
        if let Some(root) = self.dont_miss_root {
            return self
                .dont_miss_conversation(root, window, cx)
                .into_any_element();
        }
        let mut feed = div().flex().flex_col().gap_4().min_w_0().w_full();
        if self.linked_post.is_some() {
            feed = feed.child(self.linked_status(cx));
        }
        if self.loading && self.page.is_none() {
            feed = feed.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_4()
                    .child(Spinner::new())
                    .child("Loading updates…"),
            );
        }
        if let Some(error) = &self.error {
            feed = feed.child(
                div()
                    .id("updates-error")
                    .test_support()
                    .aria_label(error.clone())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_color(cx.theme().danger).child(error.clone()))
                    .child(
                        Button::new("updates-retry")
                            .label("Refresh updates")
                            .disabled(self.loading || self.writing)
                            .on_click(cx.listener(|view, _, window, cx| view.load(0, window, cx))),
                    ),
            );
        }
        if self.scheduled_notice {
            feed = feed.child(
                div()
                    .id("updates-scheduled-notice")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label("Your message is scheduled.")
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child("Your message is scheduled.")
                    .child(
                        Button::new("updates-see-scheduled")
                            .label("See scheduled updates")
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(UpdatesEvent::OpenScheduled)),
                            ),
                    ),
            );
        }
        if self.conflict && self.page.is_some() {
            let latest = self.drafts.get(&self.editor).and_then(|draft| {
                self.page
                    .as_ref()?
                    .posts
                    .iter()
                    .find(|post| post.id == draft.id)
            });
            if let Some(latest) = latest {
                feed = feed.child(div().p_3().border_1().border_color(cx.theme().border)
                    .child("This update changed. Review the latest saved value; your draft is unchanged.")
                    .child(self.accepted_body("updates-conflict-latest".into(),latest,!self.rich_presentation(),cx))
                    .child(Button::new("updates-replace").label("Replace latest update with my draft")
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(draft) = view.drafts.get_mut(&view.editor) {
                                draft.revision = view.page.as_ref().unwrap().item_revision;
                                view.conflict = false; view.persist(cx); cx.notify();
                            }
                        }))));
            }
        }
        if let Some(draft) = self.drafts.get(&self.editor).filter(|draft| draft.editing)
            && self
                .page
                .as_ref()
                .is_some_and(|page| !page.posts.iter().any(|post| post.id == draft.id))
        {
            feed = feed.child(div().id("updates-missing-draft").test_support()
                    .aria_label("This update is no longer in the refreshed results. Your draft is retained; copy its text or cancel editing.")
                    .text_sm().text_color(cx.theme().muted_foreground)
                    .child("This update is no longer in the refreshed results. Your draft is retained; copy its text or cancel editing."));
        }
        if !self.desktop && !self.rich_mobile && self.expanded {
            return div()
                .id("item-updates")
                .relative()
                .when(composer::fonts_ready(cx), |surface| {
                    surface.font_family("Open Sans")
                })
                .test_support()
                .track_focus(&self.focus)
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .min_w_0()
                .on_key_down(
                    cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" && view.dismiss(window, cx) {
                            cx.stop_propagation();
                        }
                    }),
                )
                .child(feed)
                .child(self.composer(&self.editor, window, cx))
                .child(self.retained_document_input(cx))
                .into_any_element();
        }
        if self.rich_presentation() && self.can_write() {
            feed = feed.child(self.composer(self.root_editor(), window, cx));
        }
        if self.page.as_ref().is_some_and(|page| page.posts.is_empty()) {
            feed = feed.child(
                div()
                    .id("mobile-item-updates-empty")
                    .test_support()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .py_10()
                    .when(self.rich_presentation(), |empty| {
                        empty.child(
                            div()
                                .flex()
                                .gap_3()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    Icon::new(gpui_kit::assets::IconName::MessageSquare)
                                        .size(px(28.)),
                                )
                                .child(Icon::new(gpui_kit::assets::IconName::File).size(px(28.))),
                        )
                    })
                    .child(
                        div()
                            .id("mobile-item-updates-title")
                            .test_support()
                            .aria_label(if self.rich_presentation() {
                                "No updates yet"
                            } else {
                                UPDATES_EMPTY_TITLE
                            })
                            .font_weight(FontWeight::BOLD)
                            .text_lg()
                            .text_center()
                            .child(if self.rich_presentation() {
                                "No updates yet"
                            } else {
                                UPDATES_EMPTY_TITLE
                            }),
                    )
                    .when(!self.rich_presentation(), |empty| {
                        empty.child(
                            div()
                                .id("mobile-item-updates-body")
                                .test_support()
                                .aria_label(UPDATES_EMPTY_BODY)
                                .text_sm()
                                .text_center()
                                .text_color(cx.theme().muted_foreground)
                                .child(UPDATES_EMPTY_BODY),
                        )
                    }),
            );
        }
        if let Some(page) = &self.page {
            for post in page.posts.iter().filter(|post| {
                post.parent_id.is_none()
                    && self
                        .thread
                        .is_none_or(|root| self.rich_presentation() || post.id == root)
            }) {
                let mut children = Vec::new();
                if self.rich_presentation() || self.thread.is_some() {
                    let mut replies: Vec<_> = page
                        .posts
                        .iter()
                        .filter(|reply| reply.parent_id == Some(post.id))
                        .collect();
                    replies.sort_by(|left, right| {
                        left.created_at
                            .cmp(&right.created_at)
                            .then(left.id.cmp(&right.id))
                    });
                    let loaded = replies.len() as u32;
                    for reply in replies {
                        children.push(self.post_card(reply, Vec::new(), window, cx));
                    }
                    if post.reply_count > loaded {
                        let root = post.id;
                        let loading = self.reply_requests.contains_key(&root);
                        children.push(
                            div()
                                .ml(px(48.))
                                .mr(px(16.))
                                .mb(px(12.))
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "updates-more-replies-{root}"
                                    )))
                                    .ghost()
                                    .label(format!("Load more replies ({})", post.reply_count))
                                    .text_color(cx.theme().link)
                                    .loading(loading)
                                    .disabled(loading || self.writing || self.loading)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.load_more_replies(root, window, cx)
                                    })),
                                )
                                .into_any_element(),
                        );
                    }
                }
                if self.rich_presentation() && self.can_write() {
                    let key = format!(
                        "{}reply-{}",
                        if self.rich_mobile { "rich-" } else { "" },
                        post.id
                    );
                    let initials = self
                        .people
                        .iter()
                        .find(|person| Some(person.id) == self.actor)
                        .map(|person| {
                            person
                                .username
                                .split_whitespace()
                                .take(2)
                                .filter_map(|word| word.chars().next())
                                .collect::<String>()
                                .to_uppercase()
                        })
                        .unwrap_or_default();
                    children.push(
                        div()
                            .id(SharedString::from(format!("reply-composer-{}", post.id)))
                            .test_support()
                            .flex()
                            .gap(px(10.))
                            .px(px(16.))
                            .pt(px(4.))
                            .pb(px(16.))
                            .child(
                                div()
                                    .size(px(26.))
                                    .flex_shrink_0()
                                    .mt(px(6.))
                                    .rounded_full()
                                    .bg(cx.theme().muted)
                                    .text_center()
                                    .text_xs()
                                    .child(initials),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.composer(&key, window, cx)),
                            )
                            .into_any_element(),
                    );
                }
                if self.rich_presentation() {
                    feed = feed.child(self.post_card(post, children, window, cx));
                } else {
                    feed = feed.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .min_w_0()
                            .w_full()
                            .child(self.post_card(post, Vec::new(), window, cx))
                            .children(children),
                    );
                }
            }
            if page.has_more && (self.rich_presentation() || self.thread.is_none()) {
                let offset = page.offset + POST_PAGE_SIZE;
                feed = feed.child(
                    Button::new("updates-more")
                        .label("Load more updates")
                        .loading(self.loading)
                        .disabled(self.loading || self.writing)
                        .on_click(
                            cx.listener(move |view, _, window, cx| view.load(offset, window, cx)),
                        ),
                );
            }
        }
        let mut surface = div()
            .id("item-updates")
            .relative()
            .when(composer::fonts_ready(cx), |surface| {
                surface.font_family(if self.rich_presentation() {
                    "Figtree"
                } else {
                    "Open Sans"
                })
            })
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_2();
        surface = surface.on_key_down(cx.listener(
            |view, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && view.dismiss(window, cx) {
                    cx.stop_propagation();
                }
            },
        ));
        if !self.rich_presentation() && self.thread.is_some() {
            surface = surface.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("updates-thread-back")
                            .ghost()
                            .label("←")
                            .accessibility_label("Back to updates")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.thread = None;
                                view.cancel_editor(window, cx);
                            })),
                    )
                    .child(div().font_weight(FontWeight::BOLD).child("Replies")),
            );
        }
        surface = surface.child(
            div()
                .id("updates-scroll")
                .test_support()
                .flex_1()
                .min_h_0()
                // The linked card's outline extends four pixels past its
                // border. Give the scroll clip that space without moving or
                // narrowing the cards themselves.
                .mx(px(-4.))
                .px(px(4.))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(feed),
        );
        if self.journal.borrow().failed {
            surface = surface.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child("Your draft is retained here, but could not be saved on this device."),
            );
        }
        surface
            .child(self.retained_document_input(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{AutomationFuture, AutomationTransport};
    use crate::session::{BoardFuture, BoardTransport};
    use boardcraft_client::{
        AutomationCatalog, AutomationHistory, AutomationRule, ConversationReplies,
        SaveAutomationRule,
    };
    use gpui_kit::{
        AnyWindowHandle, Bounds, EntityInputHandler, TestAppContext, WindowBounds, WindowOptions,
        size,
        test::{TestQueryExt, TestWindowExt},
    };
    use std::collections::VecDeque;

    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0,
        0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44,
        0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f, 0x0f, 0, 2, 0x87, 1, 0x80, 0xeb,
        0x47, 0xba, 0x92, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    fn visit(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Updates>) {
        visit_with_session(cx, Session::unavailable())
    }

    fn visit_with_session(
        cx: &mut TestAppContext,
        session: Session,
    ) -> (AnyWindowHandle, Entity<Updates>) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(640.), px(700.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        let mut updates = Updates::new(
                            session,
                            Uuid::from_u128(1),
                            Uuid::from_u128(2),
                            window,
                            cx,
                        );
                        updates.desktop = true;
                        updates.page = Some(ConversationPage {
                            board_id: updates.board,
                            item_id: updates.item,
                            item_revision: 1,
                            total_count: 0,
                            offset: 0,
                            has_more: false,
                            can_write: true,
                            mention_targets: vec![PostMentionTarget {
                                id: Uuid::from_u128(3).to_string(),
                                label: "Alice".into(),
                                kind: "person".into(),
                                can_mention: true,
                            }],
                            posts: Vec::new(),
                        });
                        updates.set_context(
                            "Item".into(),
                            "Board".into(),
                            vec![DirectoryUser {
                                id: Uuid::from_u128(3),
                                username: "Alice".into(),
                                email: "alice@example.invalid".into(),
                                role: "Member".into(),
                                active: true,
                                teams: Vec::new(),
                            }],
                            cx,
                        );
                        updates.open_editor(None, None, window, cx);
                        updates
                    })
                },
            )
            .unwrap()
        })
    }

    #[gpui_kit::test]
    fn embedded_document_preserves_html_edits_and_has_no_conversation_journal(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::EntityInputHandler;
        let (window, updates) = visit(cx);
        let original = "<p>Plain <strong>bold</strong> &amp; text</p><p><em>second</em></p>";
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                *view = Updates::new_document(
                    view.session.clone(),
                    view.board,
                    view.item,
                    original.into(),
                    true,
                    window,
                    cx,
                );
                assert_eq!(view.document_html(), original);
                assert!(view.page.is_none());
                assert!(view.request.is_none());
                assert!(view.journal.borrow().wanted.is_none());
                view.focus_document(window, cx);
                view.replace_text_in_range(Some(0..5), "Edited ", window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let html = view.document_html();
                assert!(html.contains("Edited "), "{html}");
                assert!(html.contains("<strong>bold</strong>"), "{html}");
                assert!(html.contains("<em>second</em>"), "{html}");
                assert!(view.journal.borrow().wanted.is_none());
                view.set_document_editable(false, cx);
                view.replace_text_in_range(Some(0..6), "Blocked", window, cx);
                assert_eq!(view.document_html(), html);
            });
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn embedded_document_double_click_then_toolbar_formats_selected_word(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                *view = Updates::new_document(
                    view.session.clone(),
                    view.board,
                    view.item,
                    "<p>before sapphire after</p>".into(),
                    true,
                    window,
                    cx,
                );
            });
            window.render_frame(cx);
            let position = {
                let view = updates.read(cx);
                let geometry = view.block_geometries.values().next().unwrap();
                geometry.caret(10).center()
            };
            window.dispatch_event(
                gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
                    button: gpui_kit::MouseButton::Left,
                    position,
                    click_count: 2,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
                    button: gpui_kit::MouseButton::Left,
                    position,
                    click_count: 2,
                    ..Default::default()
                }),
                cx,
            );
            assert_eq!(updates.read(cx).input.read(cx).selected_range(), 7..15);
            {
                let view = updates.read(cx);
                let active = view.drafts["document"].document.as_ref().unwrap().active;
                let (anchor, head) = view
                    .editor_selection
                    .expect("word selection must survive command focus structurally");
                assert_eq!(anchor.block, active);
                assert_eq!(head.block, active);
                assert_eq!((anchor.offset, head.offset), (7, 15));
            }
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("updates-format-bold", "document"),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates.read(cx).document_html(),
                "<p>before <strong>sapphire</strong> after</p>"
            );
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("updates-format-bold", "document"),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            assert_eq!(
                updates.read(cx).document_html(),
                "<p>before sapphire after</p>"
            );
        })
        .unwrap();
    }

    const REPLY_ROOT: u128 = 100;

    fn use_tall_reply_window(cx: &mut TestAppContext, window: AnyWindowHandle) {
        cx.update_window(window, |_, window, cx| {
            window.resize(size(px(640.), px(30_000.)));
            window.bounds_changed(cx);
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn reply_post(id: u128, parent: Option<u128>, order: u32) -> ConversationPost {
        ConversationPost {
            id: Uuid::from_u128(id),
            parent_id: parent.map(Uuid::from_u128),
            author_id: Uuid::from_u128(3),
            author_name: "Alice".into(),
            body: format!("Reply {id}"),
            html: None,
            body_format: "markdown".into(),
            mention_ids: Vec::new(),
            files: Vec::new(),
            created_at: format!(
                "2026-12-13T{:02}:{:02}:{:02}Z",
                order / 3600,
                (order / 60) % 60,
                order % 60
            ),
            edited: false,
            pinned: false,
            reply_count: 0,
            can_edit: true,
            historical: false,
            reactions: Vec::new(),
        }
    }

    fn reply_root(reply_count: u32) -> ConversationPost {
        let mut post = reply_post(REPLY_ROOT, None, 0);
        post.body = "Root update".into();
        post.reply_count = reply_count;
        post
    }

    fn reply_page_with(
        board: Uuid,
        item: Uuid,
        revision: i64,
        reply_count: u32,
        loaded: u32,
    ) -> ConversationPage {
        let mut posts = vec![reply_root(reply_count)];
        for index in 0..loaded {
            posts.push(reply_post(1000 + index as u128, Some(REPLY_ROOT), index));
        }
        ConversationPage {
            board_id: board,
            item_id: item,
            item_revision: revision,
            total_count: 1,
            offset: 0,
            has_more: false,
            can_write: true,
            mention_targets: Vec::new(),
            posts,
        }
    }

    #[gpui_kit::test]
    fn activity_update_card_reuses_reply_like_seen_and_write_permissions(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        let post = reply_root(2);
        let root = post.id;
        let row = boardcraft_client::BoardLogEntry {
            revision: 7,
            item_name: "Deal".into(),
            group_name: "Qualified".into(),
            ..Default::default()
        };
        let mut page = boardcraft_client::BoardLogPage {
            actor_id: Uuid::from_u128(3),
            can_write: true,
            ..Default::default()
        };
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.board_log_card(&post, &row, &page, "CRM", window, cx)
            });
            window.render_frame(cx);
            assert!(window.try_find(format!("activity-path-{root}")).is_some());
            assert!(
                window
                    .try_find(format!("activity-replies-{root}"))
                    .is_some()
            );
            assert!(window.try_find(format!("seen-{root}")).is_some());
            assert_ne!(
                window.find(format!("update-like-{root}")).disabled(),
                Some(true)
            );
            window.click(format!("update-reply-{root}"), cx);
            window.render_frame(cx);
            let view = updates.read(cx);
            assert_eq!(view.drafts[&view.editor].parent_id, Some(root));
            page.can_write = false;
            updates.update(cx, |view, cx| {
                view.board_log_card(&post, &row, &page, "CRM", window, cx)
            });
            window.render_frame(cx);
            assert_eq!(
                window.find(format!("update-like-{root}")).disabled(),
                Some(true)
            );
            assert_eq!(
                window.find(format!("update-reply-{root}")).disabled(),
                Some(true)
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn dont_miss_thread_only_shows_the_selected_conversation_and_reply_control(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let root = Uuid::from_u128(REPLY_ROOT);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.desktop = false;
                view.actor = None;
                let mut page = reply_page_with(view.board, view.item, 3, 2, 1);
                page.posts.push(reply_post(444, None, 4));
                view.page = Some(page);
                view.journal.borrow_mut().loaded = true;
                view.use_dont_miss_thread(root, window, cx);
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.try_find(format!("dont-miss-post-{root}")).is_some());
            assert!(
                window
                    .try_find(format!("dont-miss-post-{}", Uuid::from_u128(1000)))
                    .is_some()
            );
            assert!(
                window
                    .try_find(format!("dont-miss-post-{}", Uuid::from_u128(444)))
                    .is_none()
            );
            assert!(window.try_find("dont-miss-more-replies").is_some());
            assert!(window.try_find("dont-miss-send").is_some());
            assert!(window.try_find("updates-thread-back").is_none());
            let view = updates.read(cx);
            assert_eq!(view.drafts[&view.editor].parent_id, Some(root));
        })
        .unwrap();
    }

    fn reply_slice(
        board: Uuid,
        item: Uuid,
        revision: i64,
        reply_count: u32,
        offset: u32,
        count: u32,
        reversed: bool,
    ) -> ConversationReplies {
        let mut posts: Vec<_> = (0..count)
            .map(|index| {
                let order = offset + index;
                reply_post(1000 + order as u128, Some(REPLY_ROOT), order)
            })
            .collect();
        if reversed {
            posts.reverse();
        }
        ConversationReplies {
            board_id: board,
            item_id: item,
            item_revision: revision,
            root_id: Uuid::from_u128(REPLY_ROOT),
            reply_count,
            offset,
            has_more: offset + count < reply_count,
            posts,
        }
    }

    struct RepliesTransport {
        conversation: RefCell<VecDeque<Result<ConversationPage, EditError>>>,
        replies: RefCell<VecDeque<Result<ConversationReplies, EditError>>>,
        reads: RefCell<Vec<(Uuid, u32)>>,
        gate: RefCell<Option<futures::channel::oneshot::Receiver<()>>>,
    }

    impl RepliesTransport {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                conversation: RefCell::new(VecDeque::new()),
                replies: RefCell::new(VecDeque::new()),
                reads: RefCell::new(Vec::new()),
                gate: RefCell::new(None),
            })
        }
    }

    impl AutomationTransport for RepliesTransport {
        fn catalog(&self, _: Uuid) -> AutomationFuture<AutomationCatalog> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn rules(&self, _: Uuid, _: bool, _: i64) -> AutomationFuture<Vec<AutomationRule>> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn history(
            &self,
            _: Uuid,
            _: Option<String>,
            _: i64,
        ) -> AutomationFuture<AutomationHistory> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn save(&self, _: Uuid, _: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_enabled(
            &self,
            _: Uuid,
            _: String,
            _: i64,
            _: bool,
        ) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_archived(
            &self,
            _: Uuid,
            _: String,
            _: i64,
            _: bool,
        ) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
    }

    impl BoardTransport for RepliesTransport {
        fn table(&self, _: Uuid) -> BoardFuture<boardcraft_client::MainTableRead> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn command(&self, _: Uuid, _: boardcraft_client::TableCommand) -> BoardFuture<()> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn recovery(
            &self,
            _: Uuid,
            _: boardcraft_client::RecoveryRequest,
        ) -> BoardFuture<boardcraft_client::ArchiveRead> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn name_for_retry(&self, _: Uuid, _: Uuid) -> BoardFuture<boardcraft_client::SavedItem> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn rename(
            &self,
            _: Uuid,
            _: Uuid,
            _: boardcraft_client::NameEdit,
        ) -> BoardFuture<boardcraft_client::SavedItem> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_status(&self, _: Uuid) -> BoardFuture<boardcraft_client::StatusTable> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_status(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: boardcraft_client::StatusEdit,
        ) -> BoardFuture<boardcraft_client::StatusCell> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_status_labels(
            &self,
            _: Uuid,
            _: Uuid,
        ) -> BoardFuture<boardcraft_client::StatusLabels> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn save_status_label(
            &self,
            _: Uuid,
            _: Uuid,
            _: String,
            _: boardcraft_client::StatusLabelEdit,
        ) -> BoardFuture<boardcraft_client::SavedStatusLabel> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_label_draft(&self, _: String) -> BoardFuture<Option<String>> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn update_label_draft(
            &self,
            _: String,
            _: Option<String>,
            _: Option<String>,
        ) -> BoardFuture<bool> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_conversation(&self, _: Uuid, _: Uuid, _: u32) -> BoardFuture<ConversationPage> {
            let result = self
                .conversation
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(EditError::Transport));
            Box::pin(async move { result })
        }
        fn read_conversation_replies(
            &self,
            _: Uuid,
            _: Uuid,
            root: Uuid,
            offset: u32,
        ) -> BoardFuture<ConversationReplies> {
            self.reads.borrow_mut().push((root, offset));
            let result = self
                .replies
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(EditError::Transport));
            let gate = self.gate.borrow_mut().take();
            Box::pin(async move {
                if let Some(gate) = gate {
                    let _ = gate.await;
                }
                result
            })
        }
    }

    #[gpui_kit::test]
    fn linked_update_centers_focus_once_and_leaves_active_composer_untouched(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let target = Uuid::from_u128(706);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let posts = (700..712)
                    .map(|id| ConversationPost {
                        id: Uuid::from_u128(id),
                        parent_id: None,
                        author_id: Uuid::from_u128(3),
                        author_name: "Alice".into(),
                        body: "A visible update with its ordinary controls.".into(),
                        html: None,
                        body_format: "markdown".into(),
                        mention_ids: Vec::new(),
                        files: Vec::new(),
                        created_at: "2026-12-13T00:00:00Z".into(),
                        edited: false,
                        pinned: false,
                        can_edit: true,
                        historical: false,
                        reactions: Vec::new(),
                        reply_count: 0,
                    })
                    .collect::<Vec<_>>();
                view.page.as_mut().unwrap().posts = posts.clone();
                view.page.as_mut().unwrap().total_count = 12;
                view.linked_post = Some(target);
                view.linked = Some(LinkedUpdate {
                    board_id: view.board,
                    item_id: view.item,
                    item_revision: 1,
                    target_post_id: target,
                    posts: vec![posts[6].clone()],
                });
                view.linked_reveal = true;
                view.focus.focus(window, cx);
                cx.notify();
            });
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            let bounds = window.find(format!("update-{target}")).bounds();
            let outline = window.find(format!("update-outline-{target}")).bounds();
            let clip = window.find("updates-scroll").bounds();
            assert!(outline.left() >= clip.left());
            assert!(outline.right() <= clip.right());
            assert_eq!(outline.left(), bounds.left() - px(4.));
            assert_eq!(outline.right(), bounds.right() + px(4.));
            assert!(
                (f32::from(bounds.center().y - updates.read(cx).scroll.bounds().center().y)).abs()
                    <= 1.
            );
            assert_eq!(
                window.find(format!("update-{target}")).focused(),
                Some(true)
            );
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(Default::default());
                view.input.update(cx, |input, cx| input.focus(window, cx));
                view.linked_reveal = true;
                cx.notify();
            });
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            assert!(updates.read(cx).input_focused(window, cx));
            assert_eq!(updates.read(cx).scroll.offset(), point(px(0.), px(0.)));
            assert!(!updates.read(cx).linked_reveal);
            // The explicit Show update control can reveal again after a skipped automatic focus.
            window.click("updates-linked-show", cx);
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            assert_eq!(
                window.find(format!("update-{target}")).focused(),
                Some(true)
            );
            let bounds = window.find(format!("update-{target}")).bounds();
            assert!(
                (f32::from(bounds.center().y - updates.read(cx).scroll.bounds().center().y)).abs()
                    <= 1.
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_formatted_edit_admits_preview_before_rich_and_panel_entry_preserves_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let post = ConversationPost {
            id: Uuid::from_u128(912),
            parent_id: None,
            author_id: Uuid::from_u128(3),
            author_name: "Alice".into(),
            body: "<p>Normal <span style=\"font-size:28px\"><strong>Huge</strong></span></p>"
                .into(),
            body_format: "editor".into(),
            html: Some(
                "<p>Normal <span style=\"font-size:28px\"><strong>Huge</strong></span></p>".into(),
            ),
            mention_ids: Vec::new(),
            files: Vec::new(),
            created_at: "2026-12-13T00:00:00Z".into(),
            edited: false,
            pinned: false,
            can_edit: true,
            historical: false,
            reactions: Vec::new(),
            reply_count: 0,
        };
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.desktop = false;
                view.page.as_mut().unwrap().posts.push(post.clone());
                view.open_editor(Some(post.clone()), None, window, cx);
                assert!(view.native_preview(&view.editor));
                assert!(!view.rich_mobile);
                assert!(!view.input_focused(window, cx));
            });
            window.render_frame(cx);
            let key = updates.read(cx).editor.clone();
            assert!(
                window
                    .try_find(Updates::composer_control_id("input-state", &key))
                    .is_none()
            );
            assert_eq!(
                window
                    .find(Updates::composer_control_id("updates-submit", &key))
                    .disabled(),
                Some(true)
            );
            assert!(
                window
                    .try_find(Updates::composer_control_id("updates-mention", &key))
                    .is_none()
            );
            updates.update(cx, |view, cx| {
                view.enter_rich(window, cx);
                assert!(view.rich_mobile);
                assert!(
                    view.drafts[&view.editor]
                        .source()
                        .contains("font-size:28px")
                );
                assert!(
                    !view.input_focused(window, cx),
                    "native and rich IME owners must have a rendered focus boundary"
                );
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.rich_back(window, cx);
                view.cancel_editor(window, cx);
                view.drafts
                    .insert("new".into(), Draft::blank(Uuid::new_v4(), None, 1));
                view.open_editor(None, None, window, cx);
                view.input
                    .update(cx, |input, cx| input.set_value("Native kept", window, cx));
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let generation = view.drafts["new"].id;
                assert!(view.open_rich_panel(window, cx));
                assert_eq!(view.editor, "rich-new");
                assert!(!view.input_focused(window, cx));
                assert_eq!(view.drafts["rich-new"].body, "");
                view.rich_back(window, cx);
                assert_eq!(view.editor, "new");
                assert_eq!(view.drafts["new"].id, generation);
                assert_eq!(view.input.read(cx).value().as_ref(), "Native kept");
                assert!(view.expanded);
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn phone_rich_input_registers_after_native_focus_and_accepts_text_below_touch_resized_media(
        cx: &mut TestAppContext,
    ) {
        let keyboard_requests = Rc::new(Cell::new(0));
        let requests = keyboard_requests.clone();
        let (window, updates) = visit_with_session(
            cx,
            Session::unavailable()
                .with_virtual_keyboard_request(move || requests.set(requests.get() + 1)),
        );
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.desktop = false;
                view.drafts
                    .insert("new".into(), Draft::blank(Uuid::new_v4(), None, 1));
                view.open_editor(None, None, window, cx);
            });
            window.render_frame(cx);
            updates.update(cx, |view, cx| view.request_rich(window, cx));
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            window.input("Phone", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(updates.read(cx).drafts["rich-new"].body, "Phone");
            updates.update(cx, |view, cx| {
                let id = Uuid::from_u128(919);
                view.drafts
                    .get_mut("rich-new")
                    .unwrap()
                    .attachments
                    .push(PendingAttachment {
                        id,
                        name: "phone.png".into(),
                        size: PNG.len() as u64,
                        selected: Some(crate::session::SelectedFile::new(
                            "phone.png".into(),
                            PNG.len() as u64,
                            || Box::pin(async { Ok(PNG.to_vec()) }),
                        )),
                    });
                view.insert_pending_media(id, window, cx);
                view.preview_media(window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.resize(size(px(380.), px(760.)));
            window.bounds_changed(cx);
            window.render_frame(cx);
            let handle = format!("updates-resize-media-{}", Uuid::from_u128(919));
            let start = window.find(handle.clone()).bounds().center();
            for (phase, position) in [
                (gpui_kit::TouchPhase::Started, start),
                (gpui_kit::TouchPhase::Moved, start - point(px(30.), px(0.))),
                (gpui_kit::TouchPhase::Ended, start - point(px(30.), px(0.))),
            ] {
                window.dispatch_event(
                    gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                        id: gpui_kit::TouchId(91),
                        phase,
                        position,
                        ..Default::default()
                    }),
                    cx,
                );
                window.render_frame(cx);
            }
            let tail = updates.read(cx).drafts["rich-new"]
                .document
                .as_ref()
                .unwrap()
                .blocks()
                .last()
                .unwrap()
                .0;
            window.click(format!("updates-block-{tail}"), cx);
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            window.input("尾😀", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            updates.update(cx, |view, cx| {
                assert!(view.drafts["rich-new"].source().ends_with("<p>尾😀</p>"));
                assert!(view.input_focused(window, cx));
                let mut adjusted = None;
                assert_eq!(
                    view.text_for_range(6..9, &mut adjusted, window, cx)
                        .as_deref(),
                    Some("尾😀")
                );
                let glyphs = view.selection_bounds_for_range(6..9, Default::default(), window, cx);
                assert!(
                    !glyphs.is_empty() && glyphs.iter().all(|bounds| bounds.size.width>px(0.) && bounds.size.height>px(0.)),
                    "registered native insertion must produce painted glyph geometry"
                );
            });
            window.press("enter", cx);
            window.input("After return", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert!(
                updates.read(cx).drafts["rich-new"]
                    .source()
                    .ends_with("<p>尾😀</p><p>After return</p>")
            );
            let first = updates.read(cx).drafts["rich-new"]
                .document
                .as_ref()
                .unwrap()
                .blocks()[0]
                .0;
            updates.update(cx, |view, _| {
                view.reveal_caret.set(false);
                view.scroll.set_offset(Default::default());
            });
            window.render_frame(cx);
            window.click(format!("updates-block-{first}"), cx);
            window.press("home", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let source = updates.read(cx).drafts["rich-new"].source();
            assert!(source.starts_with("<p></p><p>Phone</p>"));
            assert_eq!(source.matches("data-reference-attachment").count(), 1);
            assert!(keyboard_requests.get() >= 2, "body taps above and below media must request the OS keyboard even when the focus handle is unchanged");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_native_input_stays_registered_when_the_active_paragraph_is_scrolled_out(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let source = format!("<p>First</p>{}", "<p>Another line</p>".repeat(40));
                view.drafts.get_mut("new").unwrap().document =
                    Some(structured::Document::new(&source));
                view.sync_input(window, cx);
                view.input.update(cx, |input, cx| input.focus(window, cx));
            });
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            updates.update(cx, |view, _| {
                view.reveal_caret.set(false);
                view.scroll.set_offset(point(px(0.), px(-650.)));
            });
            window.render_frame(cx);
            assert!(
                updates
                    .read(cx)
                    .editor_geometry
                    .as_ref()
                    .unwrap()
                    .bounds
                    .bottom()
                    < updates.read(cx).scroll.bounds().top()
            );
            window.input("Clipped", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            assert!(updates.read(cx).drafts["new"].source().contains("Clipped"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_clipboard_two_phase_cut_requires_unchanged_focused_selection(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let document = structured::Document::new("<p><strong>First</strong></p><p><span style=\"font-size:28px\">Second</span></p>");
                view.drafts.get_mut("new").unwrap().document = Some(document);
                let (text, marks, mentions) = view.drafts["new"].document.as_ref().unwrap().active_content();
                let draft=view.drafts.get_mut("new").unwrap();draft.body=text;draft.marks=marks;draft.mentions=mentions;draft.rich=true;
                view.sync_input(window,cx);
                view.input.update(cx,|input,cx|input.focus(window,cx));
                view.set_selected_text_range(2..9,window,cx);
                let before=view.drafts["new"].source();
                let payload=view.copy_content(false,window,cx).unwrap();
                assert_eq!(payload.text,"rst\n\nSec");
                assert!(payload.html.as_ref().unwrap().contains("<strong>rst</strong>"));
                assert!(payload.html.as_ref().unwrap().contains("font-size:28px"));
                assert_eq!(view.drafts["new"].source(),before,"preparing a browser copy or failed OS write cannot cut");
                view.set_selected_text_range(0..1,window,cx);
                assert!(view.copy_content(true,window,cx).is_none(),"a delayed callback must not cut a changed selection");
                assert_eq!(view.drafts["new"].source(),before);
                view.set_selected_text_range(2..9,window,cx);
                view.copy_content(false,window,cx).unwrap();
                view.copy_content(true,window,cx).unwrap();
                assert_eq!(view.drafts["new"].body,"Fiond");
                view.restore_history(false,window,cx);
                assert_eq!(view.drafts["new"].source(),before);
                view.copy_content(false,window,cx).unwrap();
                view.focus.focus(window,cx);
                assert!(view.copy_content(true,window,cx).is_none(),"scope focus is not actual contenteditable focus");
            });
        }).unwrap();
    }

    #[gpui_kit::test]
    fn native_mentions_remain_plain_editable_and_removed_names_do_not_retag(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.desktop = false;
                view.drafts
                    .insert("new".into(), Draft::blank(Uuid::new_v4(), None, 1));
                view.open_editor(None, None, window, cx);
            });
            window.render_frame(cx);
            window.input("@Al", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let person = updates.read(cx).page.as_ref().unwrap().mention_targets[0].clone();
            updates.update(cx, |view, cx| view.choose_mention(person, window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                assert_eq!(view.drafts["new"].body, "@Alice ");
                assert!(!view.drafts["new"].rich);
                assert!(view.input.read(cx).tokens().is_empty());
                view.input
                    .update(cx, |input, cx| input.set_selected_range(4..5, cx));
                assert!(view.input_focused(window, cx));
                assert_eq!(view.input.read(cx).selected_range(), 4..5);
            });
            window.press("backspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(updates.read(cx).drafts["new"].body, "@Alie ");
            assert!(updates.read(cx).drafts["new"].mentions.is_empty());
            window.input("c", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            assert_eq!(updates.read(cx).drafts["new"].body, "@Alice ");
            assert!(updates.read(cx).drafts["new"].mentions.is_empty());
            assert!(!updates.read(cx).rich_mobile);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_phone_feed_keeps_inline_reply_and_edit_in_the_shared_pane(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        let root = Uuid::from_u128(12);
        let reply = Uuid::from_u128(13);
        let native_thread = Uuid::from_u128(99);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.desktop = false;
                view.rich_mobile = true;
                view.expanded = false;
                view.editor = "rich-new".into();
                let mut draft = Draft::blank(Uuid::new_v4(), None, 1);
                draft.rich = true;
                view.drafts.insert(view.editor.clone(), draft);
                view.thread = Some(native_thread);
                let post = |id, parent_id, body: &str| ConversationPost {
                    id,
                    parent_id,
                    author_id: Uuid::from_u128(3),
                    author_name: "Alice".into(),
                    body: format!("<p>{body}</p>"),
                    html: None,
                    body_format: "editor".into(),
                    mention_ids: Vec::new(),
                    files: Vec::new(),
                    created_at: "2026-12-13T00:00:00Z".into(),
                    edited: false,
                    pinned: false,
                    can_edit: true,
                    historical: false,
                    reactions: Vec::new(),
                    reply_count: 0,
                };
                let page = view.page.as_mut().unwrap();
                page.posts = vec![
                    post(root, None, "An update"),
                    post(reply, Some(root), "An accepted reply"),
                ];
                page.total_count = 1;
                view.sync_input(window, cx);
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.find(format!("update-{reply}")).visible());
            assert!(window.try_find("updates-thread-back").is_none());
            window.click(format!("update-reply-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .visible()
            );
            let state = updates.read(cx);
            assert_eq!(state.thread, Some(native_thread));
            assert_eq!(state.drafts[&state.editor].parent_id, Some(root));
            window.click(
                Updates::composer_control_id("updates-cancel", &updates.read(cx).editor),
                cx,
            );
            window.click(format!("update-options-{root}"), cx);
            let edit = window.find_by_label("Edit");
            window.click(edit.path().last().unwrap().clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some("An update")
            );
            assert!(window.try_find("updates-thread-back").is_none());
            assert!(updates.read(cx).drafts[&updates.read(cx).editor].editing);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn root_and_multiple_reply_drafts_keep_independent_native_controls_and_formatting(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let a = Uuid::from_u128(101);
        let b = Uuid::from_u128(102);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, _| {
                let post = |id| ConversationPost {
                    id,
                    parent_id: None,
                    author_id: Uuid::from_u128(3),
                    author_name: "Alice".into(),
                    body: "<p>Root</p>".into(),
                    html: None,
                    body_format: "editor".into(),
                    mention_ids: Vec::new(),
                    files: Vec::new(),
                    created_at: "2026-12-13T00:00:00Z".into(),
                    edited: false,
                    pinned: false,
                    can_edit: true,
                    historical: false,
                    reactions: Vec::new(),
                    reply_count: 0,
                };
                view.page.as_mut().unwrap().posts = vec![post(a), post(b)];
            });
            window.render_frame(cx);
            window.click("input-state", cx);
            window.input("Root draft", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| view.open_editor(None, Some(a), window, cx));
            window.input("Reply A", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.show_formatting = true;
                view.open_editor(None, Some(b), window, cx);
            });
            window.input("Reply B", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let state = updates.read(cx);
            assert_eq!(state.drafts["new"].body, "Root draft");
            assert_eq!(state.drafts[&format!("reply-{a}")].body, "Reply A");
            assert_eq!(state.drafts[&format!("reply-{b}")].body, "Reply B");
            assert!(state.controls[&format!("reply-{a}")].formatting);
            assert!(!state.show_formatting);
            assert_ne!(
                state.controls[&format!("reply-{a}")].input,
                state.controls[&format!("reply-{b}")].input
            );
            updates.update(cx, |view, cx| view.open_editor(None, Some(a), window, cx));
            window.input("!", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates.read(cx).drafts[&format!("reply-{a}")].body,
                "Reply A!"
            );
            assert_eq!(
                updates.read(cx).drafts[&format!("reply-{b}")].body,
                "Reply B"
            );
            assert!(updates.read(cx).show_formatting);
            assert!(window.try_find("updates-cancel").is_none());
            assert!(
                window
                    .try_find(format!("reply-{a}-updates-composer"))
                    .is_some()
            );
            assert!(
                window
                    .try_find(format!("reply-{b}-updates-composer"))
                    .is_some()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn browser_copy_cut_gesture_propagates_and_commits_only_after_raw_clipboard_success(
        cx: &mut TestAppContext,
    ) {
        let callback: Rc<RefCell<Option<crate::session::RichCopyCallback>>> =
            Rc::new(RefCell::new(None));
        let registered = callback.clone();
        let session = Session::unavailable().with_rich_copy_events(move |copy| {
            *registered.borrow_mut() = Some(copy);
            Some(Box::new(()))
        });
        let (window, updates) = visit_with_session(cx, session);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.replace_editor_value("Bold tail", window, cx);
                view.set_selected_text_range(0..4, window, cx);
                view.format(MarkKind::Bold, window, cx);
            });
            window.render_frame(cx);
            let result = window.dispatch_event(
                gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                    keystroke: gpui_kit::Keystroke::parse_with_os(
                        "secondary-x",
                        cx.platform_info().os,
                    )
                    .unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            assert!(
                result.propagate && !result.default_prevented,
                "the browser must receive its actual Cut event"
            );
        })
        .unwrap();
        let copy = callback.borrow().clone().unwrap();
        let payload = copy(false).unwrap();
        assert_eq!(payload.text, "Bold");
        assert!(payload.html.unwrap().contains("<strong>Bold</strong>"));
        cx.update_window(window, |_, _, cx| {
            assert_eq!(updates.read(cx).drafts["new"].body, "Bold tail")
        })
        .unwrap();
        assert!(copy(true).is_some());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(updates.read(cx).drafts["new"].body, " tail");
            updates.update(cx, |view, cx| view.focus.focus(window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        assert!(
            copy(false).is_none(),
            "copy outside a focused editor must propagate to the owning surface"
        );
    }

    #[gpui_kit::test]
    fn native_rich_cut_does_not_mutate_until_both_clipboard_formats_are_accepted(
        cx: &mut TestAppContext,
    ) {
        let accepted = Rc::new(std::cell::Cell::new(false));
        let written = Rc::new(RefCell::new(Vec::new()));
        let accept = accepted.clone();
        let writes = written.clone();
        let session = Session::unavailable().with_rich_clipboard_writer(move |payload| {
            writes.borrow_mut().push(payload.clone());
            accept.get()
        });
        let (window, updates) = visit_with_session(cx, session);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.replace_editor_value("Retain rest", window, cx);
                view.set_selected_text_range(0..6, window, cx);
                view.format(MarkKind::Bold, window, cx);
            });
            window.press("secondary-x", cx);
            assert_eq!(updates.read(cx).drafts["new"].body, "Retain rest");
            assert_eq!(written.borrow().len(), 1);
            assert!(
                written.borrow()[0]
                    .html
                    .as_ref()
                    .unwrap()
                    .contains("<strong>Retain</strong>")
            );
            accepted.set(true);
            window.press("secondary-x", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            assert_eq!(updates.read(cx).drafts["new"].body, " rest")
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn browser_paste_key_propagates_to_the_focused_shared_os_event(cx: &mut TestAppContext) {
        let callback: Rc<RefCell<Option<crate::session::RichPasteCallback>>> =
            Rc::new(RefCell::new(None));
        let registered = callback.clone();
        let session = Session::unavailable().with_rich_paste_events(move |accept| {
            *registered.borrow_mut() = Some(accept);
            Some(Box::new(()))
        });
        let (window, updates) = visit_with_session(cx, session);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("input-state", cx);
            let result = window.dispatch_event(
                gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                    keystroke: gpui_kit::Keystroke::parse_with_os(
                        "secondary-v",
                        cx.platform_info().os,
                    )
                    .unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            assert!(
                result.propagate,
                "the bound Paste action must leave the browser paste gesture uncancelled"
            );
            assert!(!result.default_prevented);
            assert!(updates.read(cx).drafts["new"].body.is_empty());
        })
        .unwrap();
        let accept = callback.borrow().clone().unwrap();
        assert!(accept(crate::session::ClipboardPaste {
            text: "Browser text".into(),
            html: Some("<p><strong>Browser text</strong></p>".into()),
            ..Default::default()
        }));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>Browser text</strong></p>"
            );
            updates.update(cx, |view, cx| view.focus.focus(window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        assert!(!accept(crate::session::ClipboardPaste {
            text: "outside the editor".into(),
            ..Default::default()
        }));
        cx.update_window(window, |_, _, cx| {
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>Browser text</strong></p>"
            )
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_paste_imports_rich_blocks_literal_source_and_provider_failures(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window,|_,window,cx| {
            updates.update(cx,|view,_| view.session=Session::unavailable().with_rich_clipboard_reader(||Some(crate::session::ClipboardPaste {
                text:"Rich\nCell".into(), html:Some("<p><strong>Rich</strong></p><table><tr><td><p>Cell</p></td></tr></table><script>bad()</script><img src='https://remote.invalid/image.png'>".into()), files:Vec::new(), deferred_files:None
            })));
            window.render_frame(cx);
            window.click("input-state",cx);
            window.press("secondary-v",cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>Rich</strong></p><table><tr><td><p>Cell</p></td></tr></table><p></p>"
            );
            window.press("secondary-z", cx);
            assert_eq!(updates.read(cx).drafts["new"].source(), "<p></p>");
            updates.update(cx, |view, _| {
                view.session = Session::unavailable().with_rich_clipboard_reader(|| {
                    Some(crate::session::ClipboardPaste {
                        text: "<b>literal</b>\n**plain**".into(),
                        html: Some("<b>Different</b>".into()),
                        files: Vec::new(),
                        deferred_files: None,
                    })
                })
            });
            window.press("secondary-v", cx);
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p>&lt;b&gt;literal&lt;/b&gt;</p><p>**plain**</p>"
            );
            updates.update(cx, |view, _| {
                view.session = Session::unavailable().with_rich_clipboard_reader(|| {
                    Some(crate::session::ClipboardPaste {
                        text: "content://missing".into(),
                        html: None,
                        files: vec![crate::session::SelectedFile::new(
                            "unavailable.png".into(),
                            0,
                            || Box::pin(async { Err("Select the file again.".into()) }),
                        )],
                        deferred_files: None,
                    })
                })
            });
            window.press("secondary-v", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                window.find("updates-error").label(),
                Some("Select the file again.")
            );
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p>&lt;b&gt;literal&lt;/b&gt;</p><p>**plain**</p>"
            );
            assert!(!updates.read(cx).picking);
            updates.update(cx, |view, _| {
                view.session = Session::unavailable().with_rich_clipboard_reader(|| {
                    Some(crate::session::ClipboardPaste {
                        text: "DIB data must not become text".into(),
                        deferred_files: Some(Rc::new(|| {
                            Box::pin(async {
                                Ok(Some(vec![crate::session::SelectedFile::new(
                                    "clipboard.txt".into(),
                                    3,
                                    || Box::pin(async { Ok(b"raw".to_vec()) }),
                                )]))
                            })
                        })),
                        ..Default::default()
                    })
                })
            });
            window.press("secondary-v", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let draft = &updates.read(cx).drafts["new"];
            assert_eq!(draft.attachments.len(), 1);
            assert_eq!(draft.attachments[0].name, "clipboard.txt");
            assert!(draft.source().contains("data-reference-attachment"));
            assert!(!draft.source().contains("DIB data must not become text"));
            assert!(updates.read(cx).error.is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_composer_rejects_empty_structure_without_discarding_it(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            assert_ne!(
                window
                    .find(Updates::composer_control_id(
                        "updates-submit",
                        &updates.read(cx).editor
                    ))
                    .disabled(),
                Some(true)
            );
            window.click(
                Updates::composer_control_id("updates-submit", &updates.read(cx).editor),
                cx,
            );
            assert_eq!(
                window.find("updates-error").label(),
                Some("Write an update or attach a file before saving.")
            );
            window.click(
                Updates::composer_control_id("updates-format-line", &updates.read(cx).editor),
                cx,
            );
            let before = updates.read(cx).drafts["new"].source();
            for _ in 0..40 {
                if window.find("updates-submit").focused() == Some(true) {
                    break;
                }
                window.press("tab", cx);
            }
            assert_eq!(window.find("updates-submit").focused(), Some(true));
            window.press("enter", cx);
            assert_eq!(
                window.find("updates-error").label(),
                Some("Write some text or attach a file before saving.")
            );
            assert!(updates.read(cx).drafts["new"].source().contains("<hr>"));
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                before,
                "Enter on the footer submits instead of splitting the document"
            );
            assert!(!updates.read(cx).writing);
            assert!(updates.read(cx).page.as_ref().unwrap().posts.is_empty());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn editing_an_attachment_only_update_reuses_its_accepted_files(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let id = Uuid::from_u128(10);
                let post = ConversationPost {
                    id,
                    parent_id: None,
                    author_id: Uuid::from_u128(3),
                    author_name: "Alice".into(),
                    body: "<p></p>".into(),
                    html: None,
                    body_format: "editor".into(),
                    mention_ids: Vec::new(),
                    files: vec![FileEntry::new(
                        Uuid::from_u128(11),
                        "saved.txt".into(),
                        3,
                        "application/octet-stream".into(),
                        Uuid::from_u128(3),
                        "2026-12-13T00:00:00Z".into(),
                        Some(id),
                        true,
                    )],
                    created_at: "2026-12-13T00:00:00Z".into(),
                    edited: false,
                    pinned: false,
                    can_edit: true,
                    historical: false,
                    reactions: Vec::new(),
                    reply_count: 0,
                };
                view.page.as_mut().unwrap().posts.push(post.clone());
                view.page.as_mut().unwrap().total_count = 1;
                view.open_editor(Some(post), None, window, cx);
            });
            window.render_frame(cx);
            assert_ne!(
                window
                    .find(Updates::composer_control_id(
                        "updates-submit",
                        &updates.read(cx).editor
                    ))
                    .disabled(),
                Some(true)
            );
            window.click(
                Updates::composer_control_id("updates-submit", &updates.read(cx).editor),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert!(window.find("updates-error").label().unwrap().starts_with("Could not save."), "the existing unavailable transport, not empty-content validation, rejects this save");
            let state = updates.read(cx);
            assert!(state.drafts[&state.editor].attachments.is_empty());
            assert_eq!(state.page.as_ref().unwrap().posts[0].files.len(), 1);
        }).unwrap();
    }

    #[gpui_kit::test]
    fn desktop_collapsed_composer_keeps_its_real_tools_and_expands_one_retained_input(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.session =
                    Session::unavailable().with_file_picker(|_, _| Box::pin(async { Ok(None) }));
                view.cancel_editor(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("updates-write").visible());
            for id in [
                "updates-mention",
                "updates-attach",
                "updates-emoji",
                "updates-formatting",
            ] {
                assert!(window.find(id).visible(), "{id}");
            }
            assert!(window.try_find("input-state").is_none());
            assert!(window.try_find("updates-submit").is_none());
            window.click(
                Updates::composer_control_id("updates-attach", &updates.read(cx).editor),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert!(
                !updates.read(cx).expanded,
                "cancelled picker preserves the collapsed composer"
            );
            assert!(window.try_find("input-state").is_none());
            assert!(window.try_find("updates-cancel").is_none());
            window.click(
                Updates::composer_control_id("updates-mention", &updates.read(cx).editor),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some("@")
            );
            window.click(
                Updates::composer_control_id("updates-emoji", &updates.read(cx).editor),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let choice = window.find_by_label("👍 Thumbs up");
            window.click(choice.path().last().unwrap().clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let body = updates.read(cx).drafts["new"].body.clone();
            assert!(
                body.contains('👍') && body.contains('@'),
                "emoji uses the same retained root draft"
            );
            assert!(window.try_find("updates-cancel").is_none());
            window.click(
                Updates::composer_control_id("updates-formatting", &updates.read(cx).editor),
                cx,
            );
            window.click(
                Updates::composer_control_id("updates-formatting", &updates.read(cx).editor),
                cx,
            );
            assert!(
                window
                    .find(Updates::composer_control_id(
                        "updates-format-bold",
                        &updates.read(cx).editor
                    ))
                    .visible()
            );
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some(body.as_str())
            );
            window.click(
                Updates::composer_control_id("updates-attach", &updates.read(cx).editor),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let view = updates.read(cx);
            assert!(view.expanded);
            assert_eq!(view.editor, "new");
            assert!(view.drafts["new"].body.contains('👍'));
            assert!(view.drafts["new"].attachments.is_empty());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_composer_formats_real_selection_and_tracks_repeated_text_at_the_actual_caret(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.input("aaaa", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("secondary-a", cx);
            window.click(
                Updates::composer_control_id("updates-format-bold", &updates.read(cx).editor),
                cx,
            );
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some("aaaa")
            );
            window.press("left", cx);
            window.input("a", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window,|_,window,cx| {
            let state=updates.read(cx);
            let draft=&state.drafts["new"];
            assert_eq!(draft.body,"aaaaa");
            assert_eq!((draft.marks[0].start,draft.marks[0].end),(1,5),"insertion at byte0 must shift the bold range, even when every character is identical");
            assert!(state.input.read(cx).decorations().iter().any(|decoration|decoration.range==(1..5) && decoration.style.font_weight==Some(FontWeight::BOLD)));
            window.press("end",cx);
            window.click("updates-format-italic",cx);
            window.input("é",cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let state = updates.read(cx);
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some("aaaaaé")
            );
            assert_eq!(
                state.drafts["new"].source(),
                "<p>a<strong>aaaa</strong><em>é</em></p>"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_editor_grapheme_navigation_deletion_pointer_and_wrapping_are_atomic(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let clusters = ["a\u{301}", "❤️", "👨‍👩‍👧‍👦", "👍🏽", "🇦🇺"];
        let text = clusters.concat();
        let mut boundaries = vec![0];
        for cluster in clusters {
            boundaries.push(boundaries.last().unwrap() + cluster.len());
        }
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("input-state", cx);
            window.input(&text, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("end", cx);
            for offset in boundaries.iter().rev().skip(1) {
                window.press("left", cx);
                assert_eq!(
                    updates.read(cx).input.read(cx).selected_range(),
                    *offset..*offset
                );
            }
            for offset in boundaries.iter().skip(1) {
                window.press("right", cx);
                assert_eq!(
                    updates.read(cx).input.read(cx).selected_range(),
                    *offset..*offset
                );
            }
            window.press("shift-left", cx);
            assert_eq!(
                updates.read(cx).input.read(cx).selected_range(),
                boundaries[4]..boundaries[5]
            );
            window.press("backspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(updates.read(cx).drafts["new"].body, clusters[..4].concat());
            window.press("secondary-z", cx);
            assert_eq!(updates.read(cx).drafts["new"].body, text);
            window.press("home", cx);
            window.press("delete", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(updates.read(cx).drafts["new"].body, clusters[1..].concat());
            window.press("secondary-z", cx);
            window.click("updates-formatting", cx);
            window.resize(size(px(120.), px(700.)));
            window.bounds_changed(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let input = window.find("input-state").bounds();
            let mut lines = Vec::new();
            updates.update(cx, |view, cx| {
                use gpui_kit::EntityInputHandler;
                for offset in &boundaries {
                    let utf16 = text[..*offset].encode_utf16().count();
                    let caret = view
                        .bounds_for_range(utf16..utf16, input, window, cx)
                        .unwrap();
                    if !lines.contains(&caret.center().y) {
                        lines.push(caret.center().y);
                    }
                }
            });
            assert!(
                lines.len() > 1,
                "the narrow native paragraph must wrap between whole graphemes"
            );
            for y in lines {
                for x in [1., 12., 30., 60., 90.] {
                    window.click_at("input-state", point(px(x), y - input.top()), cx);
                    let range = updates.read(cx).input.read(cx).selected_range();
                    assert!(
                        boundaries.contains(&range.start) && boundaries.contains(&range.end),
                        "pointer produced a partial grapheme: {range:?}"
                    );
                }
            }
            assert_eq!(updates.read(cx).drafts["new"].body, text);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_editor_native_protocol_spans_document_and_blank_body_clicks(cx: &mut TestAppContext) {
        use gpui_kit::EntityInputHandler;
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.replace_editor_value("a😀\nbeta\n終", window, cx)
            });
            window.render_frame(cx);
            assert_eq!(window.find("input-state").value(), Some("a😀\nbeta\n終"));
            updates.update(cx, |view, cx| {
                let mut adjusted = None;
                assert_eq!(
                    view.text_for_range(0..100, &mut adjusted, window, cx)
                        .as_deref(),
                    Some("a😀\nbeta\n終")
                );
                assert_eq!(adjusted, Some(0..10));
                assert_eq!(view.text_length_utf16(window, cx), Some(10));
                view.set_selected_text_range(2..6, window, cx);
                assert_eq!(
                    view.selected_text_range(false, window, cx).unwrap().range,
                    1..6
                );
                assert_eq!(
                    view.selection_bounds_for_range(1..6, Default::default(), window, cx)
                        .len(),
                    2
                );
                view.replace_text_in_range(None, "X", window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p>aXta</p><p>終</p>"
            );
            window.render_frame(cx);
            let bounds = window.find("input-state").bounds();
            window.click_at(
                "input-state",
                point(bounds.size.width - px(2.), bounds.size.height - px(2.)),
                cx,
            );
            updates.update(cx, |view, cx| {
                assert_eq!(
                    view.selected_text_range(false, window, cx).unwrap().range,
                    6..6
                );
                let mut adjusted = None;
                assert_eq!(
                    view.text_for_range(5..6, &mut adjusted, window, cx)
                        .as_deref(),
                    Some("終")
                );
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_editor_ime_preedit_commits_in_place_before_changing_paragraph(cx: &mut TestAppContext) {
        use gpui_kit::EntityInputHandler;
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.replace_editor_value("aaaa tail\nNext", window, cx);
                view.set_selected_text_range(0..4, window, cx);
                view.format(MarkKind::Bold, window, cx);
                view.set_selected_text_range(2..2, window, cx);
                view.replace_and_mark_text_in_range(None, "漢", Some(1..1), window, cx);
                assert_eq!(view.marked_text_range(window, cx), Some(2..3));
                assert_eq!(view.document_value("new", cx), "aa漢aa tail\nNext");
                assert_eq!(view.drafts["new"].body, "aaaa tail");
            });
            window.render_frame(cx);
            assert_eq!(
                window.find("input-state").value(),
                Some("aa漢aa tail\nNext")
            );
            window.press("enter", cx);
            updates.update(cx, |view, cx| {
                assert_eq!(view.marked_text_range(window, cx), Some(2..3));
                assert_eq!(
                    view.drafts["new"].document.as_ref().unwrap().blocks().len(),
                    2
                );
                assert!(
                    view.bounds_for_range(3..3, Default::default(), window, cx)
                        .unwrap()
                        .left()
                        > view
                            .bounds_for_range(2..2, Default::default(), window, cx)
                            .unwrap()
                            .left()
                );
                let last = *view.drafts["new"]
                    .document
                    .as_ref()
                    .unwrap()
                    .blocks()
                    .last()
                    .map(|(id, _)| id)
                    .unwrap();
                view.select_document_position(
                    editor::Position {
                        block: last,
                        offset: 4,
                    },
                    false,
                    window,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>aa漢aa</strong> tail</p><p>Next</p>"
            );
            updates.update(cx, |view, cx| view.restore_history(false, window, cx));
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>aaaa</strong> tail</p><p>Next</p>"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_editor_sizes_share_native_caret_pointer_and_selection_geometry(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.input("Small Huge", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("home", cx);
            for _ in 0..5 {
                window.press("shift-right", cx);
            }
            window.click(
                Updates::composer_control_id("updates-format-size", &updates.read(cx).editor),
                cx,
            );
            let choice = window.find_by_label("Small");
            window.click(choice.path().last().unwrap().clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("end", cx);
            for _ in 0..4 {
                window.press("shift-left", cx);
            }
            window.click(
                Updates::composer_control_id("updates-format-size", &updates.read(cx).editor),
                cx,
            );
            let choice = window.find_by_label("Huge");
            window.click(choice.path().last().unwrap().clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let (small, huge) = updates.update(cx, |view, cx| {
                use gpui_kit::EntityInputHandler;
                let bounds = view.editor_geometry.as_ref().unwrap().bounds;
                (
                    view.bounds_for_range(0..1, bounds, window, cx).unwrap(),
                    view.bounds_for_range(6..7, bounds, window, cx).unwrap(),
                )
            });
            assert_eq!(small.size.height, px(18.));
            assert_eq!(huge.size.height, px(42.));
            let bounds = window
                .find(Updates::composer_control_id(
                    "input-state",
                    &updates.read(cx).editor,
                ))
                .bounds();
            window.click_at(
                "input-state",
                point(
                    small.left() - bounds.left() + px(1.),
                    small.center().y - bounds.top(),
                ),
                cx,
            );
            assert!(updates.read(cx).input.read(cx).selected_range().start <= 1);
            window.drag(
                small.origin,
                point(huge.left() + px(25.), huge.center().y),
                cx,
            );
            let range = updates.read(cx).input.read(cx).selected_range();
            assert_eq!(range.start, 0);
            assert!(range.end >= 7);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_editor_cross_block_selection_replaces_formats_and_undoes_without_flattening(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.input("First", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("enter", cx);
            window.input("Second", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("enter", cx);
            window.input("Last", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("secondary-home", cx);
            window.press("shift-down", cx);
            window.press("shift-end", cx);
            window.click(
                Updates::composer_control_id("updates-format-bold", &updates.read(cx).editor),
                cx,
            );
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>First</strong></p><p><strong>Second</strong></p><p>Last</p>"
            );
            window.input("Replacement", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>Replacement</strong></p><p>Last</p>"
            );
            window.press("secondary-z", cx);
            assert!(
                updates.read(cx).drafts["new"]
                    .source()
                    .contains("<strong>Second</strong>")
            );
            window.press("secondary-a", cx);
            window.press("backspace", cx);
            assert_eq!(updates.read(cx).drafts["new"].source(), "<p></p>");
            window.press("secondary-z", cx);
            assert!(
                updates.read(cx).drafts["new"]
                    .source()
                    .ends_with("<p>Last</p>")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn dropped_attachment_cancel_retains_the_rich_draft(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let file = crate::session::SelectedFile::new("order.csv".into(), 24, || {
                    Box::pin(std::future::pending())
                });
                view.drop_attachments(
                    "new",
                    Box::pin(async move { Ok(Some(vec![file])) }),
                    window,
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let progress = updates.update(cx, |view, cx| {
                assert_eq!(view.drafts["new"].attachments.len(), 1);
                view.submit(window, cx);
                view.upload.as_ref().unwrap().percent.clone()
            });
            progress.store(40, Ordering::Release);
            window.render_frame(cx);
            assert!(window.find("upload-cancel").visible());
            window.click("upload-cancel", cx);
            assert_eq!(progress.load(Ordering::Acquire), usize::MAX);
            assert!(!updates.read(cx).writing);
            assert!(
                updates.read(cx).drafts["new"].attachments[0]
                    .selected
                    .is_some()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_editor_attachment_is_inserted_at_caret_resized_removed_and_restored_by_undo(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, _| {
                view.session = Session::unavailable().with_file_picker(|_, _| {
                    Box::pin(async {
                        Ok(Some(vec![crate::session::SelectedFile::new(
                            "picture.png".into(),
                            PNG.len() as u64,
                            || Box::pin(async { Ok(PNG.to_vec()) }),
                        )]))
                    })
                })
            });
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.input("before after", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("home", cx);
            for _ in 0..6 {
                window.press("right", cx);
            }
            window.click(
                Updates::composer_control_id("updates-attach", &updates.read(cx).editor),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let id = updates.read(cx).drafts["new"].attachments[0].id;
            let source = updates.read(cx).drafts["new"].source();
            assert!(source.starts_with("<p>before</p><img "), "{source}");
            assert!(source.ends_with("<p> after</p>"));
            let handle = format!("updates-resize-media-{id}");
            let image = format!("updates-media-image-{id}");
            let before = window.find(image.clone()).bounds();
            assert!((before.size.width - before.size.height).abs() <= px(1.));
            assert!(window.find(handle.clone()).visible());
            for _ in 0..40 {
                if window.find(handle.clone()).focused() == Some(true) {
                    break;
                }
                window.press("tab", cx);
            }
            assert_eq!(window.find(handle.clone()).focused(), Some(true));
            window.press("left", cx);
            assert!(
                updates.read(cx).drafts["new"]
                    .source()
                    .contains("width=\"460\"")
            );
            let resized = window.find(image.clone()).bounds();
            assert!((resized.size.width - resized.size.height).abs() <= px(1.));
            assert_eq!(before.size.height - resized.size.height, px(20.));
            let start = window.find(handle.clone()).bounds().center();
            window.drag(start, start - point(px(100.), px(0.)), cx);
            let resized = window.find(image.clone()).bounds();
            assert_eq!(resized.size.width, px(360.));
            assert!(
                (window.find(handle.clone()).bounds().bottom() - resized.bottom() - px(5.)).abs()
                    <= px(1.)
            );
            window.resize(size(px(340.), px(700.)));
            window.bounds_changed(cx);
            window.render_frame(cx);
            let displayed = window.find(image.clone()).bounds().size.width;
            assert!(
                displayed < px(360.),
                "the test must exercise a model width clamped by the phone-sized composer"
            );
            let start = window.find(handle.clone()).bounds().center();
            for (phase, position) in [
                (gpui_kit::TouchPhase::Started, start),
                (gpui_kit::TouchPhase::Moved, start - point(px(50.), px(0.))),
                (gpui_kit::TouchPhase::Ended, start - point(px(50.), px(0.))),
            ] {
                window.dispatch_event(
                    gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                        id: gpui_kit::TouchId(7),
                        phase,
                        position,
                        ..Default::default()
                    }),
                    cx,
                );
                window.render_frame(cx);
            }
            let touched = window.find(image).bounds();
            assert!(
                (touched.size.width - (displayed - px(50.))).abs() <= px(1.),
                "touch resize must begin at displayed width"
            );
            assert!(
                (window.find(handle).bounds().bottom() - touched.bottom() - px(5.)).abs() <= px(1.)
            );
            assert!(updates.read(cx).media_resizing.is_none());
            window.click(format!("updates-remove-file-{id}"), cx);
            assert!(updates.read(cx).drafts["new"].attachments.is_empty());
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.press("secondary-z", cx);
            assert_eq!(updates.read(cx).drafts["new"].attachments[0].id, id);
            assert!(
                updates.read(cx).drafts["new"].attachments[0]
                    .selected
                    .is_some()
            );
            let saved = serde_json::to_string(&updates.read(cx).drafts["new"]).unwrap();
            assert!(!saved.contains("selected") && !saved.contains("image/png"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn composer_undo_redo_restores_text_formatting_structure_and_caret(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.input("First", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("secondary-a", cx);
            window.click(
                Updates::composer_control_id("updates-format-bold", &updates.read(cx).editor),
                cx,
            );
            window.click(
                Updates::composer_control_id("updates-format-bullet", &updates.read(cx).editor),
                cx,
            );
            window.press("end", cx);
            window.press("enter", cx);
            window.input("Second", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<ul><li><p><strong>First</strong></p></li><li><p>Second</p></li></ul><p></p>"
            );
            window.press("secondary-z", cx);
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some("First\n\n")
            );
            window.press("secondary-z", cx);
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<ul><li><p><strong>First</strong></p></li></ul><p></p>"
            );
            assert_eq!(updates.read(cx).input.read(cx).selected_range(), 5..5);
            window.press("secondary-z", cx);
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>First</strong></p>"
            );
            window.press("secondary-z", cx);
            assert_eq!(updates.read(cx).drafts["new"].source(), "<p>First</p>");
            window.press("secondary-shift-z", cx);
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>First</strong></p>"
            );
            window.press("secondary-z", cx);
            let mut uppercase =
                gpui_kit::Keystroke::parse_with_os("secondary-shift-z", cx.platform_info().os)
                    .unwrap();
            uppercase.key = "Z".into();
            window.dispatch_event(
                gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                    keystroke: uppercase,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            assert_eq!(
                updates.read(cx).drafts["new"].source(),
                "<p><strong>First</strong></p>"
            );
            window.press("secondary-y", cx);
            window.press("secondary-y", cx);
            window.press("secondary-y", cx);
            assert!(updates.read(cx).drafts["new"].source().contains("Second"));
            window.press("secondary-z", cx);
            window.input("Replacement", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("secondary-y", cx);
            let source = updates.read(cx).drafts["new"].source();
            assert!(source.contains("Replacement"));
            assert!(!source.contains("Second"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn structured_controls_keep_list_items_table_cells_and_checkboxes_editable(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.input("First", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click(
                Updates::composer_control_id("updates-format-bullet", &updates.read(cx).editor),
                cx,
            );
            window.press("end", cx);
            window.press("enter", cx);
            window.input("Second", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let source = updates.read(cx).drafts["new"].source();
            assert_eq!(
                source,
                "<ul><li><p>First</p></li><li><p>Second</p></li></ul><p></p>"
            );
            window.click(
                Updates::composer_control_id("updates-format-ordered", &updates.read(cx).editor),
                cx,
            );
            assert!(updates.read(cx).drafts["new"].source().starts_with("<ol>"));
            window.click(
                Updates::composer_control_id("updates-format-checklist", &updates.read(cx).editor),
                cx,
            );
            let active = updates.read(cx).drafts["new"]
                .document
                .as_ref()
                .unwrap()
                .active;
            window.click(format!("updates-task-{active}"), cx);
            assert!(
                updates.read(cx).drafts["new"]
                    .source()
                    .contains("data-checked=\"true\"")
            );
            window.click("updates-format-table", cx);
            window.input("Cell one", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("tab", cx);
            window.input("Cell two", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let draft = &updates.read(cx).drafts["new"];
            let source = draft.source();
            assert!(source.contains("<table>"));
            assert!(
                source.contains("<th><p>Cell one</p></th><th><p>Cell two</p></th>"),
                "{source}"
            );
            assert!(source.contains("First") && source.contains("Second"));
            let recovered: Draft =
                serde_json::from_str(&serde_json::to_string(draft).unwrap()).unwrap();
            assert_eq!(recovered.source(), source);
            let next = draft.document.as_ref().unwrap().next(false).unwrap();
            window.click(format!("updates-block-{next}"), cx);
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .focused(),
                Some(true)
            );
            window.input("Single click", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            assert!(updates.read(cx).drafts["new"].source().contains(
                "<th><p>Cell one</p></th><th><p>Cell two</p></th><th><p>Single click</p></th>"
            ));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn merged_table_editor_keeps_grid_alignment_while_editing_and_undoing_a_cell(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let source = "<table><tbody><tr><th colspan=\"2\"><p>A</p></th><th><p>B</p></th></tr><tr><td><p>C</p></td><td><p>D</p></td><td><p>E</p></td></tr></tbody></table>";
        let mut ids = Vec::new();
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let document = structured::Document::new(source);
                ids = document.blocks().iter().map(|(id, _)| *id).collect();
                let (text, marks, mentions) = document.active_content();
                let draft = view.drafts.get_mut("new").unwrap();
                draft.document = Some(document);
                draft.body = text;
                draft.marks = marks;
                draft.mentions = mentions;
                draft.rich = true;
                view.sync_input(window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let cells = ids
                .iter()
                .map(|id| {
                    window
                        .find(SharedString::from(format!("updates-block-{id}")))
                        .bounds()
                })
                .collect::<Vec<_>>();
            assert_eq!(cells[0].left(), cells[2].left());
            assert_eq!(cells[1].left(), cells[4].left());
            assert!(
                (cells[1].left() - cells[0].left() - (cells[3].left() - cells[2].left()) * 2.)
                    .abs()
                    < px(1.)
            );
            window.click(SharedString::from(format!("updates-block-{}", ids[3])), cx);
            window.press("home", cx);
            window.press("shift-end", cx);
            window.input("Edited merged neighbour", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let saved = updates.read(cx).drafts["new"].source();
            assert!(saved.contains("colspan=\"2\""));
            assert!(saved.contains("<td><p>Edited merged neighbour</p></td>"));
            assert!(updates.read(cx).input_focused(window, cx));
            assert!(!updates.read(cx).histories["new"].undo.is_empty());
            window.press("secondary-z", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let saved = updates.read(cx).drafts["new"].source();
            assert!(saved.contains("colspan=\"2\""));
            assert!(saved.contains("<td><p>D</p></td>"), "{saved}");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn mention_picker_uses_exact_server_targets_and_retains_ineligible_existing_atoms(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let team = format!("team:{}", Uuid::from_u128(45));
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, _| {
                view.page.as_mut().unwrap().mention_targets = vec![
                    PostMentionTarget {
                        id: team.clone(),
                        label: "Support".into(),
                        kind: "team".into(),
                        can_mention: true,
                    },
                    PostMentionTarget {
                        id: "monday:team:5".into(),
                        label: "Support old".into(),
                        kind: "imported_team".into(),
                        can_mention: true,
                    },
                    PostMentionTarget {
                        id: Uuid::from_u128(46).to_string(),
                        label: "Support restricted".into(),
                        kind: "person".into(),
                        can_mention: false,
                    },
                ];
            });
            window.render_frame(cx);
            window.click("input-state", cx);
            window.input("@Su", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(
                updates
                    .read(cx)
                    .mention_candidates()
                    .iter()
                    .map(|target| target.id.as_str())
                    .collect::<Vec<_>>(),
                vec![team.as_str()]
            );
            window.click(format!("updates-mention-{team}"), cx);
            assert_eq!(updates.read(cx).drafts["new"].body, "@Support ");
            assert_eq!(updates.read(cx).drafts["new"].mentions[0].id, team);
            let source = updates.read(cx).drafts["new"].source();
            assert!(source.contains("data-label=\"Support\""));
            updates.update(cx, |view, _| {
                view.page.as_mut().unwrap().mention_targets.clear()
            });
            let state = updates.read(cx);
            assert_eq!(state.drafts["new"].source(), source);
            let recovered: Draft =
                serde_json::from_str(&serde_json::to_string(&state.drafts["new"]).unwrap())
                    .unwrap();
            assert_eq!(recovered.mentions[0].id, team);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn saved_display_uses_canonical_html_while_editor_and_native_sources_keep_their_conditions(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let post = ConversationPost {
            id: Uuid::from_u128(81),
            parent_id: None,
            author_id: Uuid::from_u128(3),
            author_name: "Alice".into(),
            body: "<p>**once**</p>".into(),
            body_format: "editor".into(),
            html: Some("<p><strong>once</strong></p>".into()),
            mention_ids: Vec::new(),
            files: Vec::new(),
            created_at: "2026-12-12T00:00:00Z".into(),
            edited: false,
            pinned: false,
            can_edit: true,
            historical: false,
            reactions: Vec::new(),
            reply_count: 0,
        };
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, _| {
                view.page.as_mut().unwrap().posts.push(post.clone());
                view.page.as_mut().unwrap().total_count = 1;
            });
            window.render_frame(cx);
            let accepted = window.find(format!("update-html-{}-paragraph-0", post.id));
            assert!(accepted.visible());
            assert_eq!(accepted.label(), Some("once"));
            updates.update(cx, |view, cx| {
                view.open_editor(Some(post.clone()), None, window, cx)
            });
            assert_eq!(
                updates.read(cx).drafts[&updates.read(cx).editor].source(),
                post.body
            );
            assert_eq!(updates.read(cx).input.read(cx).value().as_ref(), "**once**");
            let mut legacy = post.clone();
            legacy.id = Uuid::from_u128(82);
            legacy.body = "**once** **literal**".into();
            legacy.body_format = "markdown".into();
            legacy.html = Some("<p><strong>once</strong> **literal**</p>".into());
            updates.update(cx, |view, cx| {
                view.page.as_mut().unwrap().posts.push(legacy.clone());
                view.open_editor(Some(legacy), None, window, cx);
            });
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            assert_eq!(draft.body, "once **literal**");
            assert_eq!(draft.accepted_format.as_deref(), Some("editor"));
            assert!(
                draft
                    .marks
                    .iter()
                    .any(|mark| mark.kind == MarkKind::AcceptedText)
            );
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.press("end", cx);
            window.input(" new", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            let inserted = draft.body.find(" new").unwrap();
            assert!(
                !draft
                    .marks
                    .iter()
                    .any(|mark| mark.kind == MarkKind::AcceptedText && mark.end > inserted)
            );
            let mut native = post.clone();
            native.id = Uuid::from_u128(83);
            native.body = "**native**".into();
            native.body_format = "markdown".into();
            native.html = Some("<p><strong>native</strong></p>".into());
            updates.update(cx, |view, cx| {
                view.desktop = false;
                view.rich_mobile = false;
                view.page.as_mut().unwrap().posts.push(native.clone());
                view.open_editor(Some(native), None, window, cx);
            });
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            assert_eq!(draft.body, "**native**");
            assert!(!draft.rich);
            assert!(draft.document.is_none());
            assert_eq!(draft.accepted_format.as_deref(), Some("markdown"));
            updates.update(cx, |view, cx| view.enter_rich(window, cx));
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            assert_eq!(draft.body, "native");
            assert_eq!(draft.accepted_format.as_deref(), Some("editor"));
            assert!(
                draft
                    .marks
                    .iter()
                    .any(|mark| mark.kind == MarkKind::AcceptedText)
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_composer_mentions_use_atomic_references_and_keyboard_selection(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.input("@Al", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find(format!("updates-mention-{}", Uuid::from_u128(3)))
                    .visible()
            );
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let state = updates.read(cx);
            assert_eq!(state.input.read(cx).tokens().len(), 1);
            assert_eq!(
                state.drafts["new"].mentions[0].id,
                Uuid::from_u128(3).to_string()
            );
            assert!(
                state.drafts["new"]
                    .source()
                    .contains("data-id=\"00000000-0000-0000-0000-000000000003\"")
            );
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some("@Alice ")
            );
            window.press("left", cx);
            assert_eq!(updates.read(cx).input.read(cx).selected_range(), 6..6);
            window.press("left", cx);
            assert_eq!(updates.read(cx).input.read(cx).selected_range(), 0..0);
            window.press("right", cx);
            assert_eq!(updates.read(cx).input.read(cx).selected_range(), 6..6);
            window.press("shift-left", cx);
            assert_eq!(updates.read(cx).input.read(cx).selected_range(), 0..6);
            window.press("backspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let state = updates.read(cx);
            assert_eq!(state.drafts["new"].body, " ");
            assert!(
                state.drafts["new"].mentions.is_empty(),
                "deleting a mention removes its notification target with the whole token"
            );
            window.press("secondary-z", cx);
            window.press("end", cx);
            window.press("left", cx);
            window.press("backspace", cx);
            assert_eq!(updates.read(cx).drafts["new"].body, "@ ");
            assert!(updates.read(cx).drafts["new"].mentions.is_empty());
            assert_eq!(updates.read(cx).input.read(cx).selected_range(), 1..1);
            window.press("secondary-z", cx);
            assert_eq!(updates.read(cx).drafts["new"].body, "@Alice ");
            assert_eq!(updates.read(cx).input.read(cx).selected_range(), 6..6);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_legacy_html_edit_preserves_accepted_text_provenance(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        let source = "<p><strong>A &amp; B</strong> &#x1f600;</p>";
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let post = ConversationPost {
                    id: Uuid::from_u128(8),
                    parent_id: None,
                    author_id: Uuid::from_u128(3),
                    author_name: "Alice".into(),
                    body: source.into(),
                    html: None,
                    body_format: "html".into(),
                    mention_ids: Vec::new(),
                    files: Vec::new(),
                    created_at: "2026-12-12T00:00:00Z".into(),
                    edited: false,
                    pinned: false,
                    can_edit: true,
                    historical: false,
                    reactions: Vec::new(),
                    reply_count: 0,
                };
                view.page.as_mut().unwrap().posts.push(post.clone());
                view.page.as_mut().unwrap().total_count = 1;
                view.open_editor(Some(post), None, window, cx);
            });
            window.render_frame(cx);
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some("A & B 😀")
            );
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            assert_eq!(
                draft.source(),
                composer::accepted_editor_html(source),
                "legacy rendered HTML enters editor format with protected old text"
            );
            assert_eq!(draft.accepted_format.as_deref(), Some("editor"));
            assert_eq!(
                state.input.read(cx).decorations()[0].style.font_weight,
                Some(FontWeight::BOLD)
            );
            window.press("secondary-a", cx);
            window.click(
                Updates::composer_control_id("updates-format-link", &updates.read(cx).editor),
                cx,
            );
            window.input("javascript:alert(1)", cx);
            window.click("updates-link-insert", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let state = updates.read(cx);
            assert!(state.error.as_deref().unwrap().contains("https://"));
            assert_eq!(
                state.drafts[&state.editor].source(),
                composer::accepted_editor_html(source)
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_composer_edits_table_cells_without_flattening_and_recovers_structure(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let source = "<table><tr><td>A &amp; B</td></tr></table>";
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.session = Session::unavailable().with_file_picker(|_, _| {
                    Box::pin(async {
                        Ok(Some(vec![crate::session::SelectedFile::new(
                            "extra.txt".into(),
                            1,
                            || Box::pin(async { Ok(vec![1]) }),
                        )]))
                    })
                });
                let post = ConversationPost {
                    id: Uuid::from_u128(9),
                    parent_id: None,
                    author_id: Uuid::from_u128(3),
                    author_name: "Alice".into(),
                    body: source.into(),
                    html: None,
                    body_format: "html".into(),
                    mention_ids: Vec::new(),
                    files: Vec::new(),
                    created_at: "2026-12-12T00:00:00Z".into(),
                    edited: false,
                    pinned: false,
                    can_edit: true,
                    historical: false,
                    reactions: Vec::new(),
                    reply_count: 0,
                };
                view.page.as_mut().unwrap().posts.push(post.clone());
                view.page.as_mut().unwrap().total_count = 1;
                view.open_editor(Some(post.clone()), None, window, cx);
                let mut retained = serde_json::to_value(&view.drafts[&view.editor]).unwrap();
                retained.as_object_mut().unwrap().remove("document");
                retained["readonly_rich"] = serde_json::Value::Bool(true);
                view.drafts.insert(
                    view.editor.clone(),
                    serde_json::from_value(retained).unwrap(),
                );
                view.open_editor(Some(post), None, window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("updates-document").visible());
            assert_eq!(
                window
                    .find(Updates::composer_control_id(
                        "input-state",
                        &updates.read(cx).editor
                    ))
                    .value(),
                Some("A & B")
            );
            assert_ne!(
                window
                    .find(Updates::composer_control_id(
                        "updates-formatting",
                        &updates.read(cx).editor
                    ))
                    .disabled(),
                Some(true)
            );
            assert_ne!(
                window
                    .find(Updates::composer_control_id(
                        "updates-attach",
                        &updates.read(cx).editor
                    ))
                    .disabled(),
                Some(true)
            );
            window.click(
                Updates::composer_control_id("updates-attach", &updates.read(cx).editor),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            let attached_source = draft.source();
            assert!(attached_source.starts_with("<table><tr><td>"));
            assert!(attached_source.contains("data-reference-attachment"));
            assert!(attached_source.contains("A &amp; B"));
            assert_eq!(draft.accepted_format, None);
            assert_eq!(draft.attachments[0].name, "extra.txt");
            let saved = serde_json::to_string(draft).unwrap();
            let recovered: Draft = serde_json::from_str(&saved).unwrap();
            assert_eq!(recovered.source(), attached_source);
            assert_eq!(recovered.accepted_format, None);
            assert!(recovered.attachments[0].selected.is_none());
            window.click(
                Updates::composer_control_id("input-state", &updates.read(cx).editor),
                cx,
            );
            window.press("secondary-a", cx);
            window.input("Edited cell", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            assert!(
                draft
                    .source()
                    .contains("<table><tr><td><p>Edited cell</p></td></tr></table><p></p>")
            );
            let recovered: Draft =
                serde_json::from_str(&serde_json::to_string(draft).unwrap()).unwrap();
            assert_eq!(recovered.source(), draft.source());
            window.click(
                Updates::composer_control_id("updates-cancel", &updates.read(cx).editor),
                cx,
            );
        })
        .unwrap();
        cx.update_window(window, |_, _, cx| {
            let state = updates.read(cx);
            assert_eq!(state.editor, "new");
            assert!(
                state.expanded,
                "cancelling an edit preserves the independently expanded root composer"
            );
            assert_eq!(
                state.drafts[&format!("edit-{}", Uuid::from_u128(9))].source(),
                "<table><tr><td><p>Edited cell</p></td></tr></table><p></p>"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn bounded_reply_root_loads_next_page_keeping_draft_order_and_scroll(cx: &mut TestAppContext) {
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let root = Uuid::from_u128(REPLY_ROOT);
        let page = reply_page_with(board, item, 1, 150, 100);
        assert!(
            page.clone().checked(board, item, 0).is_ok(),
            "ConversationPage validation accepts a bounded reply slice with reply_count"
        );
        let slice = reply_slice(board, item, 1, 150, 100, 50, true);
        assert!(
            slice.clone().checked(board, item, root, 100).is_ok(),
            "ConversationReplies validation accepts the next page"
        );
        let transport = RepliesTransport::new();
        transport.replies.borrow_mut().push_back(Ok(slice));
        let (gate_tx, gate_rx) = futures::channel::oneshot::channel();
        *transport.gate.borrow_mut() = Some(gate_rx);
        let (window, updates) = visit_with_session(cx, Session::new(transport.clone()));
        use_tall_reply_window(cx, window);

        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.page = Some(page);
                cx.notify();
            });
            window.render_frame(cx);
            window.click("input-state", cx);
            window.input("Keep this draft", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(updates.read(cx).drafts["new"].body, "Keep this draft");
            let max = updates.read(cx).scroll.max_offset();
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(point(px(0.), max.y));
                cx.notify();
            });
            window.render_frame(cx);
            let more = window.find(format!("updates-more-replies-{root}"));
            assert_eq!(more.label(), Some("Load more replies (150)"));
            assert!(
                more.visible(),
                "the button is visible at the end of the thread"
            );
            assert_ne!(more.disabled(), Some(true));
            window.click(format!("updates-more-replies-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let scroll_before = {
            let mut before = point(px(0.), px(0.));
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(&*transport.reads.borrow(), &[(root, 100)]);
                let loading = window.find(format!("updates-more-replies-{root}"));
                assert_eq!(
                    loading.disabled(),
                    Some(true),
                    "the button is disabled while its page is loading"
                );
                assert_eq!(loading.label(), Some("Load more replies (150)"));
                let state = updates.read(cx);
                before = state.scroll.offset();
                assert_eq!(state.drafts["new"].body, "Keep this draft");
                assert_eq!(
                    state
                        .page
                        .as_ref()
                        .unwrap()
                        .posts
                        .iter()
                        .filter(|post| post.parent_id == Some(root))
                        .count(),
                    100
                );
            })
            .unwrap();
            before
        };
        gate_tx.send(()).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            assert!(state.reply_requests.is_empty());
            let page = state.page.as_ref().unwrap();
            assert_eq!(
                page.posts
                    .iter()
                    .filter(|post| post.parent_id == Some(root))
                    .count(),
                150,
                "the second reply page merged into the root"
            );
            assert_eq!(
                page.posts
                    .iter()
                    .find(|post| post.id == root)
                    .unwrap()
                    .reply_count,
                150
            );
            assert_eq!(state.drafts["new"].body, "Keep this draft");
            assert_eq!(state.scroll.offset(), scroll_before);
            assert!(
                window
                    .try_find(format!("updates-more-replies-{root}"))
                    .is_none()
            );
            let first_new = window
                .find(format!("update-{}", Uuid::from_u128(1100)))
                .bounds()
                .top();
            let last_new = window
                .find(format!("update-{}", Uuid::from_u128(1149)))
                .bounds()
                .top();
            assert!(
                first_new < last_new,
                "replies returned out of order still render sorted by created_at/id"
            );
            assert!(
                window
                    .find(format!("update-{}", Uuid::from_u128(1099)))
                    .bounds()
                    .top()
                    < first_new
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn reply_count_overflow_shows_load_more_only_where_replies_render(cx: &mut TestAppContext) {
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let root = Uuid::from_u128(REPLY_ROOT);
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.page = Some(reply_page_with(board, item, 1, 5, 2));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(
                window.find(format!("updates-more-replies-{root}")).label(),
                Some("Load more replies (5)"),
                "the label shows the root's total reply count"
            );
            for (desktop, rich_mobile, thread, shown) in [
                (true, false, None, true),
                (false, true, None, true),
                (false, false, Some(root), true),
                (false, false, None, false),
            ] {
                updates.update(cx, |view, cx| {
                    view.desktop = desktop;
                    view.rich_mobile = rich_mobile;
                    view.thread = thread;
                    view.expanded = desktop || rich_mobile;
                    cx.notify();
                });
                window.render_frame(cx);
                assert_eq!(
                    window
                        .try_find(format!("updates-more-replies-{root}"))
                        .is_some(),
                    shown,
                    "desktop={desktop} rich_mobile={rich_mobile} thread={thread:?}"
                );
            }
            updates.update(cx, |view, cx| {
                view.desktop = true;
                view.rich_mobile = false;
                view.thread = None;
                view.expanded = true;
                view.page = Some(reply_page_with(board, item, 1, 2, 2));
                cx.notify();
            });
            window.render_frame(cx);
            assert!(
                window
                    .try_find(format!("updates-more-replies-{root}"))
                    .is_none(),
                "all replies loaded hides the button"
            );
            updates.update(cx, |view, cx| {
                view.page = Some(reply_page_with(board, item, 1, 0, 0));
                cx.notify();
            });
            window.render_frame(cx);
            assert!(
                window
                    .try_find(format!("updates-more-replies-{root}"))
                    .is_none(),
                "zero/no reply_count hides the button"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn reply_page_failure_keeps_the_button_and_retry_loads_the_page(cx: &mut TestAppContext) {
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let root = Uuid::from_u128(REPLY_ROOT);
        let transport = RepliesTransport::new();
        transport
            .replies
            .borrow_mut()
            .push_back(Err(EditError::Transport));
        transport
            .replies
            .borrow_mut()
            .push_back(Ok(reply_slice(board, item, 1, 150, 100, 50, false)));
        let (window, updates) = visit_with_session(cx, Session::new(transport.clone()));
        use_tall_reply_window(cx, window);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.page = Some(reply_page_with(board, item, 1, 150, 100));
                cx.notify();
            });
            window.render_frame(cx);
            let max = updates.read(cx).scroll.max_offset();
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(point(px(0.), max.y));
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("updates-more-replies-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let state = updates.read(cx);
            assert!(state.error.is_some());
            assert!(
                window
                    .find("updates-error")
                    .label()
                    .unwrap()
                    .starts_with("Could not load replies.")
            );
            assert!(
                window.find("updates-retry").visible(),
                "the existing retry action remains"
            );
            assert!(!state.reply_requests.contains_key(&root));
            assert_eq!(
                state
                    .page
                    .as_ref()
                    .unwrap()
                    .posts
                    .iter()
                    .filter(|post| post.parent_id == Some(root))
                    .count(),
                100
            );
            let more = window.find(format!("updates-more-replies-{root}"));
            assert_eq!(more.label(), Some("Load more replies (150)"));
            assert_ne!(more.disabled(), Some(true), "the same button can retry");
            let max = updates.read(cx).scroll.max_offset();
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(point(px(0.), max.y));
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("updates-more-replies-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            assert_eq!(
                state
                    .page
                    .as_ref()
                    .unwrap()
                    .posts
                    .iter()
                    .filter(|post| post.parent_id == Some(root))
                    .count(),
                150
            );
            assert!(
                window
                    .try_find(format!("updates-more-replies-{root}"))
                    .is_none()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn newer_reply_page_advances_item_revision_and_merges(cx: &mut TestAppContext) {
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let root = Uuid::from_u128(REPLY_ROOT);
        let transport = RepliesTransport::new();
        transport
            .replies
            .borrow_mut()
            .push_back(Ok(reply_slice(board, item, 2, 150, 100, 50, false)));
        let (window, updates) = visit_with_session(cx, Session::new(transport.clone()));
        use_tall_reply_window(cx, window);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.page = Some(reply_page_with(board, item, 1, 150, 100));
                cx.notify();
            });
            window.render_frame(cx);
            let max = updates.read(cx).scroll.max_offset();
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(point(px(0.), max.y));
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("updates-more-replies-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            let page = state.page.as_ref().unwrap();
            assert_eq!(
                page.item_revision, 2,
                "a newer reply snapshot advances the page revision"
            );
            assert_eq!(
                page.posts
                    .iter()
                    .filter(|post| post.parent_id == Some(root))
                    .count(),
                150
            );
            assert!(
                window
                    .try_find(format!("updates-more-replies-{root}"))
                    .is_none()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn older_reply_page_surfaces_retry_without_merging(cx: &mut TestAppContext) {
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let root = Uuid::from_u128(REPLY_ROOT);
        let transport = RepliesTransport::new();
        transport
            .replies
            .borrow_mut()
            .push_back(Ok(reply_slice(board, item, 1, 150, 100, 50, false)));
        transport
            .replies
            .borrow_mut()
            .push_back(Ok(reply_slice(board, item, 2, 150, 100, 50, false)));
        let (window, updates) = visit_with_session(cx, Session::new(transport.clone()));
        use_tall_reply_window(cx, window);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.page = Some(reply_page_with(board, item, 2, 150, 100));
                cx.notify();
            });
            window.render_frame(cx);
            let max = updates.read(cx).scroll.max_offset();
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(point(px(0.), max.y));
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("updates-more-replies-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let state = updates.read(cx);
            assert_eq!(
                state.error.as_deref(),
                Some("Could not load replies. Refresh updates and try again.")
            );
            assert!(
                window
                    .find("updates-error")
                    .label()
                    .unwrap()
                    .starts_with("Could not load replies.")
            );
            let page = state.page.as_ref().unwrap();
            assert_eq!(
                page.item_revision, 2,
                "an older snapshot must not rewind the page"
            );
            assert_eq!(
                page.posts
                    .iter()
                    .filter(|post| post.parent_id == Some(root))
                    .count(),
                100
            );
            let more = window.find(format!("updates-more-replies-{root}"));
            assert_eq!(more.label(), Some("Load more replies (150)"));
            assert_ne!(more.disabled(), Some(true), "the button stays retryable");
            let max = updates.read(cx).scroll.max_offset();
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(point(px(0.), max.y));
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("updates-more-replies-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            let page = state.page.as_ref().unwrap();
            assert_eq!(page.item_revision, 2);
            assert_eq!(
                page.posts
                    .iter()
                    .filter(|post| post.parent_id == Some(root))
                    .count(),
                150
            );
            assert!(
                window
                    .try_find(format!("updates-more-replies-{root}"))
                    .is_none()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn refreshing_updates_discards_an_in_flight_reply_page_and_new_page_merges(
        cx: &mut TestAppContext,
    ) {
        let board = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let root = Uuid::from_u128(REPLY_ROOT);
        let transport = RepliesTransport::new();
        transport
            .conversation
            .borrow_mut()
            .push_back(Ok(reply_page_with(board, item, 2, 150, 100)));
        transport
            .replies
            .borrow_mut()
            .push_back(Ok(reply_slice(board, item, 1, 150, 100, 50, false)));
        transport
            .replies
            .borrow_mut()
            .push_back(Ok(reply_slice(board, item, 2, 150, 100, 50, false)));
        let (gate_tx, gate_rx) = futures::channel::oneshot::channel();
        *transport.gate.borrow_mut() = Some(gate_rx);
        let (window, updates) = visit_with_session(cx, Session::new(transport.clone()));
        use_tall_reply_window(cx, window);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.page = Some(reply_page_with(board, item, 1, 150, 100));
                cx.notify();
            });
            window.render_frame(cx);
            let max = updates.read(cx).scroll.max_offset();
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(point(px(0.), max.y));
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("updates-more-replies-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(&*transport.reads.borrow(), &[(root, 100)]);
            assert!(updates.read(cx).reply_requests.contains_key(&root));
            updates.update(cx, |view, cx| view.load(0, window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        let _ = gate_tx.send(());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            let page = state.page.as_ref().unwrap();
            assert_eq!(page.item_revision, 2, "refresh replaced the page");
            assert_eq!(
                page.posts
                    .iter()
                    .filter(|post| post.parent_id == Some(root))
                    .count(),
                100,
                "the stale reply page did not merge"
            );
            assert!(state.reply_requests.is_empty());
            let max = updates.read(cx).scroll.max_offset();
            updates.update(cx, |view, cx| {
                view.scroll.set_offset(point(px(0.), max.y));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(
                window.find(format!("updates-more-replies-{root}")).label(),
                Some("Load more replies (150)")
            );
            window.click(format!("updates-more-replies-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            let page = state.page.as_ref().unwrap();
            assert_eq!(page.item_revision, 2);
            assert_eq!(
                page.posts
                    .iter()
                    .filter(|post| post.parent_id == Some(root))
                    .count(),
                150
            );
            assert!(
                window
                    .try_find(format!("updates-more-replies-{root}"))
                    .is_none()
            );
        })
        .unwrap();
    }

    struct ScheduleTransport {
        scheduled: RefCell<Vec<SchedulePostInput>>,
        results: RefCell<VecDeque<Result<boardcraft_client::ScheduledPost, EditError>>>,
        pages: RefCell<usize>,
    }

    impl ScheduleTransport {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                scheduled: RefCell::new(Vec::new()),
                results: RefCell::new(VecDeque::new()),
                pages: RefCell::new(0),
            })
        }
    }

    fn synthetic_scheduled(input: &SchedulePostInput) -> boardcraft_client::ScheduledPost {
        boardcraft_client::ScheduledPost {
            id: input.id,
            item_id: Uuid::from_u128(2),
            parent_id: input.parent_id,
            author_id: Uuid::from_u128(3),
            html: input.html.clone(),
            body_source: String::new(),
            body_format: input.format.clone(),
            scheduled_at: input.scheduled_at.clone(),
            state: boardcraft_client::ScheduledPostState::Pending,
            revision: 1,
            created_at: "2026-12-16T00:00:00Z".into(),
            published_at: None,
            next_attempt_at: None,
            attempts: 0,
            automatic_attempts: 0,
            error: None,
            files: Vec::new(),
        }
    }

    impl AutomationTransport for ScheduleTransport {
        fn catalog(&self, _: Uuid) -> AutomationFuture<AutomationCatalog> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn rules(&self, _: Uuid, _: bool, _: i64) -> AutomationFuture<Vec<AutomationRule>> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn history(
            &self,
            _: Uuid,
            _: Option<String>,
            _: i64,
        ) -> AutomationFuture<AutomationHistory> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn save(&self, _: Uuid, _: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_enabled(
            &self,
            _: Uuid,
            _: String,
            _: i64,
            _: bool,
        ) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_archived(
            &self,
            _: Uuid,
            _: String,
            _: i64,
            _: bool,
        ) -> AutomationFuture<AutomationRule> {
            Box::pin(async { Err(EditError::Transport) })
        }
    }

    impl BoardTransport for ScheduleTransport {
        fn table(&self, _: Uuid) -> BoardFuture<boardcraft_client::MainTableRead> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn command(&self, _: Uuid, _: boardcraft_client::TableCommand) -> BoardFuture<()> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn recovery(
            &self,
            _: Uuid,
            _: boardcraft_client::RecoveryRequest,
        ) -> BoardFuture<boardcraft_client::ArchiveRead> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn name_for_retry(&self, _: Uuid, _: Uuid) -> BoardFuture<boardcraft_client::SavedItem> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn rename(
            &self,
            _: Uuid,
            _: Uuid,
            _: boardcraft_client::NameEdit,
        ) -> BoardFuture<boardcraft_client::SavedItem> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_status(&self, _: Uuid) -> BoardFuture<boardcraft_client::StatusTable> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn set_status(
            &self,
            _: Uuid,
            _: Uuid,
            _: Uuid,
            _: boardcraft_client::StatusEdit,
        ) -> BoardFuture<boardcraft_client::StatusCell> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_status_labels(
            &self,
            _: Uuid,
            _: Uuid,
        ) -> BoardFuture<boardcraft_client::StatusLabels> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn save_status_label(
            &self,
            _: Uuid,
            _: Uuid,
            _: String,
            _: boardcraft_client::StatusLabelEdit,
        ) -> BoardFuture<boardcraft_client::SavedStatusLabel> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_label_draft(&self, _: String) -> BoardFuture<Option<String>> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn update_label_draft(
            &self,
            _: String,
            _: Option<String>,
            _: Option<String>,
        ) -> BoardFuture<bool> {
            Box::pin(async { Err(EditError::Transport) })
        }
        fn read_conversation(&self, _: Uuid, _: Uuid, _: u32) -> BoardFuture<ConversationPage> {
            *self.pages.borrow_mut() += 1;
            Box::pin(async {
                Ok(ConversationPage {
                    board_id: Uuid::from_u128(1),
                    item_id: Uuid::from_u128(2),
                    item_revision: 1,
                    total_count: 0,
                    offset: 0,
                    has_more: false,
                    can_write: true,
                    mention_targets: Vec::new(),
                    posts: Vec::new(),
                })
            })
        }
        fn schedule_post(
            &self,
            _: Uuid,
            _: Uuid,
            input: SchedulePostInput,
        ) -> BoardFuture<boardcraft_client::ScheduledPost> {
            let result = self
                .results
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| Ok(synthetic_scheduled(&input)));
            self.scheduled.borrow_mut().push(input);
            Box::pin(async move { result })
        }
    }

    fn open_custom_schedule(
        cx: &mut TestAppContext,
        window: AnyWindowHandle,
        updates: &Entity<Updates>,
        key: &str,
        value: &str,
    ) {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("updates-schedule-summary", key),
                cx,
            );
            window.render_frame(cx);
            window.click("updates-schedule-custom", cx);
            window.render_frame(cx);
            assert!(
                window
                    .find(Updates::composer_control_id("updates-schedule-time", key))
                    .visible()
            );
            let picker = updates.read(cx).schedule_time.clone();
            picker.update(cx, |input, cx| {
                input.set_date_time(DateTime::Single(value.parse().ok()), window, cx)
            });
            window.render_frame(cx);
            window.click(
                Updates::composer_control_id("updates-schedule-confirm", key),
                cx,
            );
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_composer_preset_payload_refreshes_updates_and_shows_status(
        cx: &mut TestAppContext,
    ) {
        let transport = ScheduleTransport::new();
        let session = Session::new(transport.clone());
        let expected = scheduled_preset(&session, false);
        let (window, updates) = visit_with_session(cx, session);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("input-state", cx);
            window.input("Plan tomorrow", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let draft_id = cx
            .update_window(window, |_, _, cx| updates.read(cx).drafts["new"].id)
            .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("updates-schedule-summary", cx);
            window.render_frame(cx);
            let tomorrow = window.find("updates-schedule-tomorrow");
            assert!(tomorrow.label().unwrap().starts_with("Tomorrow at "));
            assert!(tomorrow.label().unwrap().contains("(browser local)"));
            assert!(
                window
                    .find("updates-schedule-monday")
                    .label()
                    .unwrap()
                    .starts_with("Monday at ")
            );
            assert_eq!(
                window.find("updates-schedule-custom").label(),
                Some("Custom time")
            );
            assert!(window.find("updates-schedule-menu").visible());
            window.click("updates-schedule-tomorrow", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let inputs = transport.scheduled.borrow();
            assert_eq!(inputs.len(), 1);
            let input = &inputs[0];
            assert_eq!(input.id, draft_id);
            assert_eq!(input.parent_id, None);
            assert_eq!(input.expected_revision, 1);
            assert_eq!(input.scheduled_at, expected);
            assert_eq!(input.format, "editor");
            assert!(input.html.contains("Plan tomorrow"));
            assert!(input.attachments.is_empty());
            drop(inputs);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            assert!(state.drafts["new"].body.is_empty());
            assert!(state.scheduled_notice);
            assert_eq!(
                window.find("updates-scheduled-notice").label(),
                Some("Your message is scheduled.")
            );
            assert!(window.find("updates-see-scheduled").visible());
            assert_eq!(*transport.pages.borrow(), 1);
            assert!(window.try_find("updates-schedule-menu").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_composer_reply_custom_time_uses_root_id_and_revision(cx: &mut TestAppContext) {
        let transport = ScheduleTransport::new();
        let (window, updates) = visit_with_session(cx, Session::new(transport.clone()));
        let root = Uuid::from_u128(REPLY_ROOT);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let mut page = reply_page_with(Uuid::from_u128(1), Uuid::from_u128(2), 4, 0, 0);
                page.posts = vec![reply_root(0)];
                view.page = Some(page);
                view.set_context(
                    "Item".into(),
                    "Board".into(),
                    vec![DirectoryUser {
                        id: Uuid::from_u128(3),
                        username: "Alice".into(),
                        email: "alice@example.invalid".into(),
                        role: "Member".into(),
                        active: true,
                        teams: Vec::new(),
                    }],
                    cx,
                );
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("update-reply-{root}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let key = cx
            .update_window(window, |_, _, cx| updates.read(cx).editor.clone())
            .unwrap();
        assert!(key.starts_with("reply-"));
        let draft_id = cx
            .update_window(window, |_, _, cx| updates.read(cx).drafts[&key].id)
            .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(Updates::composer_control_id("input-state", &key), cx);
            window.input("Reply plan", cx);
        })
        .unwrap();
        cx.run_until_parked();
        open_custom_schedule(cx, window, &updates, &key, "2099-05-06T07:08:00");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let inputs = transport.scheduled.borrow();
            assert_eq!(inputs.len(), 1);
            let input = &inputs[0];
            assert_eq!(input.id, draft_id);
            assert_eq!(input.parent_id, Some(root));
            assert_eq!(input.expected_revision, 4);
            assert_eq!(input.scheduled_at, "2099-05-06T07:08:00Z");
            assert_eq!(input.format, "editor");
            assert!(input.html.contains("Reply plan"));
            drop(inputs);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            assert!(!state.drafts.contains_key(&key));
            assert!(state.scheduled_notice);
            assert!(window.find("updates-see-scheduled").visible());
        })
        .unwrap();
    }

    #[test]
    fn scheduled_local_picker_chooses_the_earlier_overlap_and_advances_across_gaps() {
        let parse = |raw| crate::inbox::instant_millis(raw).unwrap();
        let spring = parse("2027-03-14T07:00:00Z");
        let autumn = parse("2027-11-07T06:00:00Z");
        let session = Session::unavailable().with_local_offset_at(move |instant| {
            Some(if (spring..autumn).contains(&instant) {
                -240
            } else {
                -300
            })
        });
        assert_eq!(
            scheduled_utc(&session, parse("2027-03-14T02:30:00Z")),
            "2027-03-14T07:30:00Z"
        );
        assert_eq!(
            scheduled_utc(&session, parse("2027-11-07T01:30:00Z")),
            "2027-11-07T05:30:00Z"
        );
    }

    #[gpui_kit::test]
    fn scheduled_composer_custom_time_validates_and_send_now_clears_scheduled_mode(
        cx: &mut TestAppContext,
    ) {
        let transport = ScheduleTransport::new();
        transport
            .results
            .borrow_mut()
            .push_back(Err(EditError::Transport));
        let (window, updates) = visit_with_session(
            cx,
            Session::new(transport.clone()).with_local_offset(|| Some(600)),
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("input-state", cx);
            window.input("Custom plan", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("updates-schedule-summary", cx);
            window.render_frame(cx);
            window.click("updates-schedule-custom", cx);
            window.render_frame(cx);
            assert!(window.find("updates-schedule-time").visible());
            let picker = updates.read(cx).schedule_time.clone();
            assert!(picker.read(cx).date_time().start().is_none());
            assert_eq!(window.find("updates-submit").label(), Some("Update"));
            assert!(updates.read(cx).schedule_custom.is_some());
            picker.update(cx, |input, cx| {
                input.set_date_time(
                    DateTime::Single("2000-01-01T00:00:00".parse().ok()),
                    window,
                    cx,
                )
            });
            window.render_frame(cx);
            window.click("updates-schedule-confirm", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("updates-error").label(),
                Some("Choose a time in the future.")
            );
            assert_eq!(window.find("updates-submit").label(), Some("Update"));
            picker.update(cx, |input, cx| {
                input.set_date_time(
                    DateTime::Single("2099-03-04T05:06:00".parse().ok()),
                    window,
                    cx,
                )
            });
            window.render_frame(cx);
            window.click("updates-schedule-confirm", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("updates-submit").label(),
                Some("Schedule update")
            );
            assert!(window.find("updates-scheduled-at").visible());
            assert_eq!(
                transport.scheduled.borrow()[0].scheduled_at,
                "2099-03-03T19:06:00Z"
            );
            window.click("updates-schedule-change", cx);
            window.render_frame(cx);
            assert_eq!(
                updates.read(cx).schedule_time.read(cx).date_time(),
                DateTime::Single("2099-03-04T05:06:00".parse().ok())
            );
            window.click("updates-schedule-cancel", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("updates-submit").label(),
                Some("Schedule update")
            );
            window.click("updates-schedule-now", cx);
            window.render_frame(cx);
            assert_eq!(window.find("updates-submit").label(), Some("Update"));
            assert!(window.try_find("updates-scheduled-at").is_none());
            assert_eq!(updates.read(cx).drafts["new"].body, "Custom plan");
            assert_eq!(transport.scheduled.borrow().len(), 1);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_composer_failure_retains_draft_and_scheduled_time(cx: &mut TestAppContext) {
        let transport = ScheduleTransport::new();
        transport
            .results
            .borrow_mut()
            .push_back(Err(EditError::Transport));
        let (window, updates) = visit_with_session(cx, Session::new(transport.clone()));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("input-state", cx);
            window.input("Keep me", cx);
        })
        .unwrap();
        cx.run_until_parked();
        open_custom_schedule(cx, window, &updates, "new", "2099-06-07T08:09:00");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .find("updates-error")
                    .label()
                    .unwrap()
                    .starts_with("Could not schedule. Your draft is retained.")
            );
            let state = updates.read(cx);
            assert_eq!(state.drafts["new"].body, "Keep me");
            assert_eq!(
                state.drafts["new"].scheduled_at.as_deref(),
                Some("2099-06-07T08:09:00Z")
            );
            assert_eq!(
                window.find("updates-submit").label(),
                Some("Schedule update")
            );
            assert!(window.find("updates-scheduled-at").visible());
            assert!(!state.writing);
            window.click("updates-submit", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(transport.scheduled.borrow().len(), 2);
            let state = updates.read(cx);
            assert!(state.error.is_none());
            assert!(state.drafts["new"].body.is_empty());
            assert!(state.scheduled_notice);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn scheduled_composer_rejects_more_than_one_attachment_and_keeps_draft(
        cx: &mut TestAppContext,
    ) {
        let transport = ScheduleTransport::new();
        let (window, updates) = visit_with_session(cx, Session::new(transport.clone()));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("input-state", cx);
            window.input("Two files", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let draft = view.drafts.get_mut("new").unwrap();
                for name in ["one.txt", "two.txt"] {
                    draft.attachments.push(PendingAttachment {
                        id: Uuid::new_v4(),
                        name: name.into(),
                        size: 1,
                        selected: Some(crate::session::SelectedFile::new(
                            name.into(),
                            1,
                            || Box::pin(async { Ok(b"x".to_vec()) }),
                        )),
                    });
                }
                cx.notify();
            });
            window.render_frame(cx);
            window.click("updates-schedule-summary", cx);
            window.render_frame(cx);
            window.click("updates-schedule-tomorrow", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("updates-error").label(),
                Some("Scheduled updates currently accept one attachment. Send now to attach multiple files.")
            );
            assert!(transport.scheduled.borrow().is_empty());
            let state = updates.read(cx);
            assert_eq!(state.drafts["new"].body, "Two files");
            assert_eq!(state.drafts["new"].attachments.len(), 2);
            assert!(state.drafts["new"].scheduled_at.is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn nested_reply_mentions_author_once_and_preserves_draft(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        use_tall_reply_window(cx, window);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let page = view.page.as_mut().unwrap();
                page.posts = vec![reply_root(1), reply_post(52, Some(REPLY_ROOT), 1)];
                page.total_count = 1;
                cx.notify();
            });
            for _ in 0..2 {
                window.render_frame(cx);
                window.click(format!("update-reply-{}", Uuid::from_u128(52)), cx);
                let view = updates.read(cx);
                let draft = &view.drafts[&view.editor];
                assert_eq!(draft.parent_id, Some(Uuid::from_u128(REPLY_ROOT)));
                assert_eq!(draft.body, "@Alice ");
                assert_eq!(draft.mentions.len(), 1);
                assert_eq!(draft.mentions[0].id, Uuid::from_u128(3).to_string());
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rich_link_prefills_and_removes_at_caret_without_losing_bold(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                view.open_editor(None, None, window, cx);
                let draft = view.drafts.get_mut("new").unwrap();
                draft.body = "rust".into();
                for kind in [MarkKind::Bold, MarkKind::Link("https://example.org".into())] {
                    draft.marks.push(Mark {
                        start: 0,
                        end: 4,
                        kind,
                    });
                }
                view.sync_input(window, cx);
                view.input
                    .update(cx, |input, cx| input.set_selected_range(2..2, cx));
                cx.notify();
            });
            window.render_frame(cx);
            window.click("updates-format-link", cx);
            window.render_frame(cx);
            assert_eq!(
                updates.read(cx).link.read(cx).value().as_ref(),
                "https://example.org"
            );
            window.click("updates-link-remove", cx);
            let draft = &updates.read(cx).drafts["new"];
            assert_eq!(draft.marks.len(), 1);
            assert_eq!(draft.marks[0].kind, MarkKind::Bold);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn read_only_reactions_open_people_without_mutating(cx: &mut TestAppContext) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            let id = Uuid::from_u128(REPLY_ROOT);
            updates.update(cx, |view, cx| {
                let mut post = reply_root(0);
                post.reactions.push(boardcraft_client::PostReaction {
                    people: vec!["Alice".into()],
                    count: 1,
                    kind: "like".into(),
                    selected: false,
                });
                let page = view.page.as_mut().unwrap();
                page.can_write = false;
                page.posts = vec![post];
                page.total_count = 1;
                cx.notify();
            });
            window.render_frame(cx);
            window.click(format!("vote-{id}-like"), cx);
            window.render_frame(cx);
            assert!(window.find("close-reaction-people").visible());
            assert!(!updates.read(cx).writing);
            window.click("close-reaction-people", cx);
            assert!(updates.read(cx).reaction_people.is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn reaction_catalog_includes_choices_beyond_first_page(cx: &mut TestAppContext) {
        use boardcraft_client::REACTIONS;
        assert!(REACTIONS.len() > 60);
        let (window, updates) = visit_with_session(cx, Session::unavailable());
        let id = Uuid::from_u128(REPLY_ROOT);
        cx.update_window(window, |_, window, cx| {
            updates.update(cx, |view, cx| {
                let mut page = reply_page_with(Uuid::from_u128(1), Uuid::from_u128(2), 4, 0, 0);
                page.posts = vec![reply_root(0)];
                view.page = Some(page);
                view.reaction_picker = Some(id);
                cx.notify();
            });
            window.render_frame(cx);
            assert!(
                window
                    .try_find(format!("choose-{}", REACTIONS[60].0))
                    .is_some()
            );
            assert!(window.try_find("more-reactions").is_none());
        })
        .unwrap();
    }
}
