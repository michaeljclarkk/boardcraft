//! One retained form designer and response flow for every presentation.
use super::*;
use boardcraft_mobile_edit_client::{
    BoardFormCondition, BoardFormDefinition as Definition, BoardFormQuestion as Question,
    BoardFormQuestionKind as QuestionKind, BoardFormResult, BoardFormUpload,
    FormAnswerInput as Answer, FormHeaderAlignment as Alignment,
    FormSubmitAgainMode as SubmitAgain, SaveVisualView, SubmitBoardForm, ViewPrincipal,
};
use gpui_kit::Hsla;
use gpui_kit::component::{
    calendar::{CalendarState as FormCalendarState, Date, Matcher},
    date_picker::{DatePicker, DatePickerEvent, DatePickerState},
};
use gpui_kit::component::{
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    input::{Textarea, TextareaState},
    tab::{Tab, TabBar},
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

mod editor;
mod response;
#[cfg(all(test, not(target_family = "wasm")))]
mod tests;

#[derive(Clone, Serialize, Deserialize)]
struct FormDraft {
    form: Definition,
    revision: i64,
}
#[derive(Clone, Serialize, Deserialize)]
struct ResponseDraft {
    id: Uuid,
    revision: i64,
    answers: BTreeMap<String, Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attempt: Option<Vec<Answer>>,
}
impl ResponseDraft {
    fn new(revision: i64) -> Self {
        Self {
            id: Uuid::new_v4(),
            revision,
            answers: BTreeMap::new(),
            attempt: None,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Edit,
    Design,
    Settings,
}
struct Editor {
    draft: FormDraft,
    dirty: bool,
    section: Section,
    selected: String,
    preview: bool,
    review: bool,
    answers: BTreeMap<String, Answer>,
    files: BTreeMap<Uuid, session::SelectedFile>,
}
struct Storage {
    key: Option<String>,
    stored: Option<String>,
    writing: bool,
}
struct NativeDateDraft {
    action: String,
    label: String,
    calendar: Entity<FormCalendarState>,
    return_focus: FocusHandle,
    year_scroll: gpui_kit::UniformListScrollHandle,
    _event: Subscription,
}
struct DesktopDate {
    input: Entity<InputState>,
    order: session::DateFieldOrder,
    today_year: u32,
    // Canonical component slots are year, month and day; the host determines their display order.
    parts: [Option<u32>; 3],
    accepted: Option<String>,
    selected: usize,
    typed: String,
    typed_at: Option<web_time::Instant>,
}
#[derive(Clone)]
struct Choice {
    id: String,
    title: SharedString,
}
impl SelectItem for Choice {
    type Value = String;
    fn title(&self) -> SharedString {
        self.title.clone()
    }
    fn value(&self) -> &String {
        &self.id
    }
}
pub(super) struct FormsState {
    actor: Option<Uuid>,
    editor: Option<Editor>,
    draft: Option<FormDraft>,
    response: ResponseDraft,
    dirty: bool,
    files: BTreeMap<Uuid, session::SelectedFile>,
    result: Option<BoardFormResult>,
    stores: [Storage; 2],
    restoring: bool,
    restored: bool,
    busy: bool,
    pending_submit: bool,
    error: Option<String>,
    editor_error: Option<String>,
    people: Vec<ViewPrincipal>,
    inputs: BTreeMap<String, Entity<InputState>>,
    input_events: Vec<Subscription>,
    textareas: BTreeMap<String, Entity<TextareaState>>,
    colors: BTreeMap<String, Entity<ColorPickerState>>,
    dates: BTreeMap<String, (Entity<DatePickerState>, Option<Arc<Mutex<Date>>>)>,
    desktop_dates: BTreeMap<String, DesktopDate>,
    native_date: Option<NativeDateDraft>,
    selects: BTreeMap<String, Entity<SelectState<Vec<Choice>>>>,
    select_events: Vec<Subscription>,
    outline_scroll: gpui_kit::ScrollHandle,
    request: Option<Task<()>>,
    share_copied: bool,
    invalid: Option<(String, String)>,
    anchors: BTreeMap<String, gpui_kit::ScrollAnchor>,
    question_focus: BTreeMap<String, FocusHandle>,
}
impl FormsState {
    pub(super) fn new(actor: Option<Uuid>, board: Uuid, view: Uuid, revision: i64) -> Self {
        Self {
            actor,
            editor: None,
            draft: None,
            response: ResponseDraft::new(revision),
            dirty: false,
            files: BTreeMap::new(),
            result: None,
            stores: [
                Storage {
                    key: actor.map(|a| format!("form-draft:{a}:{board}:{view}")),
                    stored: None,
                    writing: false,
                },
                Storage {
                    key: actor.map(|a| format!("form-response:{a}:{board}:{view}")),
                    stored: None,
                    writing: false,
                },
            ],
            restoring: false,
            restored: false,
            busy: false,
            pending_submit: false,
            error: None,
            editor_error: None,
            people: vec![],
            inputs: BTreeMap::new(),
            textareas: BTreeMap::new(),
            colors: BTreeMap::new(),
            dates: BTreeMap::new(),
            desktop_dates: BTreeMap::new(),
            native_date: None,
            input_events: vec![],
            selects: BTreeMap::new(),
            select_events: vec![],
            outline_scroll: Default::default(),
            request: None,
            share_copied: false,
            invalid: None,
            anchors: BTreeMap::new(),
            question_focus: BTreeMap::new(),
        }
    }
}
fn supports(column: &BoardColumn) -> bool {
    matches!(
        column.kind,
        ColumnKind::Text
            | ColumnKind::Status
            | ColumnKind::People
            | ColumnKind::Date
            | ColumnKind::Checkbox
            | ColumnKind::Number
            | ColumnKind::Dropdown
            | ColumnKind::Timeline
            | ColumnKind::Files
    ) && !column.is_imported_connection
        && !matches!(
            column.legacy_field.as_deref(),
            Some("recorded" | "enteredBy" | "name" | "approved")
        )
}
fn choices(columns: &[BoardColumn], id: &str) -> Vec<(String, String)> {
    let Some(c) = columns.iter().find(|c| c.id.to_string() == id) else {
        return vec![];
    };
    if c.kind == ColumnKind::Checkbox {
        return vec![
            ("true".into(), "Checked".into()),
            ("false".into(), "Unchecked".into()),
        ];
    }
    if matches!(c.kind, ColumnKind::Status | ColumnKind::Dropdown) {
        return c
            .labels
            .iter()
            .filter(|l| !l.archived)
            .map(|l| {
                (
                    l.id.clone(),
                    if l.name.is_empty() {
                        "Blank label".into()
                    } else {
                        l.name.clone()
                    },
                )
            })
            .collect();
    }
    vec![]
}
fn visible(form: &Definition, answers: &BTreeMap<String, Answer>) -> Vec<Question> {
    let mut seen = HashSet::new();
    form.questions
        .iter()
        .filter(|q| {
            if !q.visible {
                return false;
            }
            if let Some(c) = &q.show_when {
                if !seen.contains(&c.column_id) {
                    return false;
                }
                let Some(a) = answers.get(&c.column_id) else {
                    return false;
                };
                if !c.values.iter().any(|v| {
                    a.label_id.as_ref() == Some(v)
                        || a.label_ids.as_ref().is_some_and(|ids| ids.contains(v))
                        || a.checked.is_some_and(|b| b.to_string() == *v)
                }) {
                    return false;
                }
            }
            seen.insert(q.column_id.clone());
            true
        })
        .cloned()
        .collect()
}
fn button(id: impl Into<gpui_kit::ElementId>, text: impl Into<SharedString>) -> Button {
    let text = text.into();
    Button::new(id)
        .accessibility_label(text.clone())
        .ghost()
        .h_auto()
        .min_h(px(34.))
        .px(px(14.))
        .py(px(7.))
        .child(
            div()
                .text_size(px(14.))
                .line_height(gpui_kit::relative(1.2))
                .child(text),
        )
}
fn color(raw: &str, fallback: Hsla) -> Hsla {
    Hsla::parse_hex(raw).unwrap_or(fallback)
}
impl ViewScreen {
    fn accepted_form(&self) -> Option<&Definition> {
        self.view.settings.as_ref()?.form.as_ref()
    }
    fn form_writable(&self, cx: &App) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|o| o.read(cx).read.is_editable())
    }
    pub(super) fn restore_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.forms.restored || self.forms.restoring {
            return;
        }
        self.forms.restoring = true;
        let binding = self.binding.clone();
        let keys = [
            self.forms.stores[0].key.clone(),
            self.forms.stores[1].key.clone(),
        ];
        self.forms.request=Some(cx.spawn_in(w,async move|screen,cx|{
            let mut loaded=vec![];for key in keys {loaded.push(if let Some(key)=key{binding.read_label_draft(key).await}else{Ok(None)})}
            let _=screen.update_in(cx,|s,w,cx|{s.forms.restoring=false;s.forms.restored=true;s.forms.request=None;
                for (i,result) in loaded.into_iter().enumerate(){match result{
                    Ok(raw)=>{s.forms.stores[i].stored=raw.clone();if let Some(raw)=raw{if i==0{match serde_json::from_str::<FormDraft>(&raw){Ok(d)=>s.forms.draft=Some(d),Err(_)=>s.forms.editor_error=Some("The retained form draft could not be read.".into())}}else{match serde_json::from_str::<ResponseDraft>(&raw){Ok(d)=>{s.forms.response=d;s.forms.dirty=true},Err(_)=>s.forms.error=Some("The retained response could not be read.".into())}}}},
                    Err(_)=>s.forms.error=Some("Device storage is unavailable. Keep this form open until your response is submitted.".into())}}
                s.read_form(w,cx);cx.notify();});
        }));
        cx.notify();
    }
    pub(super) fn read_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let (binding, board, id) = (self.binding.clone(), self.board, self.view.id);
        let status_columns = self
            .columns
            .iter()
            .filter(|column| column.kind == ColumnKind::Status)
            .map(|column| column.id)
            .collect::<Vec<_>>();
        let actor = self.forms.actor;
        self.loading = true;
        self.request =
            Some(cx.spawn_in(w, async move |screen, cx| {
                let labels = futures::future::join_all(status_columns.into_iter().map(|column| {
                    let binding = &binding;
                    let executor = cx.background_executor();
                    async move {
                        (
                            column,
                            session::read_status_labels(binding, board, column, executor).await,
                        )
                    }
                }));
                let (views, people, labels) = futures::join!(
                    session::read_view_catalog(&binding, board, cx.background_executor()),
                    session::read_view_principals(&binding, board, &[], cx.background_executor()),
                    labels
                );
                let _ =
                    screen.update_in(cx, |s, w, cx| {
                        if s.generation != generation {
                            return;
                        }
                        s.loading = false;
                        s.request = None;
                        match views {
                            Ok(catalog) => {
                                if let Some(saved) = catalog.views.into_iter().find(|v| v.id == id)
                                {
                                    s.reconcile_form(saved, w, cx);
                                } else {
                                    s.error = Some("This form is no longer available.".into())
                                }
                            }
                            Err(_) => s.error = Some(
                                "Could not reload this form. Your settings and answers are kept."
                                    .into(),
                            ),
                        }
                        if let Ok(people) = people {
                            s.forms.people = people;
                        }
                        let mut changed = false;
                        for (id, result) in labels {
                            match result {
                                Ok(labels)
                                    if labels.column_id == id
                                        && actor.is_none_or(|actor| actor == labels.actor_id) =>
                                {
                                    if let Some(column) =
                                        s.columns.iter_mut().find(|column| column.id == id)
                                    {
                                        let options = labels
                                            .choices
                                            .into_iter()
                                            .enumerate()
                                            .map(|(position, label)| {
                                                boardcraft_mobile_edit_client::DropdownOption::new(
                                                    label.key,
                                                    label.label,
                                                    label.color,
                                                    position as i64,
                                                    label.state != 0,
                                                )
                                            })
                                            .collect::<Vec<_>>();
                                        if column.labels != options {
                                            column.labels = options;
                                            changed = true;
                                        }
                                    }
                                }
                                _ => s.error = Some(
                                    "Status labels could not be refreshed. Reload form to retry."
                                        .into(),
                                ),
                            }
                        }
                        if changed {
                            s.forms.selects.clear();
                            s.forms.select_events.clear();
                        }
                        cx.notify();
                    });
            }));
        cx.notify();
    }
    pub(super) fn reconcile_form(
        &mut self,
        saved: SavedView,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if saved.id != self.view.id
            || saved.kind != ViewKind::Form
            || saved.revision < self.view.revision
        {
            return;
        }
        let changed = saved != self.view;
        self.view = saved;
        self.error = None;
        let accepted = self.accepted_form().cloned();
        let mut reset_controls = false;
        if let Some(editor) = &mut self.forms.editor {
            if !editor.dirty {
                if let Some(form) = accepted {
                    editor.draft = FormDraft {
                        form,
                        revision: self.view.revision,
                    };
                    if changed {
                        reset_controls = true;
                    }
                }
            }
        }
        if reset_controls {
            self.clear_form_controls();
        }
        if !self.forms.dirty && self.forms.result.is_none() {
            self.forms.response.revision = self.view.revision;
        }
        cx.notify();
    }
    fn persist_form(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.forms.restoring || self.forms.stores[index].writing {
            return;
        }
        let wanted = if index == 0 {
            self.forms
                .draft
                .as_ref()
                .and_then(|d| serde_json::to_string(d).ok())
        } else if self.forms.dirty && self.forms.result.is_none() {
            serde_json::to_string(&self.forms.response).ok()
        } else {
            None
        };
        let Some(key) = self.forms.stores[index].key.clone() else {
            if index == 1 && self.forms.pending_submit {
                self.send_form_response(w, cx)
            }
            return;
        };
        if wanted == self.forms.stores[index].stored {
            if index == 1 && self.forms.pending_submit {
                self.send_form_response(w, cx)
            }
            return;
        }
        let expected = self.forms.stores[index].stored.clone();
        let binding = self.binding.clone();
        self.forms.stores[index].writing = true;
        let retained = cx.entity();
        cx.spawn_in(w,async move|_,cx|{let result=binding.update_label_draft(key,expected,wanted.clone()).await;
            let _=retained.update_in(cx,|s,w,cx|{s.forms.stores[index].writing=false;match result{Ok(true)=>{s.forms.stores[index].stored=wanted;s.persist_form(index,w,cx)},_=>{let text="Device storage is unavailable or this draft changed in another window. Keep this form open until saved.".to_owned();if index==0{s.forms.editor_error=Some(text)}else{s.forms.error=Some(text);if s.forms.pending_submit{s.send_form_response(w,cx)}}}}cx.notify();});
        }).detach();
    }
    fn clear_form_controls(&mut self) {
        self.forms.inputs.clear();
        self.forms.textareas.clear();
        self.forms.colors.clear();
        self.forms.dates.clear();
        self.forms.desktop_dates.clear();
        self.forms.native_date = None;
        self.forms.input_events.clear();
        self.forms.selects.clear();
        self.forms.select_events.clear();
    }
    pub(super) fn close_form_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if self.forms.editor.is_none() {
            return false;
        }
        if !self.forms.busy {
            self.forms.editor = None;
            self.clear_form_controls();
            cx.notify();
        }
        true
    }
    pub(super) fn render_form(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.forms.restoring {
            return div().p_6().child("Loading form…").into_any_element();
        }
        if self.accepted_form().is_none() {
            return div()
                .p_6()
                .child(div().text_xl().child("Form configuration is unavailable"))
                .child("Reload this view to recover its saved configuration.")
                .child(
                    button("form-reload", "Reload form")
                        .on_click(cx.listener(|s, _, w, cx| s.read_form(w, cx))),
                )
                .into_any_element();
        }
        let mut body = div()
            .id("board-form-view")
            .test_support()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .text_size(px(14.))
            .line_height(gpui_kit::relative(1.2));
        if let Some(error) = self.error.clone() {
            body = body.child(
                div()
                    .p_3()
                    .text_color(cx.theme().danger)
                    .child(error)
                    .child(
                        button("form-retry", "Reload form")
                            .on_click(cx.listener(|s, _, w, cx| s.read_form(w, cx))),
                    ),
            )
        }
        if self.forms.editor.is_some() {
            body = body.child(self.render_form_editor(w, cx));
        } else {
            let owner = self.owner.clone();
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(56.))
                    .px(px(if w.viewport_size().width <= px(600.) {
                        14.
                    } else {
                        24.
                    }))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        button("form-results", "Results")
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded(px(4.))
                            .on_click(move |_, w, cx| {
                                let _ = owner.update(cx, |table, cx| {
                                    table.open_main_table_destination(w, cx)
                                });
                            }),
                    )
                    .when(self.form_writable(cx), |row| {
                        row.child(
                            button("form-edit", "Edit form")
                                .border_1()
                                .border_color(cx.theme().border)
                                .rounded(px(4.))
                                .on_click(cx.listener(|s, _, w, cx| s.open_form_editor(w, cx))),
                        )
                    })
                    .child(
                        div().ml_auto().child(
                            button("form-share", "Share")
                                .accessibility_label("Share form")
                                .border_1()
                                .border_color(cx.theme().border)
                                .rounded(px(4.))
                                .on_click(cx.listener(|s, _, w, cx| s.share_form(w, cx))),
                        ),
                    ),
            );
            body = body.child(self.render_form_response(w, cx));
        }
        body.children(self.render_form_date_picker(cx))
            .into_any_element()
    }
    fn share_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.forms.share_copied = false;
        let link = self.binding.view_link(self.board, Some(self.view.id));
        let input = cx.new(|cx| InputState::new(w, cx).default_value(link.clone()));
        let owner = cx.weak_entity();
        let resource = self
            .accepted_form()
            .map_or(self.view.name.clone(), |f| f.title.clone());
        w.open_dialog(cx, move |dialog, _, cx| {
            let Some(screen) = owner.upgrade() else {
                return dialog;
            };
            let copied = screen.read(cx).forms.share_copied;
            let copy = owner.clone();
            let binding = screen.read(cx).binding.clone();
            let copy_link = link.clone();
            dialog.title("Share form").child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().font_semibold().child(resource.clone()))
                    .child("Recipients need access to this resource in the reference app to open the link.")
                    .child(
                        div().child("Form").child(
                            Input::new(&input)
                                .id("form-share-url")
                                .aria_label("Form URL")
                                .readonly(true)
                                .w_full(),
                        ),
                    )
                    .child(
                        button(
                            "form-copy-link",
                            if copied { "Copied" } else { "Copy form link" },
                        )
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                copy_link.clone(),
                            ));
                            let _ = copy.update(cx, |s, cx| {
                                s.forms.share_copied = true;
                                cx.notify();
                            });
                        }),
                    )
                    .child(
                        Link::new("form-open-link")
                            .child("Open in new tab")
                            .href(link.clone())
                            .accessibility_label("Open in new tab")
                            .open_with(move |url, _, _, cx| {
                                binding.open_external_url(
                                    url,
                                    session::ExternalUrlTarget::NewWindow,
                                    cx,
                                )
                            }),
                    ),
            )
        });
    }
}
