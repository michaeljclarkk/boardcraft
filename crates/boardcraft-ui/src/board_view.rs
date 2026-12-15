use boardcraft_mobile_edit_client::{NameEdit, SavedItem};
use gpui_kit::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, Subscription,
    Window,
    component::input::{InputEvent, InputState},
};
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Rename {
    accepted: SavedItem,
    raw: String,
}
impl Rename {
    pub(super) fn item(&self) -> Uuid {
        self.accepted.id
    }
    pub(super) fn accepted_title(&self) -> &str {
        &self.accepted.title
    }
    pub(super) fn edit(&self) -> NameEdit {
        NameEdit {
            title: self.raw.clone(),
            revision: self.accepted.revision,
        }
    }
    pub(super) fn at_current_item(&self, current: SavedItem) -> Self {
        Self {
            accepted: current,
            raw: self.raw.clone(),
        }
    }
}
impl EventEmitter<Rename> for NameRow {}

/// A touch tap on the item name asks the board to open the item screen.
pub(super) struct OpenItemRequest {
    pub item: Uuid,
}
impl EventEmitter<OpenItemRequest> for NameRow {}

enum Phase {
    Display,
    Editing(SavedItem),
    ReadingForRetry,
    Pending(String),
}
pub(super) struct NameRow {
    accepted: SavedItem,
    editable: bool,
    blocked: bool,
    presentation: crate::UiPresentation,
    phase: Phase,
    input: Entity<InputState>,
    focus: FocusHandle,
    _events: Subscription,
}
impl NameRow {
    pub(crate) fn is_editing(&self) -> bool {
        matches!(self.phase, Phase::Editing(_))
    }
    pub(crate) fn set_presentation(
        &mut self,
        presentation: crate::UiPresentation,
        cx: &mut Context<Self>,
    ) {
        self.presentation = presentation;
        cx.notify();
    }
    pub(crate) fn set_blocked(&mut self, blocked: bool, cx: &mut Context<Self>) {
        self.blocked = blocked;
        cx.notify();
    }
    pub(crate) fn focus(&self, w: &mut Window, cx: &mut gpui_kit::App) {
        self.focus.focus(w, cx);
    }
    pub(crate) fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if matches!(self.phase, Phase::Editing(_)) {
            self.phase = Phase::Display;
            self.focus.focus(w, cx);
            cx.notify();
            true
        } else {
            false
        }
    }
    pub(super) fn accepted_title(&self) -> &str {
        &self.accepted.title
    }
    pub(super) fn parent_item_id(&self) -> Option<Uuid> {
        self.accepted.parent_item_id
    }
    pub(super) fn update_count(&self) -> u32 {
        self.accepted.update_count
    }
    pub(super) fn sync(&mut self, saved: &SavedItem, editable: bool, cx: &mut Context<Self>) {
        if self.editable == editable
            && self.accepted.title == saved.title
            && self.accepted.parent_item_id == saved.parent_item_id
            && self.accepted.group_id == saved.group_id
            && self.accepted.update_count == saved.update_count
            && !self.is_editing()
        {
            self.accepted.revision = self.accepted.revision.max(saved.revision);
            return;
        }
        self.editable = editable;
        self.observe(saved);
        cx.notify();
    }
    fn observe(&mut self, saved: &SavedItem) {
        if saved.revision >= self.accepted.revision {
            self.accepted = saved.clone();
        }
    }
    pub(super) fn has_request(&self) -> bool {
        matches!(self.phase, Phase::ReadingForRetry | Phase::Pending(_))
    }
    pub(super) fn new(
        accepted: SavedItem,
        editable: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx));
        let events = cx.subscribe_in(&input, w, |row, _, event, w, cx| match event {
            InputEvent::PressEnter { .. } => {
                row.submit(true, w, cx);
                cx.stop_propagation();
            }
            InputEvent::Blur => row.submit(false, w, cx),
            _ => (),
        });
        Self {
            accepted,
            editable,
            blocked: false,
            presentation: crate::UiPresentation::default(),
            phase: Phase::Display,
            input,
            focus: cx.focus_handle().tab_stop(true),
            _events: events,
        }
    }
    fn open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || self.blocked || !matches!(self.phase, Phase::Display) {
            return;
        }
        self.phase = Phase::Editing(self.accepted.clone());
        self.input.update(cx, |input, cx| {
            input.set_value(self.accepted.title.clone(), w, cx);
            input.focus(w, cx);
        });
        cx.notify();
    }
    fn submit(&mut self, return_focus: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.blocked {
            return;
        }
        let Phase::Editing(entry) = &self.phase else {
            return;
        };
        let raw = self.input.read(cx).value().to_string();
        if raw == entry.title {
            self.phase = Phase::Display;
        } else {
            let intent = Rename {
                accepted: entry.clone(),
                raw,
            };
            self.phase = Phase::Pending(intent.raw.clone());
            cx.emit(intent);
        }
        if return_focus {
            self.focus.focus(w, cx);
        }
        cx.notify();
    }
    pub(super) fn begin_retry_read(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.editable || self.blocked || !matches!(self.phase, Phase::Display) {
            return false;
        }
        self.phase = Phase::ReadingForRetry;
        cx.notify();
        true
    }
    pub(super) fn project_retry(&mut self, request: &Rename, cx: &mut Context<Self>) {
        self.observe(&request.accepted);
        self.phase = Phase::Pending(request.raw.clone());
        cx.notify();
    }
    pub(super) fn finished(&mut self, saved: Option<&SavedItem>, cx: &mut Context<Self>) {
        self.phase = Phase::Display;
        if let Some(saved) = saved {
            self.observe(saved);
        }
        cx.notify();
    }
}
impl Render for NameRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.accepted.id;
        let label = if let Phase::Pending(raw) = &self.phase {
            raw.clone()
        } else {
            self.accepted.title.clone()
        };
        let owner = cx.weak_entity();
        crate::ItemNameEditor::new(
            gpui_kit::SharedString::from(format!("item-{id}")),
            gpui_kit::SharedString::from(format!("edit-name-{id}")),
            label,
            &self.input,
            &self.focus,
        )
        .presentation(self.presentation)
        .editing(matches!(self.phase, Phase::Editing(_)))
        .disabled(
            self.blocked
                || !self.editable
                || matches!(self.phase, Phase::ReadingForRetry | Phase::Pending(_)),
        )
        .on_action(move |action, w, cx| {
            let _ = owner.update(cx, |row, cx| match action {
                crate::ItemNameAction::Open => {
                    if row.presentation.is_touch() && w.last_input_was_touch() {
                        cx.emit(OpenItemRequest {
                            item: row.accepted.id,
                        });
                    } else {
                        row.open(w, cx);
                    }
                }
                crate::ItemNameAction::Cancel => {
                    row.dismiss(w, cx);
                }
                crate::ItemNameAction::Complete => row.submit(true, w, cx),
            });
        })
    }
}
