//! One retained Text editor, shared by every board presentation.
use super::*;
use boardcraft_mobile_edit_client::{CellEdit, CellValue, ColumnKind, TypedCell};
use gpui_kit::{AnyElement, component::button::ButtonVariants, deferred, rems};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<ColumnKind>,
    value: String,
    revision: i64,
    failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_failure: Option<RetainedValue>,
    #[serde(default)]
    item_name: String,
    #[serde(default)]
    column_title: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetainedValue {
    value: String,
    revision: i64,
}

pub(super) enum TextEvent {
    Changed,
    AccessLost(EditError),
}

pub(super) struct TextCell {
    binding: session::Session,
    board: Uuid,
    key: String,
    column: Uuid,
    kind: ColumnKind,
    item: Uuid,
    title: String,
    name: String,
    accepted: Option<TypedCell>,
    baseline: i64,
    input: Entity<InputState>,
    focus: FocusHandle,
    presentation: UiPresentation,
    editable: bool,
    blocked: bool,
    editing: bool,
    saving: bool,
    reading: bool,
    loaded: bool,
    unreadable: bool,
    failed: bool,
    failed_value: Option<RetainedValue>,
    unsubmitted: Option<RetainedValue>,
    error: Option<String>,
    stored: Option<String>,
    wanted: Option<String>,
    storing: bool,
    storage_failed: bool,
    pending: Option<CellEdit>,
    request: Option<Task<()>>,
    storage: Option<Task<()>>,
    _input: Subscription,
    _blur: Subscription,
}
impl EventEmitter<TextEvent> for TextCell {}

fn text(cell: &TypedCell) -> &str {
    match &cell.value {
        CellValue::Text(value) | CellValue::Number(value) => value.as_deref().unwrap_or(""),
        _ => "",
    }
}
const NUMBER_ERROR: &str =
    "Enter a plain number using a decimal point, without grouping separators.";
const NUMBER_FORMAT_ERROR: &str =
    "Use a plain decimal number with a dot separator, or preserve the value in a Text column.";
const NUMBER_INEXACT_ERROR: &str = "This number cannot be represented exactly without rounding. Preserve it in a Text column to keep every digit.";
fn plain_number(value: &str) -> bool {
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    let (whole, fractional) = unsigned
        .split_once('.')
        .map_or((unsigned, None), |(a, b)| (a, Some(b)));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    digits(whole)
        && fractional.is_none_or(digits)
        && (!whole.is_empty() || fractional.is_some_and(|part| !part.is_empty()))
}
fn access_error(error: &EditError) -> bool {
    matches!(
        error,
        EditError::PermissionDenied | EditError::SessionRejected
    )
}

impl TextCell {
    pub(super) fn new(
        binding: session::Session,
        actor: Uuid,
        board: Uuid,
        accepted: TypedCell,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let identity = (accepted.column_id, accepted.item_id);
        let mut cell = Self::state(binding, (actor, board), identity, Some(accepted), w, cx);
        cell.recover(w, cx);
        cell
    }
    fn state(
        binding: session::Session,
        (actor, board): (Uuid, Uuid),
        (column, item): (Uuid, Uuid),
        accepted: Option<TypedCell>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input =
            cx.new(|cx| InputState::new(w, cx).default_value(accepted.as_ref().map_or("", text)));
        let events = cx.subscribe_in(&input, w, |cell, _, event, w, cx| match event {
            InputEvent::Change if cell.editing => cell.retain(w, cx),
            InputEvent::PressEnter { .. } => {
                cell.submit(true, w, cx);
                cx.stop_propagation();
            }
            InputEvent::Blur => cell.submit(false, w, cx),
            _ => (),
        });
        let input_focus = input.read(cx).focus_handle(cx);
        let owner = cx.weak_entity();
        let blur = w.on_focus_out(&input_focus, cx, move |_, w, cx| {
            let _ = owner.update(cx, |cell: &mut Self, cx| cell.submit(false, w, cx));
        });
        Self {
            key: format!("cell:{actor}:{board}:{item}:{column}"),
            column,
            kind: accepted
                .as_ref()
                .map_or(ColumnKind::Text, |cell| cell.value.kind()),
            item,
            baseline: accepted.as_ref().map_or(0, |cell| cell.revision),
            binding,
            board,
            title: String::new(),
            name: String::new(),
            accepted,
            input,
            focus: cx.focus_handle().tab_stop(true),
            presentation: UiPresentation::default(),
            editable: false,
            blocked: false,
            editing: false,
            saving: false,
            reading: false,
            loaded: false,
            unreadable: false,
            failed: false,
            failed_value: None,
            unsubmitted: None,
            error: None,
            stored: None,
            wanted: None,
            storing: false,
            storage_failed: false,
            pending: None,
            request: None,
            storage: None,
            _input: events,
            _blur: blur,
        }
    }
    pub(super) fn orphan(
        binding: session::Session,
        actor: Uuid,
        board: Uuid,
        stored: &session::StoredCellDraft,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut cell = Self::state(
            binding,
            (actor, board),
            (stored.column, stored.item),
            None,
            w,
            cx,
        );
        cell.finish_recovery(Ok(Some(stored.value.clone())), w, cx);
        cell
    }
    pub(super) fn stored_failure(raw: &str) -> Result<bool, ()> {
        let draft: Draft = serde_json::from_str(raw).map_err(|_| ())?;
        if draft.revision < 1 {
            return Err(());
        }
        Ok(draft.failed || draft.previous_failure.is_some())
    }
    fn accepted_text(&self) -> &str {
        self.accepted.as_ref().map_or("", text)
    }
    pub(super) fn accepted_number(&self) -> Option<&str> {
        self.accepted.as_ref().and_then(|cell| match &cell.value {
            CellValue::Number(value) => value.as_deref(),
            _ => None,
        })
    }
    fn accepted_revision(&self) -> i64 {
        self.accepted.as_ref().map_or(0, |cell| cell.revision)
    }
    pub(super) fn unavailable(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editing {
            self.unsubmitted = Some(RetainedValue {
                value: self.input.read(cx).value().to_string(),
                revision: self.baseline,
            });
            self.editing = false;
            self.retain(w, cx);
        }
        self.accepted = None;
        cx.notify();
    }

    pub(super) fn sync(
        &mut self,
        accepted: &TypedCell,
        title: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        if accepted.revision >= self.accepted_revision() {
            self.kind = accepted.value.kind();
            self.accepted = Some(accepted.clone());
        }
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
        if self.presentation == presentation && self.editable == editable && self.blocked == blocked
        {
            return;
        }
        self.presentation = presentation;
        self.editable = editable;
        self.blocked = blocked;
        cx.notify();
    }
    pub(super) fn pending(&self) -> bool {
        self.saving || self.reading
    }
    pub(super) fn has_work(&self) -> bool {
        self.editing || self.pending() || self.storing
    }
    pub(super) fn is_editing(&self) -> bool {
        self.editing
    }

    fn recover(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let binding = self.binding.clone();
        let key = self.key.clone();
        self.loaded = false;
        self.storage = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = binding.read_cell_draft(key).await;
            let _ = cell.update_in(cx, |cell, w, cx| cell.finish_recovery(result, w, cx));
        }));
    }
    fn finish_recovery(
        &mut self,
        result: Result<Option<String>, ()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.loaded = true;
        match result {
            Ok(raw) => {
                self.stored = raw.clone();
                self.wanted = raw.clone();
                let draft = raw
                    .as_deref()
                    .map(serde_json::from_str::<Draft>)
                    .transpose();
                match draft {
                    Ok(Some(draft))
                        if draft.revision > 0
                            && matches!(
                                draft.kind.unwrap_or(ColumnKind::Text),
                                ColumnKind::Text | ColumnKind::Number
                            )
                            && self.accepted.as_ref().is_none_or(|cell| {
                                cell.value.kind() == draft.kind.unwrap_or(ColumnKind::Text)
                            }) =>
                    {
                        self.kind = draft.kind.unwrap_or(ColumnKind::Text);
                        self.baseline = draft.revision;
                        self.input
                            .update(cx, |input, cx| input.set_value(draft.value.clone(), w, cx));
                        self.failed_value = if draft.failed {
                            Some(RetainedValue {
                                value: draft.value.clone(),
                                revision: draft.revision,
                            })
                        } else {
                            draft.previous_failure
                        };
                        self.failed = self.failed_value.is_some();
                        self.unsubmitted = (!draft.failed).then(|| RetainedValue {
                            value: draft.value.clone(),
                            revision: draft.revision,
                        });
                        self.editing = !draft.failed && self.accepted.is_some();
                        if self.name.is_empty() || self.accepted.is_none() {
                            self.name = draft.item_name;
                        }
                        if self.title.is_empty() || self.accepted.is_none() {
                            self.title = draft.column_title;
                        }
                        self.error = self.failed.then(|| {
                            "This change could not be confirmed. Your draft is retained.".into()
                        });
                        if self.editing {
                            self.input.update(cx, |input, cx| input.focus(w, cx));
                        }
                        self.unreadable = false;
                    }
                    Ok(None) => {
                        self.unreadable = false;
                    }
                    _ => {
                        self.unreadable = true;
                    }
                }
            }
            Err(()) => self.unreadable = true,
        }
        cx.notify();
    }

    fn open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editable
            || self.blocked
            || self.pending()
            || !self.loaded
            || self.accepted.is_none()
        {
            return;
        }
        self.editing = true;
        self.baseline = self
            .unsubmitted
            .as_ref()
            .map_or(self.accepted_revision(), |draft| draft.revision);
        let value = self.unsubmitted.as_ref().map_or_else(
            || self.accepted_text().to_owned(),
            |draft| draft.value.clone(),
        );
        self.input
            .update(cx, |input, cx| input.set_value(value, w, cx));
        if !self.failed {
            self.error = None;
        }
        self.input.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    pub(super) fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.editing || self.pending() {
            return false;
        }
        self.editing = false;
        self.unsubmitted = None;
        if self.failed {
            self.retain(w, cx);
        } else {
            self.error = None;
            self.wanted = None;
            self.pump_storage(w, cx);
        }
        self.focus.focus(w, cx);
        cx.notify();
        true
    }

    fn retain(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.unreadable = false;
        self.storage_failed = false;
        if self.editing {
            self.unsubmitted = Some(RetainedValue {
                value: self.input.read(cx).value().to_string(),
                revision: self.baseline,
            });
        }
        let pending = self.saving.then(|| RetainedValue {
            value: self.input.read(cx).value().to_string(),
            revision: self.baseline,
        });
        let failure = pending.or_else(|| self.failed_value.clone());
        let journal = if let Some(draft) = &self.unsubmitted {
            Some(Draft {
                kind: Some(self.kind),
                value: draft.value.clone(),
                revision: draft.revision,
                failed: false,
                previous_failure: failure,
                item_name: self.name.clone(),
                column_title: self.title.clone(),
            })
        } else {
            failure.map(|failure| Draft {
                kind: Some(self.kind),
                value: failure.value,
                revision: failure.revision,
                failed: true,
                previous_failure: None,
                item_name: self.name.clone(),
                column_title: self.title.clone(),
            })
        };
        self.wanted = journal.and_then(|journal| serde_json::to_string(&journal).ok());
        self.pump_storage(w, cx);
        cx.notify();
    }

    fn pump_storage(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.storing || self.storage_failed || !self.loaded {
            return;
        }
        if self.stored == self.wanted {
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
                }
                cx.notify();
            });
        }));
    }

    fn submit(&mut self, return_focus: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.editing
            || !self.editable
            || self.blocked
            || self.pending()
            || self.accepted.is_none()
        {
            return;
        }
        let value = self.input.read(cx).value().to_string();
        if self.kind == ColumnKind::Number
            && !value.trim().is_empty()
            && !plain_number(value.trim())
        {
            self.error = Some(NUMBER_ERROR.into());
            cx.notify();
            return;
        }
        self.editing = false;
        self.unsubmitted = None;
        self.error = None;
        if value == self.accepted_text() {
            if self.failed {
                self.retain(w, cx);
            } else {
                self.wanted = None;
                self.pump_storage(w, cx);
            }
        } else {
            self.begin_save(value, self.baseline, w, cx);
        }
        if return_focus {
            self.focus.focus(w, cx);
        }
        cx.notify();
    }

    fn begin_save(&mut self, value: String, revision: i64, w: &mut Window, cx: &mut Context<Self>) {
        self.saving = true;
        self.failed = false;
        self.failed_value = None;
        self.baseline = revision;
        self.pending = Some(CellEdit {
            revision,
            value: if self.kind == ColumnKind::Number {
                CellValue::Number((!value.trim().is_empty()).then(|| value.trim().to_owned()))
            } else {
                CellValue::Text((!value.is_empty()).then_some(value))
            },
        });
        self.retain(w, cx);
        self.send_pending(w, cx);
    }

    fn send_pending(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.pending.take() else {
            return;
        };
        let (binding, board, column, item, executor) = (
            self.binding.clone(),
            self.board,
            self.column,
            self.item,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = session::save_cell(&binding, board, column, item, &edit, &executor).await;
            let reread = if result.as_ref().is_err_and(|error| !access_error(error)) {
                Some(session::read_columns(&binding, board, &executor).await)
            } else {
                None
            };
            let _ = cell.update_in(cx, |cell, w, cx| cell.finish_save(result, reread, w, cx));
        }));
    }

    fn finish_save(
        &mut self,
        result: Result<TypedCell, EditError>,
        reread: Option<Result<boardcraft_mobile_edit_client::ColumnTable, EditError>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.saving = false;
        match result {
            Ok(saved) => {
                if saved.revision >= self.accepted_revision() {
                    self.accepted = Some(saved);
                }
                self.failed = false;
                self.failed_value = None;
                self.error = None;
                self.retain(w, cx);
                cx.emit(TextEvent::Changed);
            }
            Err(error) => {
                self.failed = true;
                self.failed_value = Some(RetainedValue {
                    value: self.input.read(cx).value().to_string(),
                    revision: self.baseline,
                });
                self.error = Some(match error {
                    EditError::NumberFormat => NUMBER_FORMAT_ERROR,
                    EditError::NumberInexact => NUMBER_INEXACT_ERROR,
                    EditError::InvalidDraft if self.kind == ColumnKind::Number => "This number could not be saved. Your draft is retained.",
                    EditError::InvalidDraft => "Text cells support up to 100,000 characters. Your draft is retained.",
                    EditError::Conflict => "This item changed. Review the current value before retrying your retained draft.",
                    EditError::Missing => "This column or item is unavailable. Your draft is retained.",
                    _ => "This change could not be confirmed. Your draft is retained.",
                }.into());
                if access_error(&error) {
                    self.editable = false;
                    cx.emit(TextEvent::AccessLost(error));
                } else {
                    if let Some(Ok(read)) = &reread
                        && let Some(saved) = read
                            .cells
                            .iter()
                            .find(|cell| cell.column_id == self.column && cell.item_id == self.item)
                        && saved.revision >= self.accepted_revision()
                    {
                        self.accepted = Some(saved.clone());
                    }
                    if let Some(Err(error)) = reread
                        .as_ref()
                        .filter(|read| read.as_ref().is_err_and(access_error))
                    {
                        self.editable = false;
                        cx.emit(TextEvent::AccessLost(*error));
                    } else {
                        cx.emit(TextEvent::Changed);
                    }
                }
                self.retain(w, cx);
            }
        }
        cx.notify();
    }

    fn retry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editing {
            self.submit(false, w, cx);
        }
        if self.pending() || !self.editable || self.blocked {
            return;
        }
        self.reading = true;
        let failure = self.failed_value.clone().unwrap_or(RetainedValue {
            value: self.input.read(cx).value().to_string(),
            revision: self.baseline,
        });
        let (binding, board, executor) = (
            self.binding.clone(),
            self.board,
            cx.background_executor().clone(),
        );
        self.request = Some(cx.spawn_in(w, async move |cell, cx| {
            let result = session::read_columns(&binding, board, &executor).await;
            let _ = cell.update_in(cx, |cell, w, cx| {
                cell.reading = false;
                match result {
                    Ok(read) => {
                        if let Some(saved) = read.cells.into_iter().find(|saved| {
                            saved.column_id == cell.column && saved.item_id == cell.item
                        }) {
                            let value = failure.value;
                            cell.accepted = Some(saved);
                            if value == cell.accepted_text() {
                                cell.failed = false;
                                cell.failed_value = None;
                                cell.error = None;
                                cell.retain(w, cx);
                                cx.emit(TextEvent::Changed);
                            } else {
                                cell.error = None;
                                cell.input
                                    .update(cx, |input, cx| input.set_value(value.clone(), w, cx));
                                cell.begin_save(value, cell.accepted_revision(), w, cx);
                            }
                        } else {
                            cell.error = Some(
                                "This column or item is unavailable. Your draft is retained."
                                    .into(),
                            );
                        }
                    }
                    Err(error) => {
                        cell.error = Some(
                            "Could not read the current value. Your draft is retained.".into(),
                        );
                        if access_error(&error) {
                            cell.editable = false;
                            cx.emit(TextEvent::AccessLost(error));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn notice(
        &self,
        entity: &Entity<Self>,
        width: gpui_kit::Pixels,
        horizontal_offset: gpui_kit::Pixels,
        cx: &App,
    ) -> Option<AnyElement> {
        if !self.failed && !self.storage_failed && !self.unreadable {
            return None;
        }
        let dismiss = entity.downgrade();
        let message = if self.failed {
            self.error.as_deref().unwrap_or("Your draft is retained.")
        } else if self.unreadable {
            "A saved cell draft could not be read. Its saved contents have been kept."
        } else if self.storage_failed {
            "This cell draft could not be retained. Keep the editor open until it is saved."
        } else {
            self.error
                .as_deref()
                .unwrap_or("This change could not be saved. Your draft is retained.")
        };
        let name = if self.name.is_empty() {
            "Unavailable item"
        } else {
            &self.name
        };
        let context = if self.accepted.is_none() {
            format!(
                "{name} · {}",
                if self.title.is_empty() {
                    "Unavailable column"
                } else {
                    &self.title
                }
            )
        } else {
            name.to_owned()
        };
        let message = if self.failed {
            format!("{context}: this change could not be saved. {message}")
        } else {
            format!("{context}: {message}")
        };
        Some(
            div()
                .id(key(format!("text-failure-{}-{}", self.column, self.item)))
                .role(Role::Alert)
                .test_support()
                .flex()
                .flex_wrap()
                .items_center()
                .relative()
                .left(horizontal_offset)
                .w_full()
                .min_w_0()
                .max_w(width)
                .p_3()
                .mb_3()
                .border_1()
                .border_color(cx.theme().danger)
                .bg(cx.theme().danger.opacity(0.08))
                .text_size(rems(0.8125))
                .child(div().min_w_0().child(message))
            .when(self.failed&&self.storage_failed,|notice|notice.child("This cell draft could not be retained. Keep the editor open until it is saved."))
                .when(self.failed, |notice| {
                    let retry = entity.downgrade();
                    notice
                        .child(
                            Button::new(key(format!("text-retry-{}-{}", self.column, self.item)))
                                .label("Retry change")
                                .link()
                                .h(rems(1.75))
                                .px_2()
                                .py_1()
                                .text_size(rems(0.8125))
                                .text_color(cx.theme().foreground)
                                .when(self.presentation.is_touch(), |button| button.min_h(rems(2.75)))
                                .disabled(self.pending() || !self.editable || self.blocked)
                                .on_click(move |_, w, cx| {
                                    let _ = retry.update(cx, |cell, cx| cell.retry(w, cx));
                                }),
                        )
                        .child(
                            Button::new(key(format!("text-dismiss-{}-{}", self.column, self.item)))
                                .label("Dismiss")
                                .link()
                                .h(rems(1.75))
                                .px_2()
                                .py_1()
                                .text_size(rems(0.8125))
                                .text_color(cx.theme().foreground)
                                .when(self.presentation.is_touch(), |button| button.min_h(rems(2.75)))
                                .disabled(self.pending())
                                .on_click(move |_, w, cx| {
                                    let _ = dismiss.update(cx, |cell, cx| {
                                        if cell.pending() {
                                            return;
                                        }
                                        cell.failed = false;
                                        cell.failed_value = None;
                                        cell.error = None;
                                        cell.retain(w,cx);
                                        cx.notify();
                                    });
                                }),
                        )
                })
                .into_any_element(),
        )
    }
}

impl Render for TextCell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = !self.editable || self.blocked || self.pending() || !self.loaded;
        let mut lane = div()
            .w_full()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .relative();
        if self.accepted.is_none() {
            return lane.child("Unavailable");
        }
        if self.editing {
            lane = lane
                .capture_action(cx.listener(
                    |cell, _: &gpui_kit::component::input::Escape, w, cx| {
                        cell.cancel(w, cx);
                        cx.stop_propagation();
                    },
                ))
                .capture_action(cx.listener(
                    |cell, _: &gpui_kit::component::input::Enter, w, cx| {
                        cell.submit(true, w, cx);
                        cx.stop_propagation();
                    },
                ))
                .child(
                    Input::new(&self.input)
                        .id(key(format!("text-input-{}-{}", self.column, self.item)))
                        .w_full()
                        .bordered(false)
                        .disabled(disabled)
                        .aria_label(format!("Edit {} for {}", self.title, self.name))
                        .when(self.presentation.is_touch(), |input| input.large()),
                );
            if let Some(error) = self
                .error
                .as_ref()
                .filter(|error| error.as_str() == NUMBER_ERROR)
            {
                lane = lane.child(
                    deferred(
                        div()
                            .id(key(format!("cell-error-{}-{}", self.column, self.item)))
                            .role(Role::Alert)
                            .test_support()
                            .absolute()
                            .top_full()
                            .left_0()
                            .w(rems(15.))
                            .p_2()
                            .bg(cx.theme().background)
                            .text_color(cx.theme().danger)
                            .text_sm()
                            .shadow_md()
                            .occlude()
                            .child(error.clone()),
                    )
                    .with_priority(15),
                );
            }
            if self.accepted_text() != self.input.read(cx).value().as_ref()
                && self.accepted_revision() > self.baseline
            {
                lane = lane.child(div().absolute().bottom_full().left_0().w_80().p_2().bg(cx.theme().popover).text_sm().child(format!("Changed while you were editing. Latest saved: {}. Your draft is unchanged.", if self.accepted_text().is_empty() {"Empty"} else {self.accepted_text()})));
            }
        } else {
            let value = if self.saving {
                self.input.read(cx).value().to_string()
            } else {
                self.accepted_text().to_owned()
            };
            let label = if self.saving {
                format!("{value} Saving…")
            } else if !self.loaded {
                "Loading…".into()
            } else {
                value.clone()
            };
            lane = lane.child(
                Button::new(key(format!("text-cell-{}-{}", self.column, self.item)))
                    .ghost()
                    .rounded_none()
                    .track_focus(&self.focus)
                    .w_full()
                    .h_full()
                    .min_h(rems(if self.presentation.is_touch() {
                        2.75
                    } else {
                        2.25
                    }))
                    .disabled(disabled)
                    .accessibility_label(format!(
                        "{} for {}: {}",
                        self.title,
                        self.name,
                        if value.is_empty() { "Empty" } else { &value }
                    ))
                    .child(div().w_full().min_w_0().truncate().child(label))
                    .on_click(cx.listener(|cell, _, w, cx| cell.open(w, cx))),
            );
        }
        lane
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{
        TestAppContext,
        test::{TestEventExt, TestWindowExt},
    };
    fn ids() -> (Uuid, Uuid) {
        (Uuid::from_u128(501), Uuid::from_u128(59))
    }
    fn trigger(item: Uuid) -> String {
        format!("text-cell-{}-{item}", ids().0)
    }
    fn input(item: Uuid) -> String {
        format!("text-input-{}-{item}", ids().0)
    }
    fn deliver(
        cell: &Entity<TextCell>,
        value: Option<&str>,
        revision: i64,
        w: &mut Window,
        cx: &mut App,
    ) {
        cell.update(cx, |cell, cx| {
            cell.request = None;
            cell.pending = None;
            cell.finish_save(
                Ok(TypedCell {
                    column_id: cell.column,
                    item_id: cell.item,
                    revision,
                    value: if cell.kind == ColumnKind::Number {
                        CellValue::Number(value.map(str::to_owned))
                    } else {
                        CellValue::Text(value.map(str::to_owned))
                    },
                }),
                None,
                w,
                cx,
            );
        });
    }
    #[gpui_kit::test]
    fn number_cell_validates_raw_draft_trims_saves_canonical_ack_and_clears(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(crate::groups::columns::tests::number_snapshot(160), w, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.input("1,000", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).editing);
            assert!(!cell.read(cx).pending());
            assert_eq!(cell.read(cx).error.as_deref(), Some(NUMBER_ERROR));
            assert!(w.find(format!("cell-error-{column}-{item}")).visible());
            w.press("secondary-a", cx);
            w.input(" +001.2300 ", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).saving);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(journal.kind, Some(ColumnKind::Number));
            assert_eq!(journal.value, " +001.2300 ");
            deliver(&cell, Some("1.2300"), 2, w, cx);
            assert_eq!(cell.read(cx).accepted_number(), Some("1.2300"));
            w.click(trigger(item), cx);
            w.press("enter", cx);
            assert!(!cell.read(cx).pending());
            assert_eq!(cell.read(cx).accepted_revision(), 2);
            w.click(trigger(item), cx);
            w.press("secondary-a", cx);
            w.input("   ", cx);
            w.click("board-search-input", cx);
            assert!(cell.read(cx).saving);
            deliver(&cell, None, 3, w, cx);
            assert!(matches!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Number(None)
            ));
            assert!(!cell.read(cx).failed);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_scale_ack_then_same_revision_read_refreshes_total_without_replacing_fresh_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let mut read = crate::groups::columns::tests::number_snapshot(160);
        read.cells[0].value = CellValue::Number(Some("12.50".into()));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| table.accept_columns(read.clone(), w, cx));
        })
        .unwrap();
        cx.run_until_parked();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("number-total-g-a-{column}")).label(),
                Some("12.50")
            );
            w.click(trigger(item), cx);
            w.press("secondary-a", cx);
            w.input("12.500", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).saving);
            deliver(&cell, Some("12.500"), 2, w, cx);
            w.render_frame(cx);
            assert_eq!(cell.read(cx).accepted_number(), Some("12.500"));
            assert_eq!(cell.read(cx).accepted_revision(), 2);
            assert_eq!(
                w.find(format!("number-total-g-a-{column}")).label(),
                Some("12.500")
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.click(trigger(item), cx);
            w.press("secondary-a", cx);
            w.input(" +0007.0000 ", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let raw = " +0007.0000 ";
            let journal = cell.read(cx).wanted.clone();
            assert!(journal.is_some());
            read.cells[0].revision = 2;
            table.update(cx, |table, cx| table.accept_columns(read.clone(), w, cx));
            w.render_frame(cx);
            let state = cell.read(cx);
            assert_eq!(state.accepted_number(), Some("12.50"));
            assert_eq!(state.accepted_revision(), 2);
            assert!(state.editing);
            assert_eq!(w.find(input(item)).value(), Some(raw));
            assert_eq!(state.wanted, journal);
            let draft: Draft = serde_json::from_str(state.wanted.as_deref().unwrap()).unwrap();
            assert_eq!(draft.kind, Some(ColumnKind::Number));
            assert_eq!(draft.value, raw);
            assert_eq!(draft.revision, 2);
            assert!(!draft.failed);
            assert_eq!(
                w.find(format!("number-total-g-a-{column}")).label(),
                Some("12.50")
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_precision_failures_show_preservation_advice_and_retain_exact_raw_intent(
        cx: &mut TestAppContext,
    ) {
        for (error, raw, message) in [
            (
                EditError::NumberFormat,
                " +79228162514264337593543950336 ",
                NUMBER_FORMAT_ERROR,
            ),
            (
                EditError::NumberInexact,
                " 0.00000000000000000000000000001 ",
                NUMBER_INEXACT_ERROR,
            ),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.accept_columns(crate::groups::columns::tests::number_snapshot(160), w, cx)
                });
            })
            .unwrap();
            cx.run_until_parked();
            let (column, item) = ids();
            let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.click(trigger(item), cx);
                w.input(raw, cx);
                w.press("enter", cx);
                assert!(cell.read(cx).saving);
                cell.update(cx, |cell, cx| {
                    cell.request = None;
                    cell.finish_save(Err(error), None, w, cx);
                });
                w.render_frame(cx);
                assert!(w.find(format!("text-failure-{column}-{item}")).visible());
                let state = cell.read(cx);
                assert!(state.failed);
                assert_eq!(state.error.as_deref(), Some(message));
                assert_eq!(state.accepted_number(), None);
                let draft: Draft = serde_json::from_str(state.wanted.as_deref().unwrap()).unwrap();
                assert_eq!(draft.kind, Some(ColumnKind::Number));
                assert_eq!(draft.value, raw);
                assert!(draft.failed);
            })
            .unwrap();
        }
    }
    #[gpui_kit::test]
    fn panned_number_failure_banner_keeps_retry_and_dismiss_inside_the_visible_board(
        cx: &mut TestAppContext,
    ) {
        for (width, presentation, inset) in [
            (360., UiPresentation::Mobile, 16.),
            (673., UiPresentation::Desktop, 24.),
        ] {
            let (window, table) = crate::groups::columns::tests::visit(cx);
            cx.simulate_window_resize(
                window,
                gpui_kit::size(gpui_kit::px(width), gpui_kit::px(888.)),
            );
            cx.update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    table.accept_columns(
                        crate::groups::columns::tests::number_snapshot(160),
                        w,
                        cx,
                    );
                });
            })
            .unwrap();
            cx.run_until_parked();
            let (column, item) = ids();
            let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                w.render_frame(cx);
                w.scroll(
                    "content-scroll",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(-244.),
                        gpui_kit::px(0.),
                    )),
                    cx,
                );
                let bounds = w.find(trigger(item)).bounds();
                let frozen = w.find(format!("name-cell-{item}")).bounds();
                let point = gpui_kit::point(
                    (bounds.left() + gpui_kit::px(12.)).max(frozen.right() + gpui_kit::px(8.)),
                    bounds.center().y,
                );
                w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
                w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
                w.input("0.00000000000000000000000000001", cx);
                w.press("enter", cx);
                cell.update(cx, |cell, cx| {
                    cell.request = None;
                    cell.finish_save(Err(EditError::NumberInexact), None, w, cx);
                });
                w.render_frame(cx);
                let viewport = w.find("content-scroll").bounds();
                let notice = w.find(format!("text-failure-{column}-{item}")).bounds();
                assert_eq!(notice.left(), viewport.left() + gpui_kit::px(inset));
                assert!(notice.right() <= viewport.right());
                for action in ["text-retry", "text-dismiss"] {
                    let bounds = w.find(format!("{action}-{column}-{item}")).bounds();
                    assert!(bounds.left() >= viewport.left());
                    assert!(bounds.right() <= viewport.right());
                    if presentation.is_touch() {
                        assert!(bounds.size.height >= gpui_kit::px(44.));
                    }
                }
                w.click(format!("text-retry-{column}-{item}"), cx);
                assert!(cell.read(cx).reading);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert!(cell.read(cx).failed);
                assert!(!cell.read(cx).reading);
                w.click(format!("text-dismiss-{column}-{item}"), cx);
                assert!(!cell.read(cx).failed);
                assert!(cell.read(cx).failed_value.is_none());
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn number_cell_recovery_keeps_kind_raw_failure_and_independent_fresh_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (_, item) = ids();
        let orphan = Uuid::from_u128(950);
        let raw = serde_json::to_string(&Draft {
            kind: Some(ColumnKind::Number),
            value: " +.2500 ".into(),
            revision: 1,
            failed: false,
            previous_failure: Some(RetainedValue {
                value: "79228162514264337593543950336".into(),
                revision: 1,
            }),
            item_name: "Ink".into(),
            column_title: "Numbers".into(),
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.recover_stored_cells(
                    vec![session::StoredCellDraft {
                        item,
                        column: orphan,
                        value: raw,
                    }],
                    w,
                    cx,
                )
            });
            let cell = table.read(cx).columns.text[&(orphan, item)].clone();
            assert_eq!(cell.read(cx).kind, ColumnKind::Number);
            assert!(cell.read(cx).accepted.is_none());
            w.render_frame(cx);
            w.click(format!("text-dismiss-{orphan}-{item}"), cx);
            let draft: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(draft.kind, Some(ColumnKind::Number));
            assert_eq!(draft.value, " +.2500 ");
            assert!(draft.previous_failure.is_none());
            let mut read = crate::groups::columns::tests::number_snapshot(160);
            read.columns[1].id = orphan;
            for cell in &mut read.cells {
                cell.column_id = orphan;
            }
            table.update(cx, |table, cx| table.accept_columns(read, w, cx));
            w.render_frame(cx);
            w.click(format!("text-cell-{orphan}-{item}"), cx);
            assert_eq!(
                w.find(format!("text-input-{orphan}-{item}")).value(),
                Some(" +.2500 ")
            );
            w.press("escape", cx);
            assert_eq!(cell.read(cx).kind, ColumnKind::Number);
            assert!(!cell.read(cx).failed);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn number_error_panel_wraps_below_the_editor_and_occludes_the_following_cell(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        cx.simulate_window_resize(
            window,
            gpui_kit::size(gpui_kit::px(673.), gpui_kit::px(888.)),
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                let groups = serde_json::from_value(serde_json::json!([{"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[{"id":Uuid::from_u128(59),"title":"Ink","revision":1},{"id":Uuid::from_u128(61),"title":"Sketch","revision":1}]}])).unwrap();
                table.read = MainTableRead::from_response(groups,7,1,true,true).unwrap();
                table.mount(w,cx);
                table.accept_columns(crate::groups::columns::tests::number_snapshot(160),w,cx);
            });
        }).unwrap();
        cx.run_until_parked();
        let (column, item) = ids();
        let other = Uuid::from_u128(61);
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.render_frame(cx);
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(-10_000.),
                    gpui_kit::px(0.),
                )),
                cx,
            );
            w.click(trigger(item), cx);
            w.input("1,234", cx);
            w.press("enter", cx);
            let input = w.find(input(item)).bounds();
            let error = w.find(format!("cell-error-{column}-{item}")).bounds();
            assert_eq!(error.size.width, gpui_kit::px(240.));
            assert_eq!(error.left(), input.left());
            assert!(error.top() >= input.bottom());
            assert!(error.top() - input.bottom() <= gpui_kit::px(4.));
            let point = w.find(trigger(other)).bounds().center();
            assert!(point.x >= error.left() && point.x <= error.right());
            assert!(point.y >= error.top() && point.y <= error.bottom());
            w.pointer_down(point, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(point, gpui_kit::MouseButton::Left, cx);
            assert!(
                table.read(cx).columns.text[&(column, item)]
                    .read(cx)
                    .editing
            );
            assert!(
                !table.read(cx).columns.text[&(column, other)]
                    .read(cx)
                    .editing
            );
            assert!(w.try_find(format!("text-input-{column}-{other}")).is_none());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_preserves_whitespace_cancels_and_clears_through_keyboard(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.input("  draft  ", cx);
            w.press("escape", cx);
            assert!(!cell.read(cx).editing);
            assert_eq!(cell.read(cx).accepted_text(), "");
            w.click(trigger(item), cx);
            w.input("  accepted  ", cx);
            assert!(
                cell.read(cx).editing,
                "editing={}, value={:?}, blocked={}, editable={}, loaded={}",
                cell.read(cx).editing,
                cell.read(cx).input.read(cx).value(),
                cell.read(cx).blocked,
                cell.read(cx).editable,
                cell.read(cx).loaded
            );
            assert_eq!(
                cell.read(cx).input.read(cx).value().as_ref(),
                "  accepted  "
            );
            w.press("enter", cx);
            assert!(
                cell.read(cx).saving,
                "editing={}, value={:?}, failed={}, error={:?}",
                cell.read(cx).editing,
                cell.read(cx).input.read(cx).value(),
                cell.read(cx).failed,
                cell.read(cx).error
            );
            assert!(!cell.read(cx).editing);
            deliver(&cell, Some("  accepted  "), 2, w, cx);
            w.render_frame(cx);
            assert_eq!(cell.read(cx).accepted_text(), "  accepted  ");
            let read = table.read(cx).read.clone();
            table.update(cx, |table, _| {
                table.binding = session::Session::with_snapshot_for_tests(read)
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.press("secondary-a", cx);
            w.press("backspace", cx);
            w.press("enter", cx);
            assert!(cell.read(cx).saving);
            assert_eq!(cell.read(cx).input.read(cx).value().as_ref(), "");
            deliver(&cell, None, 3, w, cx);
            w.render_frame(cx);
            assert_eq!(
                cell.read(cx).accepted.as_ref().unwrap().value,
                CellValue::Text(None)
            );
            assert!(!cell.read(cx).editing);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_failed_save_keeps_intent_and_other_cell_usable(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let other = Uuid::from_u128(61);
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            w.click(trigger(item), cx);
            w.input("  retained  ", cx);
            w.click(trigger(other), cx);
            assert!(!table.read(cx).pending);
            assert_eq!(w.find(input(other)).focused(), Some(true));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(
                cell.read(cx).failed,
                "editing={},saving={},reading={},value={:?},editable={},blocked={}",
                cell.read(cx).editing,
                cell.read(cx).saving,
                cell.read(cx).reading,
                cell.read(cx).input.read(cx).value(),
                cell.read(cx).editable,
                cell.read(cx).blocked
            );
            assert!(!cell.read(cx).saving);
            assert_eq!(cell.read(cx).accepted_text(), "");
            let stored = cell.read(cx).stored.clone().unwrap();
            let retained: Draft = serde_json::from_str(&stored).unwrap();
            assert_eq!(retained.value, "  retained  ");
            assert!(retained.failed);
            assert_eq!(w.find(input(other)).focused(), Some(true));
            w.click(format!("text-retry-{column}-{item}"), cx);
            assert!(cell.read(cx).reading);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).saving);
            assert_eq!(
                cell.read(cx).input.read(cx).value().as_ref(),
                "  retained  "
            );
            w.click(format!("text-dismiss-{column}-{item}"), cx);
            assert!(!cell.read(cx).failed);
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_reopens_retained_draft_and_failed_intent_without_replay(cx: &mut TestAppContext) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            let raw = serde_json::to_string(&Draft {
                value: "  recovered  ".into(),
                revision: 1,
                failed: false,
                previous_failure: None,
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            assert_eq!(w.find(input(item)).value(), Some("  recovered  "));
            cell.update(cx, |cell, cx| {
                cell.sync(
                    &TypedCell {
                        column_id: column,
                        item_id: item,
                        revision: 2,
                        value: CellValue::Text(Some("Peer value".into())),
                    },
                    "Notes",
                    "Ink",
                    cx,
                )
            });
            w.render_frame(cx);
            assert_eq!(w.find(input(item)).value(), Some("  recovered  "));
            w.press("escape", cx);
            let raw = serde_json::to_string(&Draft {
                value: "failed intent".into(),
                revision: 1,
                failed: true,
                previous_failure: None,
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).pending());
            assert!(cell.read(cx).request.is_none());
            assert!(w.find(format!("text-retry-{column}-{item}")).visible());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_corrupt_or_unavailable_local_storage_does_not_block_server_submission(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            cell.update(cx, |cell, cx| {
                cell.finish_recovery(Ok(Some("corrupt bytes".into())), w, cx)
            });
            w.render_frame(cx);
            assert_ne!(w.find(trigger(item)).disabled(), Some(true));
            assert_eq!(cell.read(cx).stored.as_deref(), Some("corrupt bytes"));
            w.click(trigger(item), cx);
            w.input("Replacement", cx);
            cell.update(cx, |cell, _| cell.storage_failed = true);
            w.press("enter", cx);
            assert!(cell.read(cx).saving);
            assert!(cell.read(cx).request.is_some());
            cell.update(cx, |cell, cx| {
                cell.request = None;
                cell.saving = false;
                cell.failed = false;
                cell.finish_recovery(Err(()), w, cx);
            });
            w.render_frame(cx);
            w.click(trigger(item), cx);
            assert!(cell.read(cx).editing);
            cell.read(cx)
                .input
                .clone()
                .update(cx, |input, cx| input.set_value("😀".repeat(50_001), w, cx));
            w.press("enter", cx);
            assert!(!cell.read(cx).editing);
            assert!(cell.read(cx).saving);
            assert!(cell.read(cx).request.is_some());
            cell.update(cx, |cell, cx| {
                cell.request = None;
                cell.finish_save(Err(EditError::InvalidDraft), None, w, cx);
            });
            assert!(cell.read(cx).failed);
            assert!(!cell.read(cx).editing);
            assert_eq!(
                cell.read(cx).input.read(cx).value().encode_utf16().count(),
                100_002
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_fresh_draft_escape_and_retry_keep_the_original_failed_intent(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let (column, item) = ids();
        let cell = cx.update(|cx| table.read(cx).columns.text[&(column, item)].clone());
        cx.update_window(window, |_, w, cx| {
            let raw = serde_json::to_string(&Draft {
                value: "Original failed text".into(),
                revision: 1,
                failed: true,
                previous_failure: None,
                ..Default::default()
            })
            .unwrap();
            cell.update(cx, |cell, cx| cell.finish_recovery(Ok(Some(raw)), w, cx));
            w.render_frame(cx);
            w.click(trigger(item), cx);
            assert_eq!(w.find(input(item)).value(), Some(""));
            w.input("Fresh draft", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(journal.value, "Fresh draft");
            assert!(!journal.failed);
            assert_eq!(
                journal.previous_failure.unwrap().value,
                "Original failed text"
            );
            w.press("escape", cx);
            assert!(cell.read(cx).failed);
            let journal: Draft =
                serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert!(journal.failed);
            assert_eq!(journal.value, "Original failed text");
            w.click(format!("text-retry-{column}-{item}"), cx);
            assert!(cell.read(cx).reading);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(cell.read(cx).failed);
            assert_eq!(
                cell.read(cx).failed_value.as_ref().unwrap().value,
                "Original failed text"
            );
            assert!(!cell.read(cx).pending());
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn text_cell_cold_orphan_failures_retry_without_writes_and_dismiss_keeps_fresh_draft(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = crate::groups::columns::tests::visit(cx);
        let missing_column = Uuid::from_u128(900);
        let missing_item = Uuid::from_u128(999);
        let active_column = Uuid::from_u128(501);
        let item = Uuid::from_u128(59);
        let unsubmitted_column = Uuid::from_u128(901);
        let writes = std::rc::Rc::new(std::cell::Cell::new(0));
        let missing_column_record = serde_json::to_string(&Draft {
            kind: None,
            value: "Independent unsubmitted text".into(),
            revision: 1,
            failed: false,
            previous_failure: Some(RetainedValue {
                value: "Failed original text".into(),
                revision: 1,
            }),
            item_name: "Captured Ink".into(),
            column_title: "Removed Notes".into(),
        })
        .unwrap();
        let missing_item_record = serde_json::to_string(&Draft {
            kind: None,
            value: "Another failed value".into(),
            revision: 2,
            failed: true,
            previous_failure: None,
            item_name: "Archived Sketch".into(),
            column_title: "Notes".into(),
        })
        .unwrap();
        let only_draft = serde_json::to_string(&Draft {
            value: "Keep without a surrogate row".into(),
            revision: 1,
            failed: false,
            ..Default::default()
        })
        .unwrap();
        cx.update_window(window, |_, w, cx| {
            let read = table.read(cx).read.clone();
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_and_writes_for_tests(
                    read,
                    crate::groups::columns::tests::snapshot(240),
                    writes.clone(),
                );
                table.recover_stored_cells(
                    vec![
                        session::StoredCellDraft {
                            item,
                            column: missing_column,
                            value: missing_column_record,
                        },
                        session::StoredCellDraft {
                            item: missing_item,
                            column: active_column,
                            value: missing_item_record,
                        },
                        session::StoredCellDraft {
                            item,
                            column: unsubmitted_column,
                            value: only_draft,
                        },
                    ],
                    w,
                    cx,
                );
            });
            w.render_frame(cx);
            let column_cell = table.read(cx).columns.text[&(missing_column, item)].clone();
            let item_cell = table.read(cx).columns.text[&(active_column, missing_item)].clone();
            assert!(column_cell.read(cx).accepted.is_none());
            assert!(item_cell.read(cx).accepted.is_none());
            assert!(
                !table
                    .read(cx)
                    .columns
                    .text
                    .contains_key(&(unsubmitted_column, item))
            );
            assert_eq!(column_cell.read(cx).name, "Captured Ink");
            assert_eq!(column_cell.read(cx).title, "Removed Notes");
            assert!(w.try_find(trigger(missing_item)).is_none());
            assert!(
                w.try_find(format!("text-cell-{missing_column}-{item}"))
                    .is_none()
            );
            assert!(
                w.find(format!("text-retry-{missing_column}-{item}"))
                    .visible()
            );
            assert!(
                w.find(format!("text-retry-{active_column}-{missing_item}"))
                    .visible()
            );
            w.click(format!("text-retry-{missing_column}-{item}"), cx);
            w.click(format!("text-retry-{active_column}-{missing_item}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(writes.get(), 0);
            for id in [(missing_column, item), (active_column, missing_item)] {
                let cell = &table.read(cx).columns.text[&id];
                assert!(cell.read(cx).accepted.is_none());
                assert!(!cell.read(cx).saving);
                assert!(cell.read(cx).pending.is_none());
                assert!(
                    cell.read(cx)
                        .error
                        .as_ref()
                        .unwrap()
                        .contains("unavailable")
                );
            }
            w.click(format!("text-dismiss-{missing_column}-{item}"), cx);
            let cell = table.read(cx).columns.text[&(missing_column, item)].clone();
            assert!(!cell.read(cx).failed);
            assert!(cell.read(cx).failed_value.is_none());
            let kept: Draft = serde_json::from_str(cell.read(cx).wanted.as_ref().unwrap()).unwrap();
            assert_eq!(kept.value, "Independent unsubmitted text");
            assert!(!kept.failed);
            assert!(kept.previous_failure.is_none());
            assert!(cell.read(cx).accepted.is_none());
            assert!(!cell.read(cx).editing);
            w.render_frame(cx);
            assert!(
                w.try_find(format!("text-retry-{missing_column}-{item}"))
                    .is_none()
            );
            let mut returned = crate::groups::columns::tests::snapshot(240);
            let mut column = returned.columns[1].clone();
            column.id = missing_column;
            column.title = "Removed Notes".into();
            column.position = 2;
            returned.columns.push(column);
            returned.cells.push(TypedCell {
                column_id: missing_column,
                item_id: item,
                revision: 1,
                value: CellValue::Text(None),
            });
            let read = table.read(cx).read.clone();
            table.update(cx, |table, cx| {
                table.binding = session::Session::with_column_snapshot_for_tests(read, returned);
                table.load_columns(w, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let cell = table.read(cx).columns.text[&(missing_column, item)].clone();
            assert!(cell.read(cx).accepted.is_some());
            assert!(!cell.read(cx).failed);
            w.click(format!("text-cell-{missing_column}-{item}"), cx);
            w.render_frame(cx);
            assert_eq!(
                cell.read(cx).input.read(cx).value().as_str(),
                "Independent unsubmitted text"
            );
            assert_eq!(writes.get(), 0);
        })
        .unwrap();
    }
}
