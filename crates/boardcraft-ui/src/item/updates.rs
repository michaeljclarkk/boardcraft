//! The one item conversation surface, with explicit desktop and phone presentation.
use super::{Session, UPDATES_EMPTY_BODY, UPDATES_EMPTY_TITLE};
use boardcraft_mobile_edit_client::{
    ChangePost, ConversationPage, ConversationPost, DirectoryUser, EditError, FileEntry,
    MAX_POST_ATTACHMENTS, MAXIMUM_FILE_BYTES, POST_ATTACHMENTS_LIMIT, POST_BODY_LIMIT,
    POST_PAGE_SIZE, PostAction, PostAttachment, SavePost,
};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, TestSupportExt, Window,
    base::{Disableable, Selectable},
    canvas,
    component::{
        ActiveTheme, Colorize, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        input::{
            InlineToken, Input, InputContent, InputEditsEvent, InputEvent, InputState,
            TextDecoration, Textarea, TextareaState,
        },
        menu::{DropdownMenu, PopupMenuItem},
        spinner::Spinner,
        text::TextView,
    },
    div, point,
    prelude::FluentBuilder,
    px,
};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use uuid::Uuid;

mod composer;
use composer::{Mark, MarkKind, Mention};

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

pub(super) enum UpdatesEvent {
    OpenFile(FileEntry),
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
    readonly_rich: bool,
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
            readonly_rich: false,
        }
    }

    fn content(&self) -> InputContent {
        let mut content = InputContent::new(self.body.clone());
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
            if self.rich {
                composer::html(&self.body, &self.marks, &self.mentions)
            } else {
                self.body.clone()
            }
        })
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

pub(super) struct Updates {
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
    write: Option<Task<()>>,
    thread: Option<Uuid>,
    editor: String,
    expanded: bool,
    input: Entity<TextareaState>,
    drafts: BTreeMap<String, Draft>,
    journal: Rc<RefCell<DraftJournal>>,
    input_subscription: Subscription,
    _edits_subscription: Subscription,
    scroll: ScrollHandle,
    conflict: bool,
    focus: FocusHandle,
    item_title: String,
    board_title: String,
    people: Vec<DirectoryUser>,
    picking: bool,
    show_formatting: bool,
    active_marks: Vec<MarkKind>,
    mention_query: Option<(usize, String)>,
    mention_index: usize,
    color: Entity<ColorPickerState>,
    _color_subscription: Subscription,
    link: Entity<InputState>,
    link_range: Option<std::ops::Range<usize>>,
    pending_write: bool,
}

impl Updates {
    pub(super) fn new(
        session: Session,
        board: Uuid,
        item: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        composer::register_fonts(cx);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder("Write an update")
        });
        let edits_subscription = cx.subscribe_in(
            &input,
            window,
            |view, _, event: &InputEditsEvent, _, _cx| {
                if let Some(draft) = view.drafts.get_mut(&view.editor) {
                    for (edit, text) in event.edits() {
                        composer::adjust(
                            &mut draft.marks,
                            edit.start_byte..edit.old_end_byte,
                            edit.new_end_byte - edit.start_byte,
                        );
                        for kind in &view.active_marks {
                            if edit.new_end_byte > edit.start_byte {
                                draft.marks.push(Mark {
                                    start: edit.start_byte,
                                    end: edit.new_end_byte,
                                    kind: kind.clone(),
                                });
                            }
                        }
                        composer::compact(&mut draft.marks);
                        draft.body = text.to_string();
                        draft.accepted_source = None;
                        draft.accepted_format = None;
                    }
                }
            },
        );
        let input_subscription = cx.subscribe_in(&input, window, |view, input, event, _, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let text = input.read(cx).value().to_string();
            if let Some(draft) = view.drafts.get_mut(&view.editor) {
                draft.body = text;
                draft.mentions = input
                    .read(cx)
                    .tokens()
                    .iter()
                    .filter_map(|span| {
                        let range = span.range();
                        Some(Mention {
                            start: range.start,
                            end: range.end,
                            id: span.token().id().parse().ok()?,
                            label: span.token().text().to_string(),
                        })
                    })
                    .collect();
            }
            view.update_mention_query(cx);
            view.decorate(cx);
            view.persist(cx);
            cx.notify();
        });
        let mut drafts = BTreeMap::new();
        drafts.insert("new".into(), Draft::blank(Uuid::new_v4(), None, 0));
        let color = cx.new(|cx| ColorPickerState::new(window, cx));
        let color_subscription = cx.subscribe_in(&color, window, |view, _, event, window, cx| {
            if let ColorPickerEvent::Change(Some(color)) = event {
                view.format(MarkKind::Color(color.to_hex()), window, cx);
            }
        });
        let link = cx.new(|cx| InputState::new(window, cx).placeholder("https://"));
        let view = Self {
            session,
            board,
            item,
            actor: None,
            desktop: false,
            page: None,
            loading: false,
            writing: false,
            error: None,
            request: None,
            write: None,
            thread: None,
            editor: "new".into(),
            expanded: false,
            input,
            drafts,
            journal: Rc::new(RefCell::new(DraftJournal::default())),
            input_subscription,
            _edits_subscription: edits_subscription,
            scroll: ScrollHandle::new(),
            conflict: false,
            focus: cx.focus_handle().tab_stop(true),
            item_title: String::new(),
            board_title: String::new(),
            people: Vec::new(),
            picking: false,
            show_formatting: true,
            active_marks: Vec::new(),
            mention_query: None,
            mention_index: 0,
            color,
            _color_subscription: color_subscription,
            link,
            link_range: None,
            pending_write: false,
        };
        view
    }

    pub(super) fn set_actor(&mut self, actor: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if actor.is_nil() || self.actor == Some(actor) {
            return;
        }
        if self.actor.is_some() {
            self.drafts.clear();
            self.drafts
                .insert("new".into(), Draft::blank(Uuid::new_v4(), None, 0));
            self.editor = "new".into();
            self.expanded = false;
            self.thread = None;
            self.page = None;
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
                        if let Some(saved) = &saved {
                            if let Ok(drafts) =
                                serde_json::from_str::<BTreeMap<String, Draft>>(saved)
                            {
                                for (key, draft) in drafts {
                                    if view.drafts.get(&key).is_none_or(|current| {
                                        current.body.is_empty() && current.attachments.is_empty()
                                    }) {
                                        view.drafts.insert(key, draft);
                                    }
                                }
                            }
                        }
                        view.journal.borrow_mut().stored = saved;
                        let text = view
                            .drafts
                            .get(&view.editor)
                            .map(Draft::content)
                            .unwrap_or_else(|| InputContent::new(""));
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
        if self.writing {
            return true;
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

    pub(super) fn count(&self) -> Option<u32> {
        self.page.as_ref().map(|page| page.total_count)
    }

    fn journal_key(&self) -> Option<String> {
        self.actor
            .map(|actor| format!("conversation:{actor}:{}:{}", self.board, self.item))
    }

    fn journal_wanted(&self) -> Option<String> {
        let drafts: BTreeMap<_, _> = self
            .drafts
            .iter()
            .filter(|(_, draft)| !draft.body.is_empty() || !draft.attachments.is_empty())
            .collect();
        (!drafts.is_empty())
            .then(|| serde_json::to_string(&drafts).ok())
            .flatten()
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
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
        self.page.as_ref().is_some_and(|page| page.can_write)
    }

    fn load(&mut self, offset: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.writing {
            return;
        }
        self.loading = true;
        self.error = None;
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
                        if offset > 0 {
                            if let Some(previous) = &view.page {
                                let mut posts = previous.posts.clone();
                                for post in page.posts {
                                    if let Some(old) =
                                        posts.iter_mut().find(|old| old.id == post.id)
                                    {
                                        *old = post;
                                    } else {
                                        posts.push(post);
                                    }
                                }
                                page.posts = posts;
                            }
                        }
                        view.page = Some(page);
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
            .filter(|mark| mark.start < mark.end && mark.end <= draft.body.len())
            .map(|mark| TextDecoration::new(mark.start..mark.end, mark.kind.style(accent, muted)))
            .collect();
        self.input
            .update(cx, |input, cx| input.set_decorations(decorations, cx));
    }

    fn format(&mut self, kind: MarkKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing
            || !self.can_write()
            || self
                .drafts
                .get(&self.editor)
                .is_some_and(|draft| draft.readonly_rich)
        {
            return;
        }
        let range = self.input.read(cx).selected_range();
        if range.is_empty() {
            if let Some(position) = self.active_marks.iter().position(|mark| mark == &kind) {
                self.active_marks.remove(position);
            } else {
                self.active_marks.push(kind);
            }
        } else if let Some(draft) = self.drafts.get_mut(&self.editor) {
            composer::toggle(&mut draft.marks, range, kind);
        }
        if let Some(draft) = self.drafts.get_mut(&self.editor) {
            draft.rich = true;
        }
        if let Some(draft) = self.drafts.get_mut(&self.editor) {
            draft.accepted_source = None;
            draft.accepted_format = None;
        }
        self.decorate(cx);
        self.persist(cx);
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn update_mention_query(&mut self, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let range = input.selected_range();
        let value = input.value();
        let before = value.get(..range.start).unwrap_or("");
        let next = if range.is_empty() {
            before
                .rfind('@')
                .filter(|start| {
                    (*start == 0
                        || before[..*start]
                            .chars()
                            .next_back()
                            .is_some_and(char::is_whitespace))
                        && !before[*start..]
                            .chars()
                            .any(|character| matches!(character, '\n' | '\r'))
                        && before.len() - start <= 100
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

    fn mention_candidates(&self) -> Vec<DirectoryUser> {
        let Some((_, query)) = &self.mention_query else {
            return Vec::new();
        };
        let query = query.to_lowercase();
        self.people
            .iter()
            .filter(|person| person.username.to_lowercase().contains(&query))
            .take(8)
            .cloned()
            .collect()
    }

    fn choose_mention(
        &mut self,
        person: DirectoryUser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing || !self.can_write() {
            return;
        }
        let Some((start, _)) = self.mention_query.clone() else {
            return;
        };
        let end = self.input.read(cx).selected_range().end;
        let result = self.input.update(cx, |input, cx| {
            input.replace_range_with_token(
                start..end,
                InlineToken::new(person.id.to_string(), format!("@{}", person.username)),
                window,
                cx,
            )
        });
        if result.is_ok() {
            if let Some(draft) = self.drafts.get_mut(&self.editor) {
                draft.rich = true;
            }
            self.mention_query = None;
            self.persist(cx);
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn pick_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing || self.picking || !self.can_write() {
            return;
        }
        let selection = self.session.pick_column_files(cx);
        self.picking = true;
        let key = self.editor.clone();
        let actor = self.actor;
        cx.spawn_in(window, async move |owner, cx| {
            let selected = selection.await;
            let _ = owner.update_in(cx, |view, _, cx| {
                view.picking = false;
                if view.actor != actor {
                    return;
                }
                match selected {
                    Ok(Some(files)) => {
                        if let Some(draft) = view.drafts.get_mut(&key) {
                            let mut next = draft.attachments.clone();
                            let mut error = None;
                            for file in files {
                                if file.size() == 0 || file.size() > MAXIMUM_FILE_BYTES {
                                    error = Some(format!(
                                        "{} must be between 1 byte and 10 MiB.",
                                        file.name()
                                    ));
                                    break;
                                }
                                if let Some(retained) = next.iter_mut().find(|old| {
                                    old.selected.is_none()
                                        && old.name == file.name()
                                        && old.size == file.size()
                                }) {
                                    retained.selected = Some(file);
                                } else {
                                    next.push(PendingAttachment {
                                        id: Uuid::new_v4(),
                                        name: file.name().to_owned(),
                                        size: file.size(),
                                        selected: Some(file),
                                    });
                                }
                            }
                            if next.len() > MAX_POST_ATTACHMENTS
                                || next.iter().map(|file| file.size).sum::<u64>()
                                    > POST_ATTACHMENTS_LIMIT as u64
                            {
                                error = Some(
                                    "Attach up to 20 files, 10 MiB each and 50 MiB in total."
                                        .into(),
                                );
                            }
                            if error.is_none() {
                                draft.attachments = next;
                            }
                            view.error = error;
                            view.persist(cx);
                        }
                    }
                    Ok(None) => (),
                    Err(error) => view.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn activate_composer(&mut self, root: bool, window: &mut Window, cx: &mut Context<Self>) {
        if (root && self.editor != "new") || !self.expanded {
            self.open_editor(None, None, window, cx);
        }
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
        let key = if editing {
            format!("edit-{id}")
        } else if let Some(parent) = parent_id {
            format!("reply-{parent}")
        } else {
            "new".into()
        };
        let revision = self.page.as_ref().map_or(0, |page| page.item_revision);
        self.drafts.entry(key.clone()).or_insert_with(|| {
            let mut draft = Draft::blank(id, parent_id, revision);
            draft.editing = editing;
            if let Some(post) = post {
                if matches!(post.body_format.as_str(), "html" | "editor") {
                    (draft.body, draft.marks, draft.mentions) = composer::from_html(&post.body);
                    draft.rich = true;
                    draft.readonly_rich = !composer::supports_inline(&post.body);
                    draft.accepted_source = Some(post.body);
                    draft.accepted_format = Some(post.body_format);
                } else {
                    draft.body = post.body;
                }
            }
            draft
        });
        self.editor = key;
        self.expanded = true;
        self.conflict = false;
        self.error = None;
        self.active_marks.clear();
        self.mention_query = None;
        self.link_range = None;
        self.show_formatting = self.desktop && parent_id.is_none();
        let body = self.drafts[&self.editor].content();
        self.input.update(cx, |input, cx| {
            input.set_placeholder(
                if parent_id.is_some() {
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
            input.focus(window, cx);
        });
        self.decorate(cx);
        cx.notify();
    }

    fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing {
            return;
        }
        self.expanded = false;
        self.conflict = false;
        self.editor = "new".into();
        self.drafts
            .entry(self.editor.clone())
            .or_insert_with(|| Draft::blank(Uuid::new_v4(), None, 0));
        self.active_marks.clear();
        self.mention_query = None;
        self.link_range = None;
        let text = self.drafts[&self.editor].content();
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.decorate(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_write() || self.writing || self.conflict {
            return;
        }
        let Some(draft) = self.drafts.get(&self.editor).cloned() else {
            return;
        };
        if (draft.body.trim().is_empty() && draft.attachments.is_empty())
            || draft.source().encode_utf16().count() > POST_BODY_LIMIT
        {
            self.error = Some("Write an update up to 100,000 characters.".into());
            cx.notify();
            return;
        }
        if draft.attachments.iter().any(|file| file.selected.is_none()) {
            self.error = Some("Reselect your retained files before posting. Your text and file selection are retained.".into());
            cx.notify();
            return;
        }
        let mut input = SavePost {
            id: draft.id,
            parent_id: draft.parent_id,
            body: draft.source(),
            body_format: draft
                .accepted_format
                .clone()
                .unwrap_or_else(|| if draft.rich { "editor" } else { "markdown" }.into()),
            mention_ids: draft
                .mentions
                .iter()
                .map(|mention| mention.id)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect(),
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
        let executor = cx.background_executor().clone();
        self.write = Some(cx.spawn_in(window, async move |owner, cx| {
            for attachment in &draft.attachments {
                let bytes = match attachment.selected.as_ref().expect("checked selection").read().await {
                    Ok(bytes) if bytes.len() as u64 == attachment.size && bytes.len() as u64 <= MAXIMUM_FILE_BYTES => bytes,
                    _ => {
                        let _ = owner.update_in(cx, |view, _, cx| {
                            view.writing = false;
                            view.write = None;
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
            let result = crate::session::save_post(&session, board, item, input, &executor).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.writing = false;
                view.write = None;
                match result {
                    Ok(page) => {
                        view.page = Some(page);
                        if view.drafts.get(&key).is_some_and(|current| {
                            current.body == draft.body && current.id == draft.id
                                && current.attachments.iter().map(|file| file.id).eq(draft.attachments.iter().map(|file|file.id))
                        }) {
                            view.drafts.remove(&key);
                        }
                        view.cancel_editor(window, cx);
                        view.persist(cx);
                    }
                    Err(error) => {
                        view.conflict = error == EditError::Conflict && draft.editing;
                        view.error = Some(if error == EditError::Conflict {
                            "This item changed. Your draft is retained; refresh updates and retry."
                                .into()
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
        post: ConversationPost,
        action: PostAction,
        value: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_write() || self.writing {
            return;
        }
        let input = ChangePost {
            id: post.id,
            item_revision: self.page.as_ref().unwrap().item_revision,
            action,
            value,
            reaction: (action == PostAction::React).then(|| "like".into()),
        };
        self.writing = true;
        self.error = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.write = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = crate::session::change_post(&session, board, item, input, &executor).await;
            let _ = owner.update_in(cx, |view, _, cx| {
                view.writing = false;
                view.write = None;
                match result {
                    Ok(page) => {
                        if action == PostAction::Delete && view.thread == Some(post.id) {
                            view.thread = None;
                        }
                        view.page = Some(page);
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
                        view.change(post.clone(), PostAction::Delete, true, window, cx)
                    });
                    true
                })
        });
    }

    fn composer(&self, root: bool, cx: &mut Context<Self>) -> AnyElement {
        let disabled = self.writing || self.picking || !self.can_write();
        let root_inactive = root && self.editor != "new";
        let collapsed = self.desktop && (root_inactive || !self.expanded);
        let control_id = |id: &str| {
            SharedString::from(if root_inactive {
                format!("root-{id}")
            } else {
                id.to_owned()
            })
        };
        let draft = self
            .drafts
            .get(if root_inactive { "new" } else { &self.editor });
        let readonly_rich = draft.is_some_and(|draft| draft.readonly_rich);
        let label = if draft.is_some_and(|draft| draft.editing) {
            "Save"
        } else if draft.is_some_and(|draft| draft.parent_id.is_some()) {
            "Reply"
        } else {
            "Update"
        };
        let mut submit = Some(
            Button::new("updates-submit")
                .map(|button| {
                    if self.desktop {
                        button.primary()
                    } else {
                        button.ghost()
                    }
                })
                .label(if self.desktop { label } else { "Update" })
                .when(!self.desktop, |button| {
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
                        || self.conflict
                        || draft.is_none_or(|draft| {
                            draft.body.trim().is_empty() && draft.attachments.is_empty()
                                || draft.attachments.iter().any(|file| file.selected.is_none())
                        }),
                )
                .on_click(cx.listener(|view, _, window, cx| view.submit(window, cx))),
        );
        let mut cancel = Some(
            Button::new("updates-cancel")
                .ghost()
                .label(if self.desktop { "Cancel" } else { "×" })
                .when(!self.desktop, |button| {
                    button.w(px(56.)).h(px(56.)).p_0().text_size(px(30.))
                })
                .accessibility_label("Close without posting")
                .disabled(self.writing)
                .on_click(cx.listener(|view, _, window, cx| view.cancel_editor(window, cx))),
        );
        let mut surface = div()
            .id(control_id("updates-composer"))
            .test_support()
            .flex()
            .flex_col()
            .w_full()
            .when(self.desktop, |surface| {
                surface
                    .p_3()
                    .gap_2()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_lg()
            })
            .when(!self.desktop, |surface| {
                surface.p_0().gap_0().flex_1().min_h_0()
            })
            .capture_action(cx.listener(
                |view, action: &gpui_kit::component::input::Enter, window, cx| {
                    if !view.expanded
                        || view.writing
                        || action.shift
                        || view.mention_query.is_none()
                        || view.link_range.is_some()
                    {
                        return;
                    }
                    let candidates = view.mention_candidates();
                    if let Some(person) =
                        candidates.get(view.mention_index.min(candidates.len().saturating_sub(1)))
                    {
                        view.choose_mention(person.clone(), window, cx);
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_action(
                cx.listener(|view, _: &gpui_kit::component::input::MoveDown, _, cx| {
                    if view.mention_query.is_some() && !view.writing {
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
                cx.listener(|view, _: &gpui_kit::component::input::MoveUp, _, cx| {
                    if view.mention_query.is_some() && !view.writing {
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
                cx.listener(|view, _: &gpui_kit::component::input::Escape, _, cx| {
                    if view.mention_query.take().is_some() {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .capture_key_down(
                cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if !view.expanded || view.writing {
                        return;
                    }
                    let key = event.keystroke.key.as_str();
                    if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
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
                    if view.mention_query.is_some() {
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
            );
        if !self.desktop {
            surface = surface
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(56.))
                        .pl(px(4.))
                        .pr(px(8.))
                        .child(cancel.take().expect("one mobile close"))
                        .child(
                            div()
                                .flex_1()
                                .text_center()
                                .text_size(px(16.))
                                .text_color(cx.theme().muted_foreground)
                                .child(if label == "Reply" {
                                    "Reply"
                                } else if label == "Save" {
                                    "Edit update"
                                } else {
                                    "Update"
                                }),
                        )
                        .child(submit.take().expect("one mobile submit")),
                )
                .child(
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
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(16.))
                                .line_height(gpui_kit::relative(1.2))
                                .child(self.item_title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(gpui_kit::relative(1.2))
                                .text_color(cx.theme().muted_foreground)
                                .child(self.board_title.clone()),
                        ),
                );
        }
        if self.show_formatting && !collapsed && !readonly_rich {
            let mut toolbar = div().flex().flex_wrap().items_center().gap_1();
            for (id, title, glyph, kind) in [
                ("bold", "Bold (Ctrl+B)", "B", MarkKind::Bold),
                ("italic", "Italic (Ctrl+I)", "I", MarkKind::Italic),
                ("underline", "Underline (Ctrl+U)", "U", MarkKind::Underline),
                ("strike", "Strikethrough", "S", MarkKind::Strike),
                ("code", "Code", "</>", MarkKind::Code),
            ] {
                let selected = self.active_marks.contains(&kind)
                    || draft.is_some_and(|draft| {
                        let range = self.input.read(cx).selected_range();
                        !range.is_empty()
                            && draft.marks.iter().any(|mark| {
                                mark.kind == kind
                                    && mark.start <= range.start
                                    && mark.end >= range.end
                            })
                    });
                toolbar = toolbar.child(
                    Button::new(SharedString::from(format!("updates-format-{id}")))
                        .ghost()
                        .small()
                        .label(glyph)
                        .accessibility_label(title)
                        .tooltip(title)
                        .selected(selected)
                        .disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.format(kind.clone(), window, cx)
                        })),
                );
            }
            toolbar = toolbar
                .child(if disabled {
                    Button::new("updates-color-disabled")
                        .ghost()
                        .small()
                        .label("A")
                        .accessibility_label("Text color")
                        .disabled(true)
                        .into_any_element()
                } else {
                    ColorPicker::new(&self.color)
                        .label("A")
                        .accessibility_label("Text color")
                        .into_any_element()
                })
                .child(
                    Button::new("updates-format-link")
                        .ghost()
                        .small()
                        .label("Link")
                        .accessibility_label("Link")
                        .disabled(disabled)
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.link_range = Some(view.input.read(cx).selected_range());
                            view.link.update(cx, |input, cx| {
                                input.set_value("", window, cx);
                                input.focus(window, cx);
                            });
                            cx.notify();
                        })),
                );
            surface = surface.child(toolbar);
        }
        if self.link_range.is_some() && !collapsed {
            surface = surface.child(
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
                            .on_click(
                                cx.listener(|view, _, window, cx| view.insert_link(window, cx)),
                            ),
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
                    ),
            );
        }
        surface = surface.child(if collapsed {
            Button::new("updates-write").ghost().label("Write an update and mention others with @")
                .w_full().h(px(38.)).justify_start().text_left().text_color(cx.theme().muted_foreground)
                .disabled(disabled)
                .on_click(cx.listener(move|view,_,window,cx|view.activate_composer(root,window,cx)))
                .into_any_element()
        } else if readonly_rich {
            div().id("updates-rich-preserved").test_support().aria_label("Rich content is preserved. You can attach files; text editing for this content is unavailable.").flex().flex_col().gap_2().min_w_0()
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Rich content is preserved. You can attach files; text editing for this content is unavailable."))
                .child(TextView::html("updates-rich-preview",draft.and_then(|draft|draft.accepted_source.clone()).unwrap_or_default()).selectable(true))
                .into_any_element()
        } else {
            let input=Textarea::new(&self.input)
                .accessibility_id("updates-input")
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
                .when(!self.desktop,|input|input.text_size(px(16.)).p_0())
                .disabled(disabled);
            if self.desktop{input.into_any_element()}else{
                div().mx(px(16.)).mt(px(4.)).mb(px(6.)).min_w_0().child(input).into_any_element()
            }
        });
        if self.mention_query.is_some() && !collapsed {
            let candidates = self.mention_candidates();
            let mut list = div()
                .id("updates-mention-options")
                .test_support()
                .aria_label("Mention suggestions")
                .flex()
                .flex_col()
                .p_1()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_lg()
                .bg(cx.theme().popover);
            if candidates.is_empty() {
                list = list.child(
                    div()
                        .p_2()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("No people found"),
                );
            }
            for (position, person) in candidates.into_iter().enumerate() {
                let id = person.id;
                list = list.child(
                    Button::new(SharedString::from(format!("updates-mention-{id}")))
                        .ghost()
                        .label(person.username.clone())
                        .selected(position == self.mention_index)
                        .disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.choose_mention(person.clone(), window, cx)
                        })),
                );
            }
            surface = surface.child(list);
        }
        if let Some(draft) = draft.filter(|_| !collapsed) {
            for file in &draft.attachments {
                let id = file.id;
                let missing = file.selected.is_none();
                surface = surface.child(
                    div()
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
                                    if let Some(draft) = view.drafts.get_mut(&view.editor) {
                                        draft.attachments.retain(|file| file.id != id);
                                    }
                                    view.persist(cx);
                                    cx.notify();
                                })),
                        ),
                );
            }
        }
        if !self.desktop {
            surface = surface.child(div().flex_1());
        }
        let attach = Button::new(control_id("updates-attach"))
            .ghost()
            .when(!self.desktop, |button| button.w(px(48.)).h(px(44.)).p_0())
            .child(paperclip(if self.desktop { 18. } else { 24. }))
            .accessibility_label("Attach files")
            .loading(self.picking)
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.activate_composer(root, window, cx);
                view.pick_attachments(window, cx);
            }));
        let formatting = Button::new(control_id("updates-formatting"))
            .ghost()
            .label("Aa")
            .when(!self.desktop, |button| {
                button.w(px(48.)).h(px(44.)).p_0().text_size(px(20.))
            })
            .accessibility_label("Text formatting")
            .selected(self.show_formatting && !collapsed)
            .disabled(disabled || readonly_rich)
            .on_click(cx.listener(move |view, _, window, cx| {
                let was_open = view.expanded && (!root || view.editor == "new");
                let show = !was_open || !view.show_formatting;
                view.activate_composer(root, window, cx);
                view.show_formatting = show;
                cx.notify();
            }));
        let tools = div().flex().items_center().gap_1().child(
            Button::new(control_id("updates-mention"))
                .ghost()
                .label("@")
                .when(!self.desktop, |button| {
                    button.w(px(48.)).h(px(44.)).p_0().text_size(px(24.))
                })
                .accessibility_label("Mention")
                .disabled(disabled || readonly_rich)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.activate_composer(root, window, cx);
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
                })),
        );
        let tools = if self.desktop {
            let owner = cx.weak_entity();
            let emoji = Button::new(control_id("updates-emoji"))
                .ghost()
                .child(quick_emoji_icon())
                .accessibility_label("Add emoji")
                .disabled(disabled || readonly_rich)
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
                        menu = menu.item(PopupMenuItem::new(format!("{symbol} {label}")).on_click(
                            move |_, window, cx| {
                                let _ = owner.update(cx, |view, cx| {
                                    view.activate_composer(root, window, cx);
                                    view.input.update(cx, |input, cx| {
                                        input.focus(window, cx);
                                        input.replace(symbol, window, cx);
                                    });
                                });
                            },
                        ));
                    }
                    menu
                });
            tools
                .child(attach)
                .child(emoji)
                .child(formatting)
                .child(div().flex_1())
        } else {
            tools
                .mx(px(16.))
                .mb(px(16.))
                .child(div().flex_1())
                .child(formatting)
                .child(attach)
        };
        surface = if self.desktop && !collapsed {
            surface.child(
                tools
                    .child(cancel.take().expect("one desktop close"))
                    .child(submit.take().expect("one desktop submit")),
            )
        } else {
            surface.child(tools)
        };
        surface.into_any_element()
    }

    fn post_card(&self, post: &ConversationPost, cx: &mut Context<Self>) -> AnyElement {
        let id = post.id;
        let is_reply = post.parent_id.is_some();
        let disabled = !self.can_write() || self.writing;
        let liked = post
            .reactions
            .iter()
            .find(|reaction| reaction.kind == "like");
        let selected = liked.is_some_and(|reaction| reaction.selected);
        let count = liked.map_or(0, |reaction| reaction.count);
        let initials = post
            .author_name
            .split_whitespace()
            .take(2)
            .filter_map(|part| part.chars().next())
            .collect::<String>()
            .to_uppercase();
        let time =
            crate::inbox::relative_time(Some(&post.created_at), crate::inbox::now_millis() / 1000);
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
                                    view.change(pin_post.clone(), PostAction::Pin, !pin, window, cx)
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
        let like_post = post.clone();
        let reply_post = post.clone();
        let body =
            div()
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
                .rounded(if self.desktop { px(8.) } else { px(22.) })
                .when(is_reply && self.desktop, |card| {
                    card.ml_6().bg(cx.theme().muted)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(if self.desktop { px(30.) } else { px(48.) })
                                .rounded_full()
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_sm()
                                .child(initials),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .font_weight(FontWeight::BOLD)
                                        .truncate()
                                        .child(post.author_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{time}{}{}",
                                            if post.edited { " · Edited" } else { "" },
                                            if post.pinned { " · Pinned" } else { "" }
                                        )),
                                ),
                        )
                        .when(post.can_edit, |header| header.child(options)),
                )
                .child(
                    if self.desktop
                        && self.expanded
                        && self
                            .drafts
                            .get(&self.editor)
                            .is_some_and(|draft| draft.editing && draft.id == id)
                    {
                        self.composer(false, cx)
                    } else {
                        div()
                            .id(SharedString::from(format!("update-body-{id}")))
                            .test_support()
                            .aria_label(post.body.clone())
                            .min_w_0()
                            .child(
                                if post.body_format == "markdown" {
                                    TextView::markdown(
                                        SharedString::from(format!("update-markdown-{id}")),
                                        post.body.clone(),
                                    )
                                } else {
                                    TextView::html(
                                        SharedString::from(format!("update-html-{id}")),
                                        post.body.clone(),
                                    )
                                }
                                .selectable(true),
                            )
                            .into_any_element()
                    },
                )
                .children(post.files.iter().map(|file| {
                    let file = file.clone();
                    Button::new(SharedString::from(format!("update-file-{id}-{}", file.id)))
                        .outline()
                        .child(paperclip(18.))
                        .label(file.name.clone())
                        .accessibility_label(format!("Open attachment {}", file.name))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(UpdatesEvent::OpenFile(file.clone()))
                        }))
                }))
                .when(count > 0, |card| {
                    card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(Icon::new(gpui_kit::assets::IconName::ThumbsUp).size(px(16.)))
                            .child(count.to_string()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .pt_2()
                        .child(
                            Button::new(SharedString::from(format!("update-like-{id}")))
                                .ghost()
                                .label(if selected { "Liked" } else { "Like" })
                                .disabled(disabled)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.change(
                                        like_post.clone(),
                                        PostAction::React,
                                        !selected,
                                        window,
                                        cx,
                                    )
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("update-reply-{id}")))
                                .ghost()
                                .label("Reply")
                                .disabled(disabled)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let root = reply_post.parent_id.unwrap_or(reply_post.id);
                                    if !view.desktop {
                                        view.thread = Some(root);
                                        view.scroll.set_offset(Default::default());
                                    }
                                    view.open_editor(None, Some(root), window, cx);
                                })),
                        ),
                );
        body.into_any_element()
    }
}

impl Render for Updates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = &self.input_subscription;
        let mut feed = div().flex().flex_col().gap_4().min_w_0().w_full();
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
                    .child(if latest.body_format=="markdown" {TextView::markdown("updates-conflict-latest", latest.body.clone())} else {TextView::html("updates-conflict-latest",latest.body.clone())})
                    .child(Button::new("updates-replace").label("Replace latest update with my draft")
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(draft) = view.drafts.get_mut(&view.editor) {
                                draft.revision = view.page.as_ref().unwrap().item_revision;
                                view.conflict = false; view.persist(cx); cx.notify();
                            }
                        }))));
            }
        }
        if let Some(draft) = self.drafts.get(&self.editor).filter(|draft| draft.editing) {
            if self
                .page
                .as_ref()
                .is_some_and(|page| !page.posts.iter().any(|post| post.id == draft.id))
            {
                feed = feed.child(div().id("updates-missing-draft").test_support()
                    .aria_label("This update is no longer in the refreshed results. Your draft is retained; copy its text or cancel editing.")
                    .text_sm().text_color(cx.theme().muted_foreground)
                    .child("This update is no longer in the refreshed results. Your draft is retained; copy its text or cancel editing."));
            }
        }
        if !self.desktop && self.expanded {
            return div()
                .id("item-updates")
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
                .child(self.composer(false, cx));
        }
        if self.desktop && self.can_write() {
            feed = feed.child(self.composer(true, cx));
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
                    .when(self.desktop, |empty| {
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
                            .aria_label(if self.desktop {
                                "No updates yet"
                            } else {
                                UPDATES_EMPTY_TITLE
                            })
                            .font_weight(FontWeight::BOLD)
                            .text_lg()
                            .text_center()
                            .child(if self.desktop {
                                "No updates yet"
                            } else {
                                UPDATES_EMPTY_TITLE
                            }),
                    )
                    .when(!self.desktop, |empty| {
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
                        .is_none_or(|root| self.desktop || post.id == root)
            }) {
                let mut thread = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .min_w_0()
                    .w_full()
                    .child(self.post_card(post, cx));
                if self.desktop || self.thread.is_some() {
                    for reply in page
                        .posts
                        .iter()
                        .filter(|reply| reply.parent_id == Some(post.id))
                    {
                        thread = thread.child(self.post_card(reply, cx));
                    }
                }
                if self.desktop
                    && self.expanded
                    && self
                        .drafts
                        .get(&self.editor)
                        .is_some_and(|draft| !draft.editing && draft.parent_id == Some(post.id))
                {
                    thread = thread.child(self.composer(false, cx));
                }
                feed = feed.child(thread);
            }
            if page.has_more && self.thread.is_none() {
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
            .when(composer::fonts_ready(cx), |surface| {
                surface.font_family(if self.desktop { "Figtree" } else { "Open Sans" })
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
        if !self.desktop && self.thread.is_some() {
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
                .flex_1()
                .min_h_0()
                .w_full()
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        AnyWindowHandle, Bounds, TestAppContext, WindowBounds, WindowOptions, size,
        test::{TestQueryExt, TestWindowExt},
    };

    fn visit(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Updates>) {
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
                            Session::unavailable(),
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
            window.click("updates-attach", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert!(
                updates.read(cx).expanded,
                "cancelled picker leaves the same composer open"
            );
            assert_eq!(window.find("input-state").value(), Some(""));
            window.click("updates-cancel", cx);
            window.click("updates-mention", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert_eq!(window.find("input-state").value(), Some("@"));
            window.click("updates-cancel", cx);
            window.click("updates-emoji", cx);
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
            window.click("updates-cancel", cx);
            window.click("updates-formatting", cx);
            assert!(window.find("updates-format-bold").visible());
            assert_eq!(window.find("input-state").value(), Some(body.as_str()));
            window.click("updates-attach", cx);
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
            window.click("input-state", cx);
            window.input("aaaa", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.press("secondary-a", cx);
            window.click("updates-format-bold", cx);
            assert_eq!(window.find("input-state").value(), Some("aaaa"));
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
            assert_eq!(window.find("input-state").value(), Some("aaaaaé"));
            assert_eq!(
                state.drafts["new"].source(),
                "<p>a<strong>aaaa</strong><em>é</em></p>"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_composer_mentions_use_atomic_references_and_keyboard_selection(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("input-state", cx);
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
            assert_eq!(state.drafts["new"].mentions[0].id, Uuid::from_u128(3));
            assert!(
                state.drafts["new"]
                    .source()
                    .contains("data-id=\"00000000-0000-0000-0000-000000000003\"")
            );
            assert_eq!(window.find("input-state").value(), Some("@Alice"));
            window.press("backspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let state = updates.read(cx);
            assert!(state.drafts["new"].body.is_empty());
            assert!(
                state.drafts["new"].mentions.is_empty(),
                "deleting a mention removes its notification target with the whole token"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_composer_reopens_html_as_native_marks_and_preserves_accepted_source(
        cx: &mut TestAppContext,
    ) {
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
                    body_format: "html".into(),
                    mention_ids: Vec::new(),
                    files: Vec::new(),
                    created_at: "2026-12-12T00:00:00Z".into(),
                    edited: false,
                    pinned: false,
                    can_edit: true,
                    reactions: Vec::new(),
                };
                view.page.as_mut().unwrap().posts.push(post.clone());
                view.page.as_mut().unwrap().total_count = 1;
                view.open_editor(Some(post), None, window, cx);
            });
            window.render_frame(cx);
            assert_eq!(window.find("input-state").value(), Some("A & B 😀"));
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            assert_eq!(
                draft.source(),
                source,
                "opening/cancelling an accepted document must never normalize its authoring source"
            );
            assert_eq!(draft.accepted_format.as_deref(), Some("html"));
            assert_eq!(
                state.input.read(cx).decorations()[0].style.font_weight,
                Some(FontWeight::BOLD)
            );
            window.press("secondary-a", cx);
            window.click("updates-format-link", cx);
            window.input("javascript:alert(1)", cx);
            window.click("updates-link-insert", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let state = updates.read(cx);
            assert!(state.error.as_deref().unwrap().contains("https://"));
            assert_eq!(state.drafts[&state.editor].source(), source);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn native_composer_preserves_unsupported_rich_structure_when_adding_files_and_cancelling(
        cx: &mut TestAppContext,
    ) {
        let (window, updates) = visit(cx);
        let source = "<table><tr><td>A &amp; B</td></tr></table>";
        cx.update_window(window,|_,window,cx| {
            updates.update(cx,|view,cx| {
                view.session=Session::unavailable().with_file_picker(|_,_|Box::pin(async {Ok(Some(vec![crate::session::SelectedFile::new("extra.txt".into(),1,||Box::pin(async{Ok(vec![1])}))]))}));
                let post=ConversationPost {
                    id:Uuid::from_u128(9),parent_id:None,author_id:Uuid::from_u128(3),author_name:"Alice".into(),body:source.into(),body_format:"html".into(),mention_ids:Vec::new(),files:Vec::new(),created_at:"2026-12-12T00:00:00Z".into(),edited:false,pinned:false,can_edit:true,reactions:Vec::new()
                };
                view.page.as_mut().unwrap().posts.push(post.clone());
                view.page.as_mut().unwrap().total_count=1;
                view.open_editor(Some(post),None,window,cx);
            });
            window.render_frame(cx);
            assert!(window.find("updates-rich-preserved").label().unwrap().contains("Rich content is preserved"));
            assert!(window.try_find("input-state").is_none(),"unsupported rich structure cannot be destructively edited through a flattened input");
            assert_eq!(window.find("updates-formatting").disabled(),Some(true));
            assert_ne!(window.find("updates-attach").disabled(),Some(true));
            window.click("updates-attach",cx);
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            let state = updates.read(cx);
            let draft = &state.drafts[&state.editor];
            assert_eq!(draft.source(), source);
            assert_eq!(draft.accepted_format.as_deref(), Some("html"));
            assert_eq!(draft.attachments[0].name, "extra.txt");
            let saved = serde_json::to_string(draft).unwrap();
            let recovered: Draft = serde_json::from_str(&saved).unwrap();
            assert_eq!(recovered.source(), source);
            assert_eq!(recovered.accepted_format.as_deref(), Some("html"));
            assert!(recovered.attachments[0].selected.is_none());
            window.click("updates-cancel", cx);
        })
        .unwrap();
        cx.update_window(window, |_, _, cx| {
            let state = updates.read(cx);
            assert!(!state.expanded);
            assert_eq!(
                state.drafts[&format!("edit-{}", Uuid::from_u128(9))].source(),
                source
            );
        })
        .unwrap();
    }
}
