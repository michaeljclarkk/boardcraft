use super::*;
use gpui_kit::base::TestTextExt;

impl ViewScreen {
    pub(super) fn response_disabled(&self, cx: &App) -> bool {
        self.forms.busy
            || self.forms.response.attempt.is_some()
            || !self.form_writable(cx)
            || self.accepted_form().is_none_or(|f| !f.accept_responses)
    }
    pub(super) fn form_answer(
        &mut self,
        preview: bool,
        answer: Answer,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if preview {
            if let Some(e) = &mut self.forms.editor {
                e.answers.insert(answer.column_id.clone(), answer);
            }
        } else {
            if self.response_disabled(cx) {
                return;
            }
            self.forms
                .response
                .answers
                .insert(answer.column_id.clone(), answer.clone());
            self.forms.response.attempt = None;
            if self
                .forms
                .invalid
                .as_ref()
                .is_some_and(|(id, _)| id == &answer.column_id)
            {
                self.forms.invalid = None;
            }
            self.forms.dirty = true;
            self.persist_form(1, w, cx);
        }
        cx.notify();
    }
    pub(super) fn form_answer_value(
        &mut self,
        action: &str,
        value: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parts = action.split('|').collect::<Vec<_>>();
        let ["a", context, id, field] = parts.as_slice() else {
            return;
        };
        let preview = *context == "1";
        let mut answer = if matches!(*field, "start" | "end") {
            self.form_answers(preview)
                .get(*id)
                .cloned()
                .unwrap_or_else(|| Answer::new((*id).into()))
        } else {
            Answer::new((*id).into())
        };
        let nonempty = (!value.is_empty()).then_some(value);
        match *field {
            "text" => answer.text = nonempty,
            "number" => answer.number_text = nonempty,
            "date" => answer.date = nonempty,
            "start" => answer.timeline_start = nonempty,
            "end" => answer.timeline_end = nonempty,
            "status" => answer.label_id = nonempty,
            _ => return,
        };
        self.form_answer(preview, answer, w, cx);
    }
    pub(super) fn form_answers(&self, preview: bool) -> &BTreeMap<String, Answer> {
        if preview {
            &self.forms.editor.as_ref().unwrap().answers
        } else {
            &self.forms.response.answers
        }
    }
    pub(super) fn form_files(&self, preview: bool) -> &BTreeMap<Uuid, session::SelectedFile> {
        if preview {
            &self.forms.editor.as_ref().unwrap().files
        } else {
            &self.forms.files
        }
    }
    pub(super) fn pick_form_files(
        &mut self,
        preview: bool,
        id: String,
        signature: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !preview && self.response_disabled(cx) {
            return;
        }
        if let Some(focus) = self.forms.question_focus.get(&id) {
            focus.focus(w, cx);
        }
        let picked = if signature {
            self.binding.pick_signature_file(cx)
        } else {
            self.binding.pick_column_files(cx)
        };
        cx.spawn_in(w, async move |s, cx| {
            let result = picked.await;
            let _ = s.update_in(cx, |s, w, cx| match result {
                Ok(Some(mut selected)) => {
                    if signature {
                        selected.truncate(1);
                    }
                    s.replace_form_files(preview, id, selected, w, cx);
                }
                Ok(None) => {}
                Err(error) => {
                    s.forms.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn replace_form_files(
        &mut self,
        preview: bool,
        id: String,
        selected: Vec<session::SelectedFile>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !preview && self.response_disabled(cx) {
            return;
        }
        let previous = self
            .form_answers(preview)
            .get(&id)
            .and_then(|a| a.attachment_ids.clone())
            .unwrap_or_default();
        let files = if preview {
            &mut self.forms.editor.as_mut().unwrap().files
        } else {
            &mut self.forms.files
        };
        for id in previous {
            files.remove(&id);
        }
        let mut ids = vec![];
        for file in selected {
            let id = Uuid::new_v4();
            files.insert(id, file);
            ids.push(id);
        }
        let mut answer = Answer::new(id);
        answer.attachment_ids = Some(ids);
        self.form_answer(preview, answer, w, cx);
    }
    pub(super) fn reset_form_response(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.forms.busy {
            return;
        }
        self.forms.response = ResponseDraft::new(self.view.revision);
        self.forms.result = None;
        self.forms.dirty = false;
        self.forms.error = None;
        self.forms.invalid = None;
        self.forms.files.clear();
        self.clear_form_controls();
        self.persist_form(1, w, cx);
        cx.notify();
    }
    pub(super) fn validate_form_response(&self, form: &Definition) -> Option<(String, String)> {
        for q in visible(form, &self.forms.response.answers) {
            let answer = self
                .forms
                .response
                .answers
                .get(&q.column_id)
                .cloned()
                .unwrap_or_else(|| Answer::new(q.column_id.clone()));
            let kind = if q.column_id == "$name" {
                Some(ColumnKind::Text)
            } else {
                self.columns
                    .iter()
                    .find(|c| c.id.to_string() == q.column_id)
                    .map(|c| c.kind)
            };
            let empty = if q.kind != QuestionKind::Column {
                !answer
                    .attachment_ids
                    .as_ref()
                    .is_some_and(|ids| ids.iter().any(|id| self.forms.files.contains_key(id)))
            } else {
                match kind {
                    Some(ColumnKind::Text) => answer.text.as_ref().is_none_or(|s| s.is_empty()),
                    Some(ColumnKind::Number) => {
                        answer.number_text.as_ref().is_none_or(|s| s.is_empty())
                    }
                    Some(ColumnKind::Status) => {
                        answer.label_id.as_ref().is_none_or(|s| s.is_empty())
                    }
                    Some(ColumnKind::People) => answer.people.as_ref().is_none_or(|v| v.is_empty()),
                    Some(ColumnKind::Dropdown) => {
                        answer.label_ids.as_ref().is_none_or(|v| v.is_empty())
                    }
                    Some(ColumnKind::Checkbox) => answer.checked != Some(true),
                    Some(ColumnKind::Date) => answer.date.is_none(),
                    Some(ColumnKind::Timeline) => {
                        answer.timeline_start.is_none() || answer.timeline_end.is_none()
                    }
                    _ => false,
                }
            };
            if q.required && empty {
                return Some((q.column_id, "Please fill in this field.".into()));
            }
            if kind == Some(ColumnKind::Date)
                && answer
                    .date
                    .as_ref()
                    .is_some_and(|d| crate::groups::text_cell::week_parts(d).is_none())
            {
                return Some((q.column_id, "Enter a valid date.".into()));
            }
            if kind == Some(ColumnKind::Timeline)
                && let (Some(start), Some(end)) = (&answer.timeline_start, &answer.timeline_end)
                && end < start
            {
                return Some((
                    q.column_id,
                    "End date must be on or after the start date.".into(),
                ));
            }
        }
        None
    }
    pub(super) fn submit_form_response(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.forms.busy || !self.form_writable(cx) {
            return;
        }
        let Some(form) = self.accepted_form().cloned() else {
            return;
        };
        if self.forms.response.attempt.is_none() {
            if !form.accept_responses
                || self.forms.response.revision != self.view.revision
                || !self.view.issues.is_empty()
            {
                return;
            }
            if let Some((id, error)) = self.validate_form_response(&form) {
                self.forms.invalid = Some((id.clone(), error));
                if let Some(anchor) = self.forms.anchors.get(&id) {
                    anchor.scroll_to(w, cx);
                }
                self.focus_form_question(&id, w, cx);
                cx.notify();
                return;
            }
            self.forms.response.attempt = Some(
                visible(&form, &self.forms.response.answers)
                    .iter()
                    .filter_map(|q| self.forms.response.answers.get(&q.column_id).cloned())
                    .collect(),
            );
        }
        self.forms.busy = true;
        self.forms.error = None;
        self.forms.dirty = true;
        self.forms.pending_submit = true;
        self.persist_form(1, w, cx);
        cx.notify();
    }
    fn focus_form_question(&self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        for part in ["text", "number"] {
            let action = format!("a|0|{id}|{part}");
            if let Some(input) = self.forms.inputs.get(&action) {
                input.update(cx, |input, cx| input.focus(w, cx));
                return;
            }
            if let Some(input) = self.forms.textareas.get(&action) {
                input.update(cx, |input, cx| input.focus(w, cx));
                return;
            }
        }
        if let Some(select) = self.forms.selects.get(&format!("a|0|{id}|status")) {
            select.read(cx).focus_handle(cx).focus(w, cx);
            return;
        }
        for part in ["date", "start", "end"] {
            if let Some((date, _)) = self.forms.dates.get(&format!("a|0|{id}|{part}")) {
                date.read(cx).focus_handle(cx).focus(w, cx);
                return;
            }
        }
        if let Some(focus) = self.forms.question_focus.get(id) {
            focus.focus(w, cx);
            if self.accepted_form().is_some_and(|form| {
                form.questions.iter().any(|question| {
                    question.column_id == id && question.kind != QuestionKind::Column
                })
            }) {
                return;
            }
            w.focus_next(cx);
        }
    }
    pub(super) fn send_form_response(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.forms.pending_submit {
            return;
        }
        self.forms.pending_submit = false;
        let draft = self.forms.response.clone();
        let input = SubmitBoardForm::new(
            draft.revision,
            draft.id,
            draft.attempt.clone().unwrap_or_default(),
        );
        let ids: HashSet<_> = input
            .answers
            .iter()
            .flat_map(|a| a.attachment_ids.as_ref().into_iter().flatten().copied())
            .collect();
        let files: Vec<_> = self
            .forms
            .files
            .iter()
            .filter(|(id, _)| ids.contains(id))
            .map(|(id, f)| (*id, f.clone()))
            .collect();
        let (binding, board, view) = (self.binding.clone(), self.board, self.view.id);
        self.forms.request = Some(cx.spawn_in(w, async move |s, cx| {
            let result = async {
                let mut uploads = vec![];
                for (id, file) in files {
                    let content = file.read().await.map_err(|message| {
                        boardcraft_mobile_edit_client::BoardFormError::Rejected {
                            code: "VALIDATION".into(),
                            message,
                        }
                    })?;
                    uploads.push(BoardFormUpload::new(id, file.name().into(), content));
                }
                session::submit_board_form(
                    &binding,
                    board,
                    view,
                    &input,
                    &uploads,
                    cx.background_executor(),
                )
                .await
            }
            .await;
            let _ = s.update_in(cx, |s, w, cx| {
                s.forms.busy = false;
                s.forms.request = None;
                match result {
                    Ok(result) => {
                        s.forms.result = Some(result);
                        s.forms.dirty = false;
                        s.persist_form(1, w, cx);
                        s.read_form(w, cx);
                    }
                    Err(error) => {
                        s.forms.error = Some(error.message().into());
                        if !error.uncertain() {
                            s.forms.response.attempt = None;
                            s.persist_form(1, w, cx);
                        }
                        if let Some(error) = error.edit_error() {
                            if matches!(
                                error,
                                EditError::SessionRejected | EditError::PermissionDenied
                            ) {
                                let _ = s.owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
                            }
                        }
                    }
                }
                cx.notify();
            });
        }));
    }
    pub(super) fn form_date(
        &mut self,
        action: String,
        label: &str,
        value: Option<String>,
        minimum: Option<Date>,
        disabled: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = if let Some((state, bound)) = self.forms.dates.get(&action) {
            if let Some(bound) = bound {
                *bound.lock().unwrap() = minimum.unwrap_or(Date::Single(None));
            }
            state.clone()
        } else {
            let bound = minimum.map(|minimum| Arc::new(Mutex::new(minimum)));
            let state = cx.new(|cx| {
                let mut state = DatePickerState::new(w, cx).date_format("%d/%m/%Y");
                if let Some(bound) = bound.clone() {
                    state = state.disabled_matcher(Matcher::custom(move |day| {
                        bound
                            .lock()
                            .unwrap()
                            .start()
                            .is_some_and(|start| *day < start)
                    }));
                }
                state.set_date(Date::Single(value.and_then(|v| v.parse().ok())), w, cx);
                state
            });
            let target = action.clone();
            let event = cx.subscribe_in(&state, w, move |s, _, event, w, cx| {
                let DatePickerEvent::Change(date) = event;
                let value = date
                    .start()
                    .map(|d| d.date().to_string())
                    .unwrap_or_default();
                s.form_answer_value(&target, value, w, cx);
            });
            self.forms.input_events.push(event);
            self.forms
                .dates
                .insert(action.clone(), (state.clone(), bound));
            state
        };
        div()
            .id(key(format!("form-date-{action}")))
            .test_support()
            .role(Role::Group)
            .aria_label(label.to_owned())
            .w_full()
            .min_h(px(44.))
            .child(
                DatePicker::new(&state)
                    .large()
                    .w_full()
                    .h(px(44.))
                    .min_h(px(44.))
                    .max_h(px(44.))
                    .cleanable(true)
                    .disabled(disabled),
            )
            .into_any_element()
    }
    pub(super) fn render_form_canvas(
        &mut self,
        form: &Definition,
        preview: bool,
        disabled: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = w.viewport_size().width <= px(600.);
        let medium = w.viewport_size().width <= px(900.);
        let padding = if compact {
            22.
        } else if medium {
            28.
        } else {
            48.
        };
        let context = if preview { 1 } else { 0 };
        let answers = self.form_answers(preview).clone();
        let mut header = div().mb(px(40.)).child(
            div()
                .text_size(px(if compact { 26. } else { 30. }))
                .font_semibold()
                .line_height(gpui_kit::relative(1.3))
                .mb(px(18.))
                .child(form.title.clone()),
        );
        if !form.description.is_empty() {
            header = header.child(
                div()
                    .line_height(gpui_kit::relative(1.6))
                    .text_color(cx.theme().muted_foreground)
                    .child(form.description.clone()),
            );
        }
        header = match form.header_alignment {
            Alignment::Left => header,
            Alignment::Center => header.text_center(),
            Alignment::Right => header.text_right(),
        };
        let mut canvas = div()
            .id(if preview {
                "form-preview-canvas"
            } else {
                "form-response-canvas"
            })
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(px(720.))
            .mx_auto()
            .rounded(px(12.))
            .bg(cx.theme().background)
            .px(px(padding))
            .pt(px(if compact {
                28.
            } else if medium {
                30.
            } else {
                40.
            }))
            .pb(px(12.))
            .child(header);
        for q in visible(form, &answers) {
            let id = q.column_id.clone();
            let anchor = if !preview {
                self.owner.upgrade().map(|owner| {
                    let scroll = owner.read(cx).scroll.clone();
                    self.forms
                        .anchors
                        .entry(id.clone())
                        .or_insert_with(|| gpui_kit::ScrollAnchor::for_handle(scroll))
                        .clone()
                })
            } else {
                None
            };
            let focus = self
                .forms
                .question_focus
                .entry(id.clone())
                .or_insert_with(|| cx.focus_handle().tab_stop(false))
                .clone();
            let answer = answers
                .get(&id)
                .cloned()
                .unwrap_or_else(|| Answer::new(id.clone()));
            let column = self
                .columns
                .iter()
                .find(|c| c.id.to_string() == id)
                .cloned();
            let kind = if id == "$name" {
                Some(ColumnKind::Text)
            } else {
                column.as_ref().map(|c| c.kind)
            };
            let label_id = id.clone();
            let signature = q.kind == QuestionKind::Signature;
            let mut row = div()
                .id(key(format!("form-question-{context}-{id}")))
                .test_support()
                .anchor_scroll(anchor)
                .when(q.kind == QuestionKind::Column, |row| {
                    row.track_focus(&focus)
                })
                .mb(px(32.))
                .child(
                    div()
                        .id(key(format!("form-question-label-{context}-{id}")))
                        .test_support()
                        .aria_label(q.title.clone())
                        .flex()
                        .gap_1()
                        .text_size(px(16.))
                        .font_medium()
                        .line_height(gpui_kit::relative(1.4))
                        .mb(px(10.))
                        .child(q.title.clone())
                        .when(q.required, |r| {
                            r.child(div().text_color(cx.theme().danger).child("*"))
                        })
                        .when(q.kind != QuestionKind::Column && !disabled, |label| {
                            label.on_click(cx.listener(move |s, _, w, cx| {
                                s.pick_form_files(preview, label_id.clone(), signature, w, cx)
                            }))
                        }),
                );
            if !q.description.is_empty() {
                row = row.child(
                    div()
                        .mb(px(12.))
                        .text_color(cx.theme().muted_foreground)
                        .line_height(gpui_kit::relative(1.5))
                        .child(q.description.clone()),
                );
            }
            if !preview
                && let Some((invalid, error)) = &self.forms.invalid
                && invalid == &id
            {
                row = row.child(
                    div()
                        .id(key(format!("form-invalid-{id}")))
                        .test_support()
                        .role(Role::Alert)
                        .mb_2()
                        .text_color(cx.theme().danger)
                        .child(error.clone().test_text(error.clone())),
                );
            }
            let target = |part: &str| format!("a|{context}|{id}|{part}");
            if q.kind != QuestionKind::Column {
                let ids = answer.attachment_ids.clone().unwrap_or_default();
                let file_id = id.clone();
                let selected = ids
                    .iter()
                    .filter_map(|id| self.form_files(preview).get(id))
                    .collect::<Vec<_>>();
                let summary = match selected.as_slice() {
                    [] => "No file chosen".to_owned(),
                    [file] => file.name().to_owned(),
                    files => format!("{} files", files.len()),
                };
                row = row.child(
                    div()
                        .border_1()
                        .border_dashed()
                        .border_color(cx.theme().border)
                        .rounded(px(6.))
                        .p(px(18.))
                        .child(
                            Button::new(key(format!("form-files-{context}-{id}")))
                                .accessibility_label(format!("{}: {summary}", q.title))
                                .track_focus(&focus)
                                .custom(ButtonCustomVariant::new(cx))
                                .w_full()
                                .min_w_0()
                                .h(px(44.))
                                .min_h(px(44.))
                                .max_h(px(44.))
                                .border_1()
                                .border_color(cx.theme().border)
                                .rounded(px(5.))
                                .px(px(12.))
                                .py_0()
                                .disabled(disabled)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.pick_form_files(preview, file_id.clone(), signature, w, cx)
                                }))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .font_normal()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id(key(format!(
                                                    "form-files-chooser-{context}-{id}"
                                                )))
                                                .test_support()
                                                .h(px(24.))
                                                .min_h(px(24.))
                                                .flex_shrink_0()
                                                .px(px(6.))
                                                .border_1()
                                                .border_color(cx.theme().border)
                                                .rounded(px(2.))
                                                .flex()
                                                .items_center()
                                                .text_size(px(14.))
                                                .line_height(gpui_kit::relative(1.2))
                                                .child(if signature {
                                                    "Choose file"
                                                } else {
                                                    "Choose files"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(key(format!(
                                                    "form-files-summary-{context}-{id}"
                                                )))
                                                .test_support()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(14.))
                                                .child(summary),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .my_3()
                                .text_xs()
                                .line_height(gpui_kit::relative(1.5))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{} Up to 10 MiB per file, 20 MiB total per response.",
                                    if signature {
                                        "Upload your signature as a PNG or JPEG image."
                                    } else {
                                        "Choose files to upload."
                                    }
                                )),
                        )
                        .children(ids.iter().map(|id| {
                            div()
                                .text_xs()
                                .my_1()
                                .child(
                                    self.form_files(preview).get(id).map_or(
                                        "File retained in draft — reselect after reload if needed"
                                            .into(),
                                        |f| f.name().to_owned(),
                                    ),
                                )
                        })),
                );
            } else {
                row = match kind {
                    Some(ColumnKind::Text) => row.child(self.form_input(
                        target("text"),
                        &q.title,
                        answer.text.unwrap_or_default(),
                        if id == "$name" { 1 } else { 3 },
                        if id == "$name" { 255 } else { 100000 },
                        disabled,
                        w,
                        cx,
                    )),
                    Some(ColumnKind::Number) => row.child(self.form_input(
                        target("number"),
                        &q.title,
                        answer.number_text.unwrap_or_default(),
                        1,
                        100000,
                        disabled,
                        w,
                        cx,
                    )),
                    Some(ColumnKind::Status) => {
                        let mut values = vec![(String::new(), "Select an option".into())];
                        values.extend(choices(&self.columns, &id));
                        row.child(self.form_select(
                            target("status"),
                            &q.title,
                            values,
                            answer.label_id.unwrap_or_default(),
                            disabled,
                            w,
                            cx,
                        ))
                    }
                    Some(ColumnKind::Dropdown) | Some(ColumnKind::People) => {
                        let people = kind == Some(ColumnKind::People);
                        let options = if people {
                            self.forms
                                .people
                                .iter()
                                .filter(|p| p.eligible)
                                .map(|p| (p.id.clone(), p.name.clone()))
                                .collect()
                        } else {
                            choices(&self.columns, &id)
                        };
                        let values = if people {
                            answer.people.unwrap_or_default()
                        } else {
                            answer.label_ids.unwrap_or_default()
                        };
                        let picked = values.clone();
                        let column = id.clone();
                        row.child(self.form_multi(
                            &format!("form-multi-{context}-{id}"),
                            options,
                            values,
                            disabled,
                            move |s, value, w, cx| {
                                let mut values = picked.clone();
                                if values.contains(&value) {
                                    values.retain(|v| v != &value)
                                } else {
                                    values.push(value)
                                }
                                let mut a = Answer::new(column.clone());
                                if people {
                                    a.people = Some(values)
                                } else {
                                    a.label_ids = Some(values)
                                }
                                s.form_answer(preview, a, w, cx)
                            },
                            cx,
                        ))
                    }
                    Some(ColumnKind::Date) => row.child(self.form_date(
                        target("date"),
                        &q.title,
                        answer.date,
                        None,
                        disabled,
                        w,
                        cx,
                    )),
                    Some(ColumnKind::Timeline) => {
                        let minimum = Date::Single(
                            answer
                                .timeline_start
                                .as_deref()
                                .and_then(|date| date.parse().ok()),
                        );
                        row.child(div().mb_2().child("Start date"))
                            .child(self.form_date(
                                target("start"),
                                "Start date",
                                answer.timeline_start,
                                None,
                                disabled,
                                w,
                                cx,
                            ))
                            .child(div().my_2().child("End date"))
                            .child(self.form_date(
                                target("end"),
                                "End date",
                                answer.timeline_end,
                                Some(minimum),
                                disabled,
                                w,
                                cx,
                            ))
                    }
                    Some(ColumnKind::Checkbox) => {
                        let column = id.clone();
                        row.child(
                            Checkbox::new(key(format!("form-check-{context}-{id}")))
                                .label(if q.description.is_empty() {
                                    q.title.clone()
                                } else {
                                    "Confirm".into()
                                })
                                .checked(answer.checked.unwrap_or(false))
                                .disabled(disabled)
                                .on_click(cx.listener(move |s, value, w, cx| {
                                    let mut a = Answer::new(column.clone());
                                    a.checked = Some(*value);
                                    s.form_answer(preview, a, w, cx)
                                })),
                        )
                    }
                    _ => row.child(
                        div()
                            .text_color(cx.theme().danger)
                            .child("This question's board column is unavailable."),
                    ),
                };
            }
            canvas = canvas.child(row);
        }
        if preview {
            canvas = canvas.child(
                div().flex().items_start().pb_6().child(
                    button("form-preview-submit", form.submit_button_text.clone())
                        .primary()
                        .text_color(gpui_kit::rgb(0xffffff))
                        .px(px(24.))
                        .py(px(10.))
                        .min_h(px(42.))
                        .font_medium()
                        .disabled(true),
                ),
            );
        }
        canvas.into_any_element()
    }
    pub(super) fn render_form_response(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let form = self.accepted_form().unwrap().clone();
        let compact = w.viewport_size().width <= px(600.);
        let medium = w.viewport_size().width <= px(900.);
        let mut background = div()
            .id("form-response-background")
            .test_support()
            .w_full()
            .min_w_0()
            .px(px(if compact { 14. } else { 24. }))
            .pt(px(if compact { 24. } else { 40. }))
            .pb(px(if compact { 48. } else { 72. }))
            .bg(color(&form.background_color, cx.theme().muted));
        if let Some(result) = self.forms.result.clone() {
            let item = result.item_id;
            let mut success = div()
                .id("form-success")
                .test_support()
                .role(Role::Status)
                .max_w(px(720.))
                .w_full()
                .mx_auto()
                .rounded(px(12.))
                .bg(cx.theme().background)
                .px(px(40.))
                .py(px(64.))
                .text_center()
                .child(
                    div().flex().justify_center().mb_6().child(
                        div()
                            .size(px(72.))
                            .rounded_full()
                            .bg(color("#d6f4e7", cx.theme().muted))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                gpui_kit::component::Icon::new(IconName::Check)
                                    .size(px(38.))
                                    .text_color(color("#00854d", cx.theme().success)),
                            ),
                    ),
                )
                .child(
                    div()
                        .text_size(px(28.))
                        .font_bold()
                        .mb_4()
                        .child(result.success_title),
                )
                .child(
                    div()
                        .line_height(gpui_kit::relative(1.6))
                        .text_color(cx.theme().muted_foreground)
                        .child(result.success_message),
                )
                .child(
                    div().flex().justify_center().mt_6().child(
                        button("form-view-submitted", "View submitted item")
                            .primary()
                            .px(px(22.))
                            .py(px(10.))
                            .min_h(px(40.))
                            .font_medium()
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.open_item(item, "Submitted response".into(), cx)
                            })),
                    ),
                );
            if result.submit_again == SubmitAgain::Button {
                success = success.child(
                    div().flex().justify_center().mt_6().child(
                        button("form-submit-another", "Submit another response")
                            .on_click(cx.listener(|s, _, w, cx| s.reset_form_response(w, cx))),
                    ),
                );
            }
            if let Some(error) = self.forms.error.clone() {
                success = success.child(div().text_color(cx.theme().danger).child(error));
            }
            return background.child(success).into_any_element();
        }
        let attempt = self.forms.response.attempt.is_some();
        let busy = self.forms.busy;
        if self.forms.response.revision != self.view.revision && !attempt {
            background = background.child(
                div()
                    .id("form-answer-revision")
                    .test_support()
                    .p_4()
                    .bg(cx.theme().muted)
                    .child("This form changed while you were answering. Your answers are retained.")
                    .child(
                        button(
                            "form-review-questions",
                            "I have reviewed the latest questions",
                        )
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.forms.response.revision = s.view.revision;
                            s.forms.response.attempt = None;
                            s.forms.error = None;
                            s.persist_form(1, w, cx);
                            cx.notify();
                        })),
                    ),
            );
        }
        if attempt && !busy {
            background=background.child(div().id("form-response-unconfirmed").test_support().p_3().mb_5().max_w(px(720.)).mx_auto().bg(cx.theme().background).child("The result of this response has not been confirmed. Retry the saved answers to recover the result."));
        }
        for issue in &self.view.issues {
            background = background.child(div().p_3().child(issue.clone()));
        }
        if !form.accept_responses {
            background = background.child(
                div()
                    .p_3()
                    .child("This form is no longer accepting responses."),
            );
        }
        if !self.form_writable(cx) {
            background=background.child(div().p_3().child("This account can view the form. An account with item editing access is required to respond."));
        }
        let disabled = self.response_disabled(cx);
        let canvas = self.render_form_canvas(&form, false, disabled, w, cx);
        let submit_disabled = busy
            || !self.form_writable(cx)
            || (!attempt
                && (!form.accept_responses
                    || self.forms.response.revision != self.view.revision
                    || !self.view.issues.is_empty()));
        let group = self
            .owner
            .upgrade()
            .and_then(|o| {
                o.read(cx)
                    .read
                    .groups()
                    .iter()
                    .find(|g| g.id() == form.destination_group_id)
                    .map(|g| g.name().to_owned())
            })
            .unwrap_or("the configured group".into());
        let mut paper = div()
            .max_w(px(720.))
            .w_full()
            .mx_auto()
            .rounded(px(12.))
            .bg(cx.theme().background);
        if let Some(error) = self.forms.error.clone() {
            paper = paper.child(
                div()
                    .id("form-response-error")
                    .test_support()
                    .role(Role::Alert)
                    .p_3()
                    .text_color(cx.theme().danger)
                    .child(error),
            );
        }
        paper = paper.child(canvas).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(14.))
                .px(px(if compact {
                    22.
                } else if medium {
                    28.
                } else {
                    48.
                }))
                .pt_2()
                .pb(px(if medium { 24. } else { 32. }))
                .child(
                    button(
                        "form-submit",
                        if busy {
                            "Submitting…"
                        } else if attempt {
                            "Retry response"
                        } else {
                            &form.submit_button_text
                        },
                    )
                    .primary()
                    .text_color(gpui_kit::rgb(0xffffff))
                    .px(px(24.))
                    .py(px(10.))
                    .font_medium()
                    .bg(color(&form.accent_color, cx.theme().primary))
                    .min_w(px(120.))
                    .min_h(px(42.))
                    .disabled(submit_disabled)
                    .on_click(cx.listener(|s, _, w, cx| s.submit_form_response(w, cx))),
                )
                .when(self.forms.dirty, |r| {
                    r.child(
                        button("form-discard-response", "Discard response")
                            .disabled(busy || attempt)
                            .on_click(cx.listener(|s, _, w, cx| s.reset_form_response(w, cx))),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground)
                        .line_height(gpui_kit::relative(1.4))
                        .child(format!("Responses are saved to {group} as board items.")),
                ),
        );
        background.child(paper).into_any_element()
    }
}
