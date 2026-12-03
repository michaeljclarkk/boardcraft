use super::*;
use boardcraft_mobile_edit_client::{
    ExtractionAvailability, ExtractionError, ExtractionMode, ExtractionRequest, ExtractionResult,
    ExtractionSettings, SaveExtractedValue,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    input::{Textarea, TextareaState},
    searchable_list::SearchableListItem,
    select::SelectEvent,
};
use serde::{Deserialize, Serialize};

const MODES: [(ExtractionMode, &str); 7] = [
    (ExtractionMode::NamedField, "Named field (Label: value)"),
    (ExtractionMode::Email, "Email addresses"),
    (ExtractionMode::Phone, "Phone numbers"),
    (ExtractionMode::Url, "Web links"),
    (ExtractionMode::Number, "Numbers"),
    (ExtractionMode::Date, "Dates (YYYY-MM-DD)"),
    (ExtractionMode::Ai, "AI instructions"),
];
const MAX_INSTRUCTIONS: usize = 2_000;
pub(crate) const MAX_TEXT: usize = 100_000;

fn instruction_placeholder(ai: bool) -> &'static str {
    if ai {
        "Extract the invoice number and total. Leave absent values empty."
    } else {
        "Invoice number"
    }
}

fn limit_value(
    input: &mut TextareaState,
    limit: usize,
    w: &mut Window,
    cx: &mut Context<TextareaState>,
) -> String {
    let value = input.value();
    let mut remaining = limit;
    for (index, character) in value.char_indices() {
        let Some(next) = remaining.checked_sub(character.len_utf16()) else {
            let range = input.selected_range();
            input.set_value(&value[..index], w, cx);
            input.set_selected_range(range.start.min(index)..range.end.min(index), cx);
            return value[..index].into();
        };
        remaining = next;
    }
    value.to_string()
}

#[derive(Clone)]
struct Source {
    id: Uuid,
    title: SharedString,
}

impl SearchableListItem for Source {
    type Value = Uuid;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Uuid {
        &self.id
    }
}

pub(super) struct SettingsDraft {
    source: Entity<SelectState<Vec<Source>>>,
    mode: Entity<SelectState<Vec<&'static str>>>,
    instructions: Entity<TextareaState>,
    availability: Option<Result<ExtractionAvailability, EditError>>,
    _request: Task<()>,
    _mode: Subscription,
    _instructions: Subscription,
}

impl SettingsDraft {
    pub(super) fn new(
        accepted: Option<&ExtractionSettings>,
        snapshot: &ColumnTable,
        column: Uuid,
        binding: session::Session,
        w: &mut Window,
        cx: &mut Context<ColumnEditor>,
    ) -> Self {
        let mut sources = vec![Source {
            id: Uuid::nil(),
            title: "Item".into(),
        }];
        sources.extend(
            snapshot
                .columns
                .iter()
                .filter(|source| {
                    source.id != column
                        && matches!(
                            source.kind,
                            ColumnKind::Text | ColumnKind::Doc | ColumnKind::Files
                        )
                })
                .map(|source| Source {
                    id: source.id,
                    title: source.title.clone().into(),
                }),
        );
        let selected_source = accepted.and_then(|settings| {
            sources
                .iter()
                .position(|source| source.id == settings.source_column_id)
        });
        let source =
            cx.new(|cx| SelectState::new(sources, selected_source.map(IndexPath::new), w, cx));
        let selected_mode = accepted
            .and_then(|settings| MODES.iter().position(|(mode, _)| *mode == settings.mode))
            .unwrap_or(0);
        let mode = cx.new(|cx| {
            SelectState::new(
                MODES.iter().map(|(_, title)| *title).collect(),
                Some(IndexPath::new(selected_mode)),
                w,
                cx,
            )
        });
        let instructions = cx.new(|cx| {
            let mut input =
                TextareaState::new(w, cx)
                    .auto_grow(3, 3)
                    .placeholder(instruction_placeholder(
                        MODES[selected_mode].0 == ExtractionMode::Ai,
                    ));
            if let Some(settings) = accepted {
                input.set_value(&settings.instructions, w, cx);
            }
            input
        });
        let mode_change = cx.subscribe_in(&mode, w, |editor, _, event, w, cx| {
            if let SelectEvent::Confirm(Some(label)) = event
                && let Some(draft) = &editor.extraction
            {
                draft.instructions.update(cx, |input, cx| {
                    input.set_placeholder(instruction_placeholder(*label == MODES[6].1), w, cx);
                });
                cx.notify();
            }
        });
        let limit = cx.subscribe_in(&instructions, w, |_, instructions, event, w, cx| {
            if matches!(event, InputEvent::Change) {
                instructions.update(cx, |input, cx| {
                    limit_value(input, MAX_INSTRUCTIONS, w, cx);
                });
            }
        });
        let request = cx.spawn_in(w, async move |editor, cx| {
            let result = binding.extraction_availability().await;
            let _ = editor.update(cx, |editor, cx| {
                if let Some(draft) = &mut editor.extraction {
                    draft.availability = Some(result);
                    cx.notify();
                }
            });
        });
        Self {
            source,
            mode,
            instructions,
            availability: None,
            _request: request,
            _mode: mode_change,
            _instructions: limit,
        }
    }

    fn mode(&self, cx: &App) -> ExtractionMode {
        let selected = self.mode.read(cx).selected_value().copied();
        MODES
            .iter()
            .find(|(_, label)| Some(*label) == selected)
            .map_or(ExtractionMode::NamedField, |(mode, _)| *mode)
    }

    pub(super) fn settings(&self, cx: &App) -> Result<ExtractionSettings, &'static str> {
        let Some(&source_column_id) = self.source.read(cx).selected_value() else {
            return Err("Choose an extraction source and mode.");
        };
        let mode = self.mode(cx);
        let instructions = self.instructions.read(cx).value().to_string();
        if instructions.encode_utf16().count() > MAX_INSTRUCTIONS {
            return Err(
                "Choose another source column and extraction instructions up to 2,000 characters.",
            );
        }
        if matches!(mode, ExtractionMode::NamedField | ExtractionMode::Ai)
            && instructions.trim().is_empty()
        {
            return Err("Enter the field name or AI extraction instructions.");
        }
        Ok(ExtractionSettings {
            source_column_id,
            mode,
            instructions,
        })
    }

    pub(super) fn render(&self, busy: bool, touch: bool, cx: &App) -> impl IntoElement {
        let mode = self.mode(cx);
        let ai = mode == ExtractionMode::Ai;
        let availability = if ai {
            match &self.availability {
                Some(Ok(value)) if value.ai_configured => {
                    "AI is configured. Running a cell sends only its selected source to the AI service. Review the suggested value before saving."
                }
                Some(Ok(value)) => value.message.as_str(),
                Some(Err(_)) => "",
                None => "Checking AI configuration…",
            }
        } else {
            "Runs locally on text, documents and text files. Up to 50 distinct matches are returned for review. AI instructions support PDF and image files when configured."
        };
        div().id("column-extraction").role(Role::Group).aria_label("Extract info")
            .flex().flex_col().gap_2().p_3().border_1().border_color(cx.theme().border).rounded_sm()
            .child(div().font_semibold().child("Extract info"))
            .child("Source column")
            .child(Select::new(&self.source).id("column-extraction-source").w_full()
                .accessibility_label("Source column").placeholder("Choose a source").disabled(busy)
                .when(touch, |select| select.large()))
            .child("Extract")
            .child(Select::new(&self.mode).id("column-extraction-mode").w_full()
                .accessibility_label("Extract").disabled(busy).when(touch, |select| select.large()))
            .when(matches!(mode, ExtractionMode::NamedField | ExtractionMode::Ai), |body| {
                let label = if ai { "Extraction instructions" } else { "Field name" };
                body.child(label).child(Textarea::new(&self.instructions)
                    .accessibility_id("column-extraction-instructions").aria_label(label).w_full().disabled(busy))
            })
            .when(!availability.is_empty(), |body| body.child(div().text_sm().text_color(cx.theme().muted_foreground).child(availability.to_owned())))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Run extraction from a cell, review the result, then save it. Existing results stay unchanged when the source changes."))
            .when_some(self.availability.as_ref().and_then(|result| result.as_ref().err()), |body, error| {
                body.child(div().id("column-extraction-availability-error")
                    .role(Role::Alert).text_sm().text_color(cx.theme().danger).child(crate::home::reason(error)))
            })
    }
}

type Slot = (Uuid, Uuid);

#[derive(Default)]
pub(super) struct Editors {
    active: Option<Slot>,
    drafts: HashMap<Slot, Entity<ReviewEditor>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ReviewDraft {
    text: String,
    item_revision: i64,
    column_revision: i64,
    found: Option<bool>,
    source_name: Option<String>,
}

impl From<ExtractionResult> for ReviewDraft {
    fn from(result: ExtractionResult) -> Self {
        Self {
            text: result.text,
            item_revision: result.item_revision,
            column_revision: result.column_revision,
            found: Some(result.found),
            source_name: Some(result.source_name),
        }
    }
}

struct ReviewEditor {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    slot: Slot,
    key: String,
    input: Entity<TextareaState>,
    draft: ReviewDraft,
    pending: Option<Task<()>>,
    saved: Option<TypedCell>,
    loading: bool,
    busy: bool,
    storing: bool,
    storage_error: bool,
    stored: Option<String>,
    wanted: Option<String>,
    error: Option<String>,
    configured: bool,
    ai: bool,
    _input: Subscription,
}

pub(super) fn cell(
    table: &Table,
    column: &BoardColumn,
    item: Uuid,
    name: &str,
    cx: &mut Context<Table>,
) -> AnyElement {
    let value = table.accepted_value(column.id, item);
    let accepted = value
        .and_then(|value| value.value.content())
        .filter(|text| !text.is_empty());
    let slot = (column.id, item);
    let tooltip = accepted.unwrap_or("Extract info").to_owned();
    Button::new(key(format!("extraction-cell-{}-{item}", column.id)))
        .ghost()
        .rounded_none()
        .w_full()
        .h_full()
        .min_w_0()
        .justify_start()
        .px_2()
        .accessibility_label(format!("Extract info for {} on {name}", column.title))
        .when(accepted.is_none(), |button| button.icon(IconName::Sparkles))
        .child(
            div()
                .w_full()
                .truncate()
                .child(accepted.unwrap_or("Extract").to_owned()),
        )
        .disabled(!table.read.is_editable() || table.busy() || value.is_none())
        .tooltip(tooltip)
        .on_click(cx.listener(move |table, _, w, cx| table.open_extraction(slot, w, cx)))
        .into_any_element()
}

impl Table {
    pub(in crate::groups) fn extraction_open(&self) -> bool {
        self.columns.extraction.active.is_some()
    }

    fn open_extraction(&mut self, slot: Slot, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.read.is_editable() {
            return;
        }
        let Some(columns) = &self.columns.accepted else {
            return;
        };
        let Some(column) = columns
            .columns
            .iter()
            .find(|column| column.id == slot.0 && column.kind == ColumnKind::ExtractInfo)
        else {
            return;
        };
        let Some(accepted) = self.accepted_value(slot.0, slot.1) else {
            return;
        };
        let actor = columns.actor_id;
        let configured = column.extraction.is_some();
        let ai = column
            .extraction
            .as_ref()
            .is_some_and(|settings| settings.mode == ExtractionMode::Ai);
        let title = format!("Extract info · {}", column.title);
        let initial = ReviewDraft {
            text: accepted.value.content().unwrap_or_default().to_owned(),
            item_revision: accepted.revision,
            column_revision: column.revision,
            found: None,
            source_name: None,
        };
        let owner = cx.weak_entity();
        let editor = self
            .columns
            .extraction
            .drafts
            .entry(slot)
            .or_insert_with(|| {
                cx.new(|cx| {
                    let input = cx.new(|cx| TextareaState::new(w, cx).auto_grow(7, 7));
                    let events = cx.subscribe_in(
                        &input,
                        w,
                        |editor: &mut ReviewEditor, input, event, w, cx| {
                            if !editor.loading
                                && !editor.busy
                                && matches!(event, InputEvent::Change)
                            {
                                editor.draft.text = input
                                    .update(cx, |input, cx| limit_value(input, MAX_TEXT, w, cx));
                                editor.retain(w, cx);
                            }
                        },
                    );
                    let mut editor = ReviewEditor {
                        owner: owner.clone(),
                        binding: self.binding.clone(),
                        board: self.board,
                        slot,
                        key: format!("extraction:{actor}:{}:{}:{}", self.board, slot.1, slot.0),
                        input,
                        draft: initial,
                        pending: None,
                        saved: None,
                        loading: true,
                        busy: false,
                        storing: false,
                        storage_error: false,
                        stored: None,
                        wanted: None,
                        error: None,
                        configured,
                        ai,
                        _input: events,
                    };
                    editor.restore(w, cx);
                    editor
                })
            })
            .clone();
        editor.update(cx, |editor, cx| {
            editor.configured = configured;
            editor.ai = ai;
            editor.error = None;
            cx.notify();
        });
        self.columns.extraction.active = Some(slot);
        let initial_focus = std::cell::Cell::new(true);
        w.open_dialog(cx, move |dialog, w, cx| {
            let owner = owner.clone();
            let blocked = editor.read(cx).busy;
            if initial_focus.replace(false) {
                let editor = editor.downgrade();
                w.defer(cx, move |w, cx| {
                    let _ = editor.update(cx, |editor, cx| {
                        if let Some(owner) = editor.owner.upgrade()
                            && owner.read(cx).columns.extraction.active == Some(editor.slot)
                        {
                            editor.input.update(cx, |input, cx| input.focus(w, cx));
                        }
                    });
                });
            }
            dialog
                .title(title.clone())
                .centered()
                .width(w.rem_size() * 35.)
                .keyboard(!blocked)
                .overlay_closable(!blocked)
                .close_button(!blocked)
                .child(editor.clone())
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |table, cx| {
                        table.columns.extraction.active = None;
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }

    pub(crate) fn dismiss_extraction(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(slot) = self.columns.extraction.active else {
            return false;
        };
        if !self
            .columns
            .extraction
            .drafts
            .get(&slot)
            .is_some_and(|editor| editor.read(cx).busy)
        {
            self.columns.extraction.active = None;
            w.close_dialog(cx);
            cx.notify();
        }
        true
    }
}

impl ReviewEditor {
    fn restore(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (binding, key) = (self.binding.clone(), self.key.clone());
        self.pending = Some(cx.spawn_in(w, async move |editor, cx| {
            let result = binding.read_cell_draft(key).await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                match result {
                    Ok(raw) => {
                        if let Some(draft) = raw
                            .as_deref()
                            .and_then(|raw| serde_json::from_str::<ReviewDraft>(raw).ok())
                            && draft.item_revision > 0
                            && draft.column_revision > 0
                        {
                            editor.draft = draft;
                        }
                        editor.stored = raw;
                    }
                    Err(()) => editor.storage_error = true,
                }
                editor
                    .input
                    .update(cx, |input, cx| input.set_value(&editor.draft.text, w, cx));
                editor.loading = false;
                editor.retain(w, cx);
            });
        }));
    }

    fn retain(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.wanted = serde_json::to_string(&self.draft).ok();
        self.flush(w, cx);
        cx.notify();
    }

    fn flush(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.storing || self.storage_error || self.wanted == self.stored {
            return;
        }
        self.storing = true;
        let (binding, key, expected, wanted) = (
            self.binding.clone(),
            self.key.clone(),
            self.stored.clone(),
            self.wanted.clone(),
        );
        let keep = cx.entity();
        cx.spawn_in(w, async move |editor, cx| {
            let result = binding
                .update_cell_draft(key, expected, wanted.clone())
                .await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                editor.storing = false;
                if result == Ok(true) {
                    editor.stored = wanted;
                    editor.flush(w, cx);
                } else {
                    editor.storage_error = true;
                }
                editor.finish_save(w, cx);
                cx.notify();
            });
            drop(keep);
        })
        .detach();
    }

    fn run(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.loading || !self.configured {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let table = owner.read(cx);
        let (column, item) = self.slot;
        let Some(cell) = table.accepted_value(column, item) else {
            return;
        };
        let Some(definition) = table
            .column_definitions()
            .iter()
            .find(|entry| entry.id == column)
        else {
            return;
        };
        let input = ExtractionRequest {
            expected_revision: cell.revision,
            expected_column_revision: definition.revision,
        };
        let (binding, board) = (self.binding.clone(), self.board);
        self.busy = true;
        self.error = None;
        self.pending = Some(cx.spawn_in(w, async move |editor, cx| {
            let result = binding
                .run_column_extraction(board, item, column, input)
                .await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                editor.busy = false;
                match result {
                    Ok(result) => {
                        editor.draft = result.into();
                        editor
                            .input
                            .update(cx, |input, cx| input.set_value(&editor.draft.text, w, cx));
                        editor.retain(w, cx);
                    }
                    Err(error) => editor.reject(error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        let text = self.input.read(cx).value().to_string();
        if text.encode_utf16().count() > MAX_TEXT {
            self.error = Some("Text cells support up to 100,000 characters.".into());
            cx.notify();
            return;
        }
        let input = SaveExtractedValue {
            text,
            expected_revision: self.draft.item_revision,
            expected_column_revision: self.draft.column_revision,
        };
        let (binding, board, (column, item)) = (self.binding.clone(), self.board, self.slot);
        self.busy = true;
        self.error = None;
        self.pending = Some(cx.spawn_in(w, async move |editor, cx| {
            let result = binding
                .save_extracted_value(board, item, column, input)
                .await;
            let _ = editor.update_in(cx, |editor, w, cx| {
                match result {
                    Ok(saved) => {
                        editor.saved = Some(saved);
                        editor.wanted = None;
                        editor.flush(w, cx);
                        editor.finish_save(w, cx);
                    }
                    Err(error) => {
                        editor.busy = false;
                        editor.reject(error, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn finish_save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.storing {
            return;
        }
        let Some(saved) = self.saved.take() else {
            return;
        };
        let slot = self.slot;
        let current = cx.entity();
        let _ = self.owner.update(cx, |table, cx| {
            if table.columns.extraction.drafts.get(&slot) != Some(&current) {
                return;
            }
            table.columns.extraction.drafts.remove(&slot);
            table.accept_cell_save(saved, w, cx);
            if table.columns.extraction.active == Some(slot) {
                table.columns.extraction.active = None;
                w.close_dialog(cx);
            }
            cx.notify();
        });
    }

    fn reject(&mut self, error: ExtractionError, cx: &mut Context<Self>) {
        self.error = Some(match error {
            ExtractionError::Rejected(message) | ExtractionError::Conflict(message) => message,
            ExtractionError::Edit(error) => {
                if matches!(
                    error,
                    EditError::PermissionDenied | EditError::SessionRejected
                ) {
                    let _ = self.owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
                }
                crate::home::reason(&error).into()
            }
        });
    }
}

impl Render for ReviewEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.loading || self.busy;
        let owner = self.owner.clone();
        let error = self.error.clone().or_else(|| {
            self.storage_error.then(|| {
            "Browser storage is unavailable. Keep this window open until the value is saved.".into()
        })
        });
        div().id("extraction-review").test_support().flex().flex_col().gap_3().min_w_0()
            .when_some(error, |body, error| body.child(div()
                .id("extraction-error").test_support().role(Role::Alert).aria_label(error.clone())
                .text_color(cx.theme().danger).child(error)))
            .child(if self.ai {
                "Running sends this item's selected source to the configured AI service. Review its suggestion before saving."
            } else {
                "Extract matching values from this item's configured source. You can edit the result before saving."
            })
            .child(Button::new("extraction-run").label(if self.busy { "Working…" } else { "Run extraction" })
                .self_start().disabled(disabled || !self.configured)
                .on_click(cx.listener(|editor, _, w, cx| editor.run(w, cx))))
            .when(self.draft.found == Some(false), |body| {
                let message = "No matching information found. The existing cell has not changed.";
                body.child(div().id("extraction-no-match").test_support().role(Role::Status)
                    .aria_label(message).child(message))
            })
            .when_some(self.draft.source_name.as_deref(), |body, source| {
                let source = format!("Source: {source}");
                body.child(div().id("extraction-source").test_support().aria_label(source.clone())
                    .text_color(cx.theme().muted_foreground).child(source))
            })
            .child("Extracted value")
            .child(Textarea::new(&self.input).accessibility_id("extraction-value").aria_label("Extracted value").w_full().disabled(disabled))
            .child(div().flex().justify_end().gap_2()
                .child(Button::new("extraction-cancel").label("Cancel").disabled(self.busy)
                    .on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |table, cx| table.dismiss_extraction(w, cx));
                    }))
                .child(Button::new("extraction-save").label("Save value").primary().disabled(disabled)
                    .on_click(cx.listener(|editor, _, w, cx| editor.save(w, cx)))))
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, test::TestWindowExt};

    fn snapshots() -> (ColumnTable, ExtractionSettings, TypedCell) {
        let mut read = super::super::tests::snapshot(160);
        let settings = ExtractionSettings {
            source_column_id: read.columns[1].id,
            mode: ExtractionMode::Number,
            instructions: String::new(),
        };
        let column = Uuid::from_u128(502);
        let item = Uuid::from_u128(59);
        let mut definition = read.columns[1].clone();
        definition.id = column;
        definition.title = "Extract info".into();
        definition.kind = ColumnKind::ExtractInfo;
        definition.position = 2;
        definition.extraction = Some(settings.clone());
        read.columns.push(definition);
        read.cells.push(TypedCell {
            column_id: column,
            item_id: item,
            revision: 1,
            value: CellValue::ExtractInfo(Some("Earlier value".into())),
        });
        let saved = TypedCell {
            column_id: column,
            item_id: item,
            revision: 2,
            value: CellValue::ExtractInfo(Some("42 responses".into())),
        };
        (read, settings, saved)
    }

    fn configured_binding(
        read: &ColumnTable,
        settings: ExtractionSettings,
        saved: TypedCell,
        runs: Vec<Result<ExtractionResult, ExtractionError>>,
    ) -> session::Session {
        session::Session::with_extraction_for_tests(
            Uuid::from_u128(201),
            settings,
            read.clone(),
            runs,
            SaveExtractedValue {
                expected_revision: 1,
                expected_column_revision: 1,
                text: "42 responses".into(),
            },
            saved,
        )
    }

    #[gpui_kit::test]
    fn extraction_review_retains_no_match_and_edits_then_saves_the_accepted_value(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = super::super::tests::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (read, settings, saved) = snapshots();
        let slot = (saved.column_id, saved.item_id);
        let button = format!("extraction-cell-{}-{}", slot.0, slot.1);
        let input = |cx: &App| {
            (
                "input",
                table.read(cx).columns.extraction.drafts[&slot]
                    .read(cx)
                    .input
                    .entity_id(),
            )
        };
        let run = |text: &str| {
            Ok(ExtractionResult {
                text: text.into(),
                item_revision: 1,
                column_revision: 1,
                found: !text.is_empty(),
                source_name: "Notes".into(),
            })
        };
        let binding = configured_binding(
            &read,
            settings,
            saved,
            vec![
                Err(ExtractionError::Rejected(
                    "The source could not be read.".into(),
                )),
                run(""),
                run("42"),
            ],
        );
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.binding = binding;
                table.accept_columns(read, w, cx);
            });
            w.click(button.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(input(cx)).value(), Some("Earlier value"));
            w.click("extraction-run", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(
                w.find("extraction-error").label(),
                Some("The source could not be read.")
            );
            assert_eq!(w.find(input(cx)).value(), Some("Earlier value"));
            w.click("extraction-run", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(
                w.find("extraction-no-match").label(),
                Some("No matching information found. The existing cell has not changed.")
            );
            assert_eq!(
                table
                    .read(cx)
                    .accepted_value(slot.0, slot.1)
                    .unwrap()
                    .value
                    .content(),
                Some("Earlier value")
            );
            w.click("extraction-run", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(input(cx)).value(), Some("42"));
            assert_eq!(w.find("extraction-source").label(), Some("Source: Notes"));
            w.click("extraction-cancel", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, _| table.columns.extraction.drafts.clear());
            w.click(button.clone(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            assert_eq!(w.find(input(cx)).value(), Some("42"));
            assert_eq!(w.find("extraction-source").label(), Some("Source: Notes"));
            w.click(input(cx), cx);
            w.press("secondary-a", cx);
            w.input("42 responses", cx);
            w.click("extraction-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("extraction-review").is_none());
            assert_eq!(
                table
                    .read(cx)
                    .accepted_value(slot.0, slot.1)
                    .unwrap()
                    .value
                    .content(),
                Some("42 responses")
            );
            w.click(button, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert_eq!(w.find(input(cx)).value(), Some("42 responses"));
            assert!(w.try_find("extraction-source").is_none());
        })
        .unwrap();
    }
}
