use super::*;
use gpui_kit::base::TestTextExt;
use gpui_kit::base::{CalendarItemKind, CalendarView};
use gpui_kit::component::input::InputEditsEvent;

fn date_parts(value: Option<&str>) -> [Option<u32>; 3] {
    let parts = value.unwrap_or_default().split('-').collect::<Vec<_>>();
    if parts.len() == 3 {
        [
            parts[0].parse().ok(),
            parts[1].parse().ok(),
            parts[2].parse().ok(),
        ]
    } else {
        [None; 3]
    }
}
fn complete_date(parts: [Option<u32>; 3]) -> Option<String> {
    let [Some(year), Some(month), Some(day)] = parts else {
        return None;
    };
    if !(1..=275760).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if (year, month, day) > (275760, 9, 13) {
        return None;
    }
    let civil = (i64::from(year), i64::from(month), i64::from(day));
    if crate::groups::text_cell::civil_date(crate::groups::text_cell::civil_days(
        civil.0, civil.1, civil.2,
    )) != civil
    {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}
fn date_order(order: session::DateFieldOrder) -> [usize; 3] {
    match order {
        session::DateFieldOrder::MonthDayYear => [1, 2, 0],
        session::DateFieldOrder::DayMonthYear => [2, 1, 0],
        session::DateFieldOrder::YearMonthDay => [0, 1, 2],
    }
}
fn date_caption(parts: [Option<u32>; 3], order: session::DateFieldOrder) -> String {
    date_order(order)
        .into_iter()
        .map(|part| match (part, parts[part]) {
            (0, Some(year)) => format!("{year:04}"),
            (_, Some(number)) => format!("{number:02}"),
            (0, None) => "yyyy".into(),
            (1, None) => "mm".into(),
            _ => "dd".into(),
        })
        .collect::<Vec<_>>()
        .join("/")
}
fn date_segment_range(
    parts: [Option<u32>; 3],
    order: session::DateFieldOrder,
    selected: usize,
) -> std::ops::Range<usize> {
    let caption = date_caption(parts, order);
    let components = caption.split('/').collect::<Vec<_>>();
    let start = components
        .iter()
        .take(selected)
        .map(|part| part.len() + 1)
        .sum();
    start..start + components[selected].len()
}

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
        if (preview && self.forms.editor.is_none()) || (!preview && self.response_disabled(cx)) {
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
            if ["date", "start", "end"].into_iter().any(|part| {
                self.forms
                    .desktop_dates
                    .get(&format!("a|0|{}|{part}", q.column_id))
                    .is_some_and(|date| {
                        date.accepted.is_none() && date.parts.iter().any(Option::is_some)
                    })
            }) {
                return Some((q.column_id, "Enter a valid date.".into()));
            }
            if q.required && empty {
                return Some((q.column_id, "Please fill in this field.".into()));
            }
            if kind == Some(ColumnKind::Date)
                && answer.date.as_ref().is_some_and(|date| {
                    complete_date(date_parts(Some(date))).as_deref() != Some(date.as_str())
                })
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
            if let Some(date) = self.forms.desktop_dates.get(&format!("a|0|{id}|{part}")) {
                date.input.read(cx).focus_handle(cx).focus(w, cx);
                return;
            }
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
                        boardcraft_client::BoardFormError::Rejected {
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
                        if let Some(error) = error.edit_error()
                            && matches!(
                                error,
                                EditError::SessionRejected | EditError::PermissionDenied
                            )
                        {
                            let _ = s.owner.update(cx, |_, cx| cx.emit(AccessLost(error)));
                        }
                    }
                }
                cx.notify();
            });
        }));
    }
    fn open_form_date_picker(
        &mut self,
        action: String,
        label: String,
        value: Option<String>,
        return_focus: FocusHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.starts_with("a|0|") && self.response_disabled(cx) {
            return;
        }
        let bound = self
            .forms
            .dates
            .get(&action)
            .and_then(|(_, bound)| bound.clone());
        let calendar = cx.new(|cx| {
            let mut calendar = FormCalendarState::new(w, cx);
            let mut selected = value
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| calendar.today());
            if let Some(minimum) = bound
                .as_ref()
                .and_then(|bound| bound.lock().unwrap().start())
            {
                selected = selected.max(minimum);
            }
            calendar.set_date(Date::Single(Some(selected)), w, cx);
            if let Some(bound) = bound {
                calendar = calendar.disabled_matcher(Matcher::custom(move |day| {
                    bound
                        .lock()
                        .unwrap()
                        .start()
                        .is_some_and(|minimum| *day < minimum)
                }));
            }
            calendar
        });
        let event = cx.observe(&calendar, |_, _, cx| cx.notify());
        self.forms.native_date = Some(NativeDateDraft {
            action,
            label,
            calendar,
            return_focus,
            year_scroll: gpui_kit::UniformListScrollHandle::new(),
            _event: event,
        });
        self.fullscreen_focus.focus(w, cx);
        cx.notify();
    }
    pub(in crate::groups::map) fn dismiss_form_date_picker(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(draft) = self.forms.native_date.take() else {
            return false;
        };
        draft.return_focus.focus(w, cx);
        cx.notify();
        true
    }
    fn commit_form_date_picker(&mut self, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.forms.native_date else {
            return;
        };
        let date = draft.calendar.read(cx).date();
        if !clear
            && draft
                .calendar
                .read(cx)
                .disabled_matcher_ref()
                .is_some_and(|matcher| matcher.is_match(&date))
        {
            return;
        }
        let action = draft.action.clone();
        let value = if clear {
            String::new()
        } else {
            date.start()
                .map(|date| date.to_string())
                .unwrap_or_default()
        };
        self.dismiss_form_date_picker(w, cx);
        self.form_answer_value(&action, value, w, cx);
    }
    fn show_form_date_years(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.forms.native_date else {
            return;
        };
        let year = draft.calendar.read(cx).date().start().unwrap().year();
        draft
            .year_scroll
            .scroll_to_item(year as usize - 1, gpui_kit::ScrollStrategy::Center);
        draft.calendar.update(cx, |calendar, cx| {
            calendar.set_view(CalendarView::Year);
            cx.notify();
        });
        cx.notify();
    }
    fn choose_form_date_year(&mut self, year: i32, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.forms.native_date else {
            return;
        };
        let selected = draft.calendar.read(cx).date().start().unwrap();
        let mut day = selected.day();
        let mut date = loop {
            if let Some(date) = Date::Single(
                format!("{year:04}-{:02}-{day:02}", selected.month())
                    .parse()
                    .ok(),
            )
            .start()
            {
                break date;
            }
            day -= 1;
        };
        if let Some(minimum) = self
            .forms
            .dates
            .get(&draft.action)
            .and_then(|(_, bound)| bound.as_ref())
            .and_then(|bound| bound.lock().unwrap().start())
        {
            date = date.max(minimum);
        }
        draft.calendar.update(cx, |calendar, cx| {
            calendar.set_date(Date::Single(Some(date)), w, cx);
            calendar.set_view(CalendarView::Day);
            cx.notify();
        });
        cx.notify();
    }
    pub(super) fn render_form_date_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.presentation.is_touch() {
            return None;
        }
        let draft = self.forms.native_date.as_ref()?;
        let selected = draft.calendar.read(cx).date().start()?;
        let year_view = draft.calendar.read(cx).view().is_year();
        let accent = crate::groups::text_cell::mobile_date_accent();
        let mut panel = div()
            .id("form-native-date-dialog")
            .test_support()
            .occlude()
            .overflow_hidden()
            .w(rems(18.))
            .h(rems(30.375))
            .flex()
            .flex_col()
            .rounded(px(2.))
            .shadow_lg()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .child(
                div()
                    .h(rems(5.875))
                    .flex_shrink_0()
                    .px_6()
                    .py(rems(0.8125))
                    .bg(accent)
                    .child(
                        Button::new("form-native-date-year")
                            .custom(ButtonCustomVariant::new(cx))
                            .w_full()
                            .h(rems(1.3125))
                            .py_0()
                            .px_0()
                            .accessibility_label(selected.year().to_string())
                            .child(
                                div()
                                    .w_full()
                                    .text_left()
                                    .text_size(rems(1.))
                                    .text_color(
                                        cx.theme().danger_foreground.opacity(if year_view {
                                            1.
                                        } else {
                                            0.7
                                        }),
                                    )
                                    .child(selected.year().to_string()),
                            )
                            .on_click(cx.listener(|s, _, _, cx| s.show_form_date_years(cx))),
                    )
                    .child(
                        Button::new("form-native-date-day-header")
                            .custom(ButtonCustomVariant::new(cx))
                            .w_full()
                            .h(rems(2.5))
                            .py_0()
                            .px_0()
                            .accessibility_label(selected.strftime("%a, %b %-d").to_string())
                            .child(
                                div()
                                    .w_full()
                                    .text_left()
                                    .text_size(rems(2.125))
                                    .font_medium()
                                    .text_color(
                                        cx.theme().danger_foreground.opacity(if year_view {
                                            0.7
                                        } else {
                                            1.
                                        }),
                                    )
                                    .child(selected.strftime("%a, %b %-d").to_string()),
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(draft) = &s.forms.native_date {
                                    draft.calendar.update(cx, |calendar, cx| {
                                        calendar.set_view(CalendarView::Day);
                                        cx.notify();
                                    });
                                }
                                cx.notify();
                            })),
                    ),
            );
        if year_view {
            let owner = cx.weak_entity();
            panel = panel.child(
                gpui_kit::uniform_list("form-native-date-years", 9999, move |range, _, cx| {
                    range
                        .map(|index| {
                            let year = index as i32 + 1;
                            let owner = owner.clone();
                            Button::new(format!("form-native-date-year-{year}"))
                                .custom(ButtonCustomVariant::new(cx))
                                .w_full()
                                .h(rems(3.))
                                .py_0()
                                .tab_stop(false)
                                .accessibility_label(year.to_string())
                                .child(
                                    div()
                                        .font_normal()
                                        .text_size(rems(if year == selected.year() as i32 {
                                            1.625
                                        } else {
                                            1.
                                        }))
                                        .text_color(if year == selected.year() as i32 {
                                            accent
                                        } else {
                                            cx.theme().foreground
                                        })
                                        .child(year.to_string()),
                                )
                                .on_click(move |_, w, cx| {
                                    let _ = owner
                                        .update(cx, |s, cx| s.choose_form_date_year(year, w, cx));
                                })
                                .into_any_element()
                        })
                        .collect()
                })
                .track_scroll(&draft.year_scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            );
        } else {
            let calendar = draft.calendar.clone();
            let viewed_month = calendar.read(cx).current_month();
            let viewed_year = calendar.read(cx).current_year();
            let minimum_month = self
                .forms
                .dates
                .get(&draft.action)
                .and_then(|(_, bound)| bound.as_ref())
                .and_then(|bound| bound.lock().unwrap().start())
                .map(|date| (date.year() as i32, date.month() as u8))
                .unwrap_or((1, 1));
            let days = calendar
                .read(cx)
                .days()
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            let day_index = std::cell::Cell::new(0usize);
            let month_name = [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ][viewed_month as usize - 1];
            panel = panel.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(rems(1.25))
                    .pt(rems(0.375))
                    .child(
                        gpui_kit::base::Calendar::new("form-native-date-calendar", &calendar)
                            .label(move |kind, value| match kind {
                                CalendarItemKind::MonthToggle => {
                                    format!("{month_name} {viewed_year}").into()
                                }
                                CalendarItemKind::Weekday => {
                                    ["S", "M", "T", "W", "T", "F", "S"][value as usize].into()
                                }
                                _ => value.to_string().into(),
                            })
                            .item(move |item, state, _, cx| match state.kind() {
                                CalendarItemKind::Previous | CalendarItemKind::Next => {
                                    let previous = state.kind() == CalendarItemKind::Previous;
                                    if previous && (viewed_year, viewed_month) <= minimum_month {
                                        return div()
                                            .w(rems(2.75))
                                            .h(rems(3.375))
                                            .into_any_element();
                                    }
                                    let calendar = calendar.clone();
                                    Button::new(if previous {
                                        "form-native-date-previous"
                                    } else {
                                        "form-native-date-next"
                                    })
                                    .custom(ButtonCustomVariant::new(cx))
                                    .icon(if previous {
                                        IconName::ChevronLeft
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .accessibility_label(if previous {
                                        "Previous month"
                                    } else {
                                        "Next month"
                                    })
                                    .w(rems(2.75))
                                    .h(rems(3.375))
                                    .p_0()
                                    .disabled(if previous {
                                        viewed_year == 1 && viewed_month == 1
                                    } else {
                                        viewed_year == 9999 && viewed_month == 12
                                    })
                                    .on_click(move |_, _, cx| {
                                        calendar.update(cx, |calendar, cx| {
                                            if previous {
                                                calendar.prev_month();
                                            } else {
                                                calendar.next_month();
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .into_any_element()
                                }
                                CalendarItemKind::YearToggle => div().size_0().into_any_element(),
                                CalendarItemKind::MonthToggle => div()
                                    .text_size(rems(0.875))
                                    .child(format!("{month_name} {viewed_year}"))
                                    .into_any_element(),
                                CalendarItemKind::Day => {
                                    let index = day_index.get();
                                    day_index.set(index + 1);
                                    let Some(day) = days.get(index) else {
                                        return div()
                                            .w(rems(15.5 / 7.))
                                            .h(rems(2.5))
                                            .into_any_element();
                                    };
                                    if day.month() as u8 != viewed_month {
                                        return div()
                                            .w(rems(15.5 / 7.))
                                            .h(rems(2.5))
                                            .into_any_element();
                                    }
                                    div()
                                        .id(key(format!("form-native-date-day-{day}")))
                                        .test_support()
                                        .w(rems(15.5 / 7.))
                                        .h(rems(2.5))
                                        .child(
                                            item.clear_children()
                                                .size_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    div()
                                                        .size(rems(2.5))
                                                        .flex_shrink_0()
                                                        .rounded_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(rems(0.75))
                                                        .when(state.is_active(), |day| {
                                                            day.bg(accent).text_color(
                                                                cx.theme().danger_foreground,
                                                            )
                                                        })
                                                        .when(state.is_disabled(), |day| {
                                                            day.text_color(
                                                                cx.theme()
                                                                    .muted_foreground
                                                                    .opacity(0.5),
                                                            )
                                                        })
                                                        .when(
                                                            state.is_today() && !state.is_active(),
                                                            |day| day.text_color(accent),
                                                        )
                                                        .child(day.day().to_string()),
                                                ),
                                        )
                                        .into_any_element()
                                }
                                _ => item
                                    .w(rems(15.5 / 7.))
                                    .h(rems(2.25))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(rems(0.75))
                                    .text_color(cx.theme().muted_foreground)
                                    .into_any_element(),
                            })
                            .w_full(),
                    ),
            );
        }
        panel = panel.child(
            div()
                .h(rems(3.5))
                .flex_shrink_0()
                .px_3()
                .flex()
                .items_center()
                .child(
                    Button::new("form-native-date-clear")
                        .custom(ButtonCustomVariant::new(cx))
                        .w(rems(5.5))
                        .h(rems(3.))
                        .text_color(accent)
                        .label("Clear")
                        .on_click(
                            cx.listener(|s, _, w, cx| s.commit_form_date_picker(true, w, cx)),
                        ),
                )
                .child(
                    Button::new("form-native-date-cancel")
                        .custom(ButtonCustomVariant::new(cx))
                        .w(rems(5.5))
                        .h(rems(3.))
                        .text_color(accent)
                        .label("Cancel")
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.dismiss_form_date_picker(w, cx);
                        })),
                )
                .child(
                    Button::new("form-native-date-set")
                        .custom(ButtonCustomVariant::new(cx))
                        .w(rems(5.5))
                        .h(rems(3.))
                        .text_color(accent)
                        .label("Set")
                        .on_click(
                            cx.listener(|s, _, w, cx| s.commit_form_date_picker(false, w, cx)),
                        ),
                ),
        );
        let owner = cx.weak_entity();
        Some(
            gpui_kit::base::Dialog::new(cx)
                .layer(gpui_kit::base::POPUP_PRIORITY, true)
                .focus_handle(self.fullscreen_focus.clone())
                .accessibility_label(draft.label.clone())
                .open(true)
                .on_ok(|_, _, _| false)
                .on_open_change(move |open, _, w, cx| {
                    if !open {
                        let _ = owner.update(cx, |s, cx| {
                            s.dismiss_form_date_picker(w, cx);
                        });
                    }
                })
                .backdrop(div().size_full().bg(cx.theme().overlay.alpha(0.8)))
                .popup(panel)
                .into_any_element(),
        )
    }
    fn select_form_date_segment(&self, action: &str, cx: &mut Context<Self>) {
        let Some(date) = self.forms.desktop_dates.get(action) else {
            return;
        };
        let range = date_segment_range(date.parts, self.binding.date_field_order(), date.selected);
        date.input
            .update(cx, |input, cx| input.set_selected_range(range, cx));
    }
    fn sync_form_date_input(&self, action: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(date) = self.forms.desktop_dates.get(action) else {
            return;
        };
        let caption = date_caption(date.parts, self.binding.date_field_order());
        date.input.update(cx, |input, cx| {
            if input.value().as_str() != caption {
                input.set_value(caption, w, cx);
            }
        });
        self.select_form_date_segment(action, cx);
    }
    fn commit_form_date_segments(&mut self, action: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(date) = self.forms.desktop_dates.get_mut(action) else {
            return;
        };
        let value = complete_date(date.parts);
        date.accepted = value.clone();
        if let Some((picker, _)) = self.forms.dates.get(action) {
            let selected = Date::Single(value.as_deref().and_then(|value| value.parse().ok()));
            picker.update(cx, |picker, cx| picker.set_date(selected, w, cx));
        }
        self.form_answer_value(action, value.unwrap_or_default(), w, cx);
        self.sync_form_date_input(action, w, cx);
    }
    fn edit_form_date_segment(
        &mut self,
        action: &str,
        selected: usize,
        replacement: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.starts_with("a|0|") && self.response_disabled(cx) {
            return;
        }
        if !replacement.is_empty()
            && !replacement
                .chars()
                .any(|character| character.is_ascii_digit())
        {
            self.sync_form_date_input(action, w, cx);
            return;
        }
        let part = date_order(self.binding.date_field_order())[selected];
        let Some(date) = self.forms.desktop_dates.get_mut(action) else {
            return;
        };
        let now = cx.background_executor().now();
        if date.selected != selected
            || date
                .typed_at
                .is_none_or(|last| now.duration_since(last) > Duration::from_secs(1))
        {
            date.typed.clear();
        }
        date.selected = selected;
        date.typed_at = Some(now);
        if replacement.is_empty() {
            date.parts[part] = None;
            date.typed.clear();
        }
        for character in replacement.chars().filter(char::is_ascii_digit) {
            let max_digits = if part == 0 { 6 } else { 2 };
            if date.typed.len() == max_digits {
                date.typed.clear();
            }
            date.typed.push(character);
            let maximum = match part {
                0 => 275760,
                1 => 12,
                _ => 31,
            };
            let mut number = date.typed.parse::<u32>().unwrap_or_default();
            if number > maximum {
                date.typed = character.to_string();
                number = character.to_digit(10).unwrap();
            }
            date.parts[part] = (number > 0).then_some(number);
        }
        let advance = part != 0
            && date.parts[part].is_some_and(|number| {
                date.typed.len() >= 2 || number > if part == 1 { 1 } else { 3 }
            });
        if advance && selected < 2 {
            date.selected += 1;
            date.typed.clear();
            date.typed_at = None;
        }
        self.commit_form_date_segments(action, w, cx);
        cx.notify();
    }
    fn form_date_pointer_up(
        &mut self,
        action: &str,
        event: &gpui_kit::MouseUpEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(date) = self.forms.desktop_dates.get(action) else {
            return;
        };
        let input = date.input.read(cx);
        if !input.focus_handle(cx).is_focused(w) || !input.input_bounds().contains(&event.position)
        {
            return;
        }
        let mut selected = 0;
        for index in 1..3 {
            let range = date_segment_range(date.parts, self.binding.date_field_order(), index);
            if input
                .range_to_bounds(&range)
                .is_some_and(|bounds| event.position.x >= bounds.left())
            {
                selected = index;
            }
        }
        let date = self.forms.desktop_dates.get_mut(action).unwrap();
        date.selected = selected;
        date.typed.clear();
        date.typed_at = None;
        self.select_form_date_segment(action, cx);
    }
    fn form_date_key(
        &mut self,
        action: &str,
        key: &gpui_kit::Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.presentation.is_touch()
            || (action.starts_with("a|0|") && self.response_disabled(cx))
        {
            return;
        }
        let Some(date) = self.forms.desktop_dates.get(action) else {
            return;
        };
        if !date.input.read(cx).focus_handle(cx).is_focused(w) {
            return;
        }
        if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            return;
        }
        let selected = date.selected;
        let part = date_order(self.binding.date_field_order())[selected];
        if key.key.len() == 1 && key.key.chars().all(|character| character.is_ascii_digit()) {
            self.edit_form_date_segment(action, selected, &key.key, w, cx);
        } else {
            let date = self.forms.desktop_dates.get_mut(action).unwrap();
            match key.key.as_str() {
                "left" => date.selected = selected.saturating_sub(1),
                "right" | "/" => date.selected = (selected + 1).min(2),
                "tab" => match (selected, key.modifiers.shift) {
                    (0, true) => w.focus_prev(cx),
                    (2, false) => w.focus_next(cx),
                    (_, true) => date.selected -= 1,
                    (_, false) => date.selected += 1,
                },
                "home" | "end" => {}
                "backspace" | "delete" => {
                    date.parts[part] = None;
                }
                "up" | "down" => {
                    let maximum = match part {
                        0 => 275760,
                        1 => 12,
                        _ => date.parts[0]
                            .zip(date.parts[1])
                            .and_then(|(year, month)| {
                                (28..=31).rev().find(|day| {
                                    complete_date([Some(year), Some(month), Some(*day)]).is_some()
                                })
                            })
                            .unwrap_or(31),
                    };
                    let missing = date.parts[part].is_none();
                    let current = date.parts[part].unwrap_or(1);
                    if current <= maximum {
                        date.parts[part] = Some(if missing {
                            if part == 0 {
                                date.today_year
                            } else if key.key == "up" {
                                1
                            } else {
                                maximum
                            }
                        } else if part == 0 {
                            if key.key == "up" {
                                (current + 1).min(maximum)
                            } else {
                                current.saturating_sub(1).max(1)
                            }
                        } else if key.key == "up" {
                            if current == maximum { 1 } else { current + 1 }
                        } else if current <= 1 {
                            maximum
                        } else {
                            current - 1
                        });
                    }
                }
                _ => return,
            }
            date.typed.clear();
            date.typed_at = None;
            if matches!(key.key.as_str(), "up" | "down" | "backspace" | "delete") {
                self.commit_form_date_segments(action, w, cx);
            } else {
                self.select_form_date_segment(action, cx);
            }
        }
        w.prevent_default();
        cx.stop_propagation();
    }
    fn ensure_form_date_input(
        &mut self,
        action: &str,
        value: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(date) = self.forms.desktop_dates.get_mut(action) {
            let order_changed = date.order != self.binding.date_field_order();
            date.order = self.binding.date_field_order();
            if date.accepted != value {
                date.parts = date_parts(value.as_deref());
                date.accepted = value;
                self.sync_form_date_input(action, w, cx);
            } else if order_changed {
                self.sync_form_date_input(action, w, cx);
            }
            return self.forms.desktop_dates[action].input.clone();
        }
        let parts = date_parts(value.as_deref());
        let caption = date_caption(parts, self.binding.date_field_order());
        let input = cx.new(|cx| InputState::new(w, cx).default_value(caption));
        let today = cx.new(|cx| FormCalendarState::new(w, cx));
        let today_year = today.read(cx).today().year() as u32;
        self.forms.desktop_dates.insert(
            action.into(),
            DesktopDate {
                input: input.clone(),
                order: self.binding.date_field_order(),
                today_year,
                parts,
                accepted: value,
                selected: 0,
                typed: String::new(),
                typed_at: None,
            },
        );
        let target = action.to_owned();
        let focus = cx.subscribe_in(&input, w, move |s, _, event, w, cx| {
            if matches!(event, InputEvent::Focus) {
                let date = s.forms.desktop_dates.get_mut(&target).unwrap();
                if w.last_input_was_keyboard() {
                    date.selected = if w.modifiers().shift { 2 } else { 0 };
                }
                date.typed.clear();
                date.typed_at = None;
                s.select_form_date_segment(&target, cx);
            }
        });
        let target = action.to_owned();
        let edits = cx.subscribe_in(&input, w, move |s, _, event: &InputEditsEvent, w, cx| {
            for (edit, after) in event.edits() {
                let Some(date) = s.forms.desktop_dates.get(&target) else {
                    return;
                };
                let selected = (0..3)
                    .rev()
                    .find(|part| {
                        edit.start_byte
                            >= date_segment_range(date.parts, s.binding.date_field_order(), *part)
                                .start
                    })
                    .unwrap_or(0);
                let replacement = after.slice(edit.start_byte..edit.new_end_byte).to_string();
                s.edit_form_date_segment(&target, selected, &replacement, w, cx);
            }
        });
        let target = action.to_owned();
        let owner = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, w, cx| {
            let _ = owner.update(cx, |s, cx| {
                s.form_date_key(&target, &event.keystroke, w, cx)
            });
        });
        self.forms.input_events.extend([focus, edits, keys]);
        input
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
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
                state.set_date(
                    Date::Single(value.clone().and_then(|v| v.parse().ok())),
                    w,
                    cx,
                );
                state
            });
            let target = action.clone();
            let event =
                cx.subscribe_in(&state, w, move |s, picker, event, w, cx| {
                    if target.starts_with("a|0|") && s.response_disabled(cx) {
                        let parts = target.split('|').collect::<Vec<_>>();
                        let value = s.forms.response.answers.get(parts[2]).and_then(|answer| {
                            match parts[3] {
                                "date" => answer.date.as_deref(),
                                "start" => answer.timeline_start.as_deref(),
                                "end" => answer.timeline_end.as_deref(),
                                _ => None,
                            }
                        });
                        let accepted = Date::Single(value.and_then(|value| value.parse().ok()));
                        picker.update(cx, |picker, cx| picker.set_date(accepted, w, cx));
                        return;
                    }
                    let DatePickerEvent::Change(date) = event;
                    let value = date
                        .start()
                        .map(|d| d.date().to_string())
                        .unwrap_or_default();
                    if let Some(field) = s.forms.desktop_dates.get_mut(&target) {
                        field.parts = date_parts(Some(&value));
                        field.accepted = (!value.is_empty()).then_some(value.clone());
                        field.typed.clear();
                        field.typed_at = None;
                    }
                    s.sync_form_date_input(&target, w, cx);
                    s.form_answer_value(&target, value, w, cx);
                });
            self.forms.input_events.push(event);
            self.forms
                .dates
                .insert(action.clone(), (state.clone(), bound));
            state
        };
        if self.presentation.is_touch() {
            let focus = state.read(cx).focus_handle(cx);
            let title = label.to_owned();
            let caption = date_caption(
                date_parts(value.as_deref()),
                self.binding.date_field_order(),
            );
            return div()
                .id(key(format!("form-date-{action}")))
                .test_support()
                .role(Role::Group)
                .aria_label(label.to_owned())
                .w_full()
                .min_h(px(44.))
                .child(
                    Button::new(key(format!("form-date-trigger-{action}")))
                        .track_focus(&focus)
                        .custom(ButtonCustomVariant::new(cx))
                        .accessibility_label(format!("{label}: {caption}"))
                        .w_full()
                        .h(px(44.))
                        .min_h(px(44.))
                        .max_h(px(44.))
                        .px(px(12.))
                        .py_0()
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(px(5.))
                        .disabled(disabled)
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .font_normal()
                                .text_size(px(14.))
                                .child(div().flex_1().min_w_0().text_left().child(caption))
                                .child(
                                    gpui_kit::component::Icon::new(IconName::Calendar)
                                        .size(rems(0.875)),
                                ),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.open_form_date_picker(
                                action.clone(),
                                title.clone(),
                                value.clone(),
                                focus.clone(),
                                w,
                                cx,
                            )
                        })),
                )
                .into_any_element();
        }
        let input = self.ensure_form_date_input(&action, value, w, cx);
        let pointer_action = action.clone();
        div()
            .id(key(format!("form-date-{action}")))
            .test_support()
            .role(Role::Group)
            .aria_label(label.to_owned())
            .w_full()
            .min_h(px(44.))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, event, w, cx| {
                    s.form_date_pointer_up(&pointer_action, event, w, cx)
                }),
            )
            .child(
                Input::new(&input)
                    .id(key(format!("form-date-input-{action}")))
                    .aria_label(label.to_owned())
                    .large()
                    .w_full()
                    .h(px(44.))
                    .min_h(px(44.))
                    .max_h(px(44.))
                    .disabled(disabled)
                    .suffix(
                        div().w(px(24.)).h(px(44.)).overflow_hidden().child(
                            DatePicker::new(&state)
                                .large()
                                .appearance(false)
                                .cleanable(false)
                                .w(px(44.))
                                .ml(px(-20.))
                                .h(px(44.))
                                .disabled(disabled),
                        ),
                    ),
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
            .pb(px(if medium { 8. } else { 12. }))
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
                                                    "Choose File"
                                                } else {
                                                    "Choose Files"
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
