use super::*;
use gpui_kit::base::TestTextExt;

fn card(title: &str) -> gpui_kit::Div {
    div().w_full().min_w_0().child(
        div()
            .text_size(px(22.))
            .font_semibold()
            .mb(px(22.))
            .child(title.to_owned()),
    )
}
impl ViewScreen {
    pub(super) fn open_form_editor(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        if !self.form_writable(cx) || self.forms.busy {
            return;
        }
        let Some(form) = self.accepted_form().cloned() else {
            return;
        };
        let dirty = self.forms.draft.is_some();
        let draft = self.forms.draft.clone().unwrap_or(FormDraft {
            form,
            revision: self.view.revision,
        });
        self.forms.files.clear();
        self.forms.result = None;
        self.clear_form_controls();
        self.forms.editor = Some(Editor {
            draft,
            dirty,
            section: Section::Edit,
            selected: "$name".into(),
            preview: false,
            review: false,
            answers: BTreeMap::new(),
            files: BTreeMap::new(),
        });
        cx.notify();
    }
    pub(super) fn edit_form(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Definition),
    ) {
        if self.forms.busy {
            return;
        }
        if let Some(e) = &mut self.forms.editor {
            change(&mut e.draft.form);
            e.dirty = true;
            self.forms.draft = Some(e.draft.clone());
            self.forms.selects.clear();
            self.forms.select_events.clear();
            self.persist_form(0, w, cx);
            cx.notify();
        }
    }
    pub(super) fn form_value(
        &mut self,
        action: &str,
        value: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.starts_with("a|") {
            self.form_answer_value(action, value, w, cx);
            return;
        }
        let parts = action.split('|').collect::<Vec<_>>();
        self.edit_form(w, cx, |f| match parts.as_slice() {
            ["q", id, field] => {
                if let Some(q) = f.questions.iter_mut().find(|q| q.column_id == *id) {
                    match *field {
                        "title" => q.title = value,
                        "description" => q.description = value,
                        _ => {}
                    }
                }
            }
            [field] => match *field {
                "title" => f.title = value,
                "description" => f.description = value,
                "submit" => f.submit_button_text = value,
                "success-title" => f.success_title = value,
                "success-message" => f.success_message = value,
                "accent" => f.accent_color = value,
                "background" => f.background_color = value,
                _ => {}
            },
            _ => {}
        });
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    pub(super) fn form_input(
        &mut self,
        action: String,
        label: &str,
        value: String,
        rows: usize,
        maximum: usize,
        disabled: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("form-input-{action}");
        let response = action.starts_with("a|");
        let mut field = div().min_w_0().w_full().flex().flex_col().gap(px(8.)).when(
            !action.starts_with("a|"),
            |field| {
                field
                    .mb(px(18.))
                    .child(div().font_medium().child(label.to_owned()))
            },
        );
        if rows > 1 {
            let state = if let Some(state) = self.forms.textareas.get(&action) {
                state.clone()
            } else {
                let state = cx.new(|cx| TextareaState::new(w, cx).rows(rows).default_value(value));
                let target = action.clone();
                let event = cx.subscribe_in(&state, w, move |s, input, event, w, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = input.read(cx).value().chars().take(maximum).collect();
                        s.form_value(&target, text, w, cx)
                    }
                });
                self.forms.input_events.push(event);
                self.forms.textareas.insert(action, state.clone());
                state
            };
            field = field.child(
                div().id(key(id)).test_support().child(
                    Textarea::new(&state)
                        .aria_label(label.to_owned())
                        .w_full()
                        .min_h(px(if response { 44. } else { 68. }))
                        .disabled(disabled),
                ),
            );
        } else {
            let state = if let Some(state) = self.forms.inputs.get(&action) {
                state.clone()
            } else {
                let state = cx.new(|cx| InputState::new(w, cx).default_value(value));
                let target = action.clone();
                let event = cx.subscribe_in(&state, w, move |s, input, event, w, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = input.read(cx).value().chars().take(maximum).collect();
                        s.form_value(&target, text, w, cx)
                    } else if target.starts_with("a|0|")
                        && matches!(
                            event,
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false
                            }
                        )
                    {
                        s.submit_form_response(w, cx);
                    }
                });
                self.forms.input_events.push(event);
                self.forms.inputs.insert(action, state.clone());
                state
            };
            field = field.child(
                Input::new(&state)
                    .id(key(id))
                    .aria_label(label.to_owned())
                    .w_full()
                    .min_h(px(if response { 44. } else { 39. }))
                    .max_h(px(if response { 44. } else { 39. }))
                    .disabled(disabled),
            );
        }
        field.into_any_element()
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    pub(super) fn form_select(
        &mut self,
        action: String,
        label: &str,
        options: Vec<(String, String)>,
        selected: String,
        disabled: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let response = action.starts_with("a|");
        let options: Vec<Choice> = options
            .into_iter()
            .map(|(id, title)| Choice {
                id,
                title: title.into(),
            })
            .collect();
        let state = if let Some(state) = self.forms.selects.get(&action) {
            state.clone()
        } else {
            let index = options
                .iter()
                .position(|c| c.id == selected)
                .map(IndexPath::new);
            let state = cx.new(|cx| SelectState::new(options, index, w, cx));
            let target = action.clone();
            let event = cx.subscribe_in(&state, w, move |s, _, event, w, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    s.form_choice(&target, value.clone(), w, cx)
                }
            });
            self.forms.select_events.push(event);
            self.forms.selects.insert(action.clone(), state.clone());
            state
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(!response, |field| {
                field.mb(px(18.)).when(!label.is_empty(), |field| {
                    field.child(div().font_medium().child(label.to_owned()))
                })
            })
            .child(
                Select::new(&state)
                    .id(key(format!("form-select-{action}")))
                    .accessibility_label(label.to_owned())
                    .w_full()
                    .min_h(px(if response { 44. } else { 39. }))
                    .max_h(px(if response { 44. } else { 39. }))
                    .disabled(disabled),
            )
            .into_any_element()
    }
    pub(super) fn form_choice(
        &mut self,
        action: &str,
        value: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.starts_with("a|") {
            self.form_answer_value(action, value, w, cx);
            return;
        }
        if action == "add-column" {
            let Some(c) = self
                .columns
                .iter()
                .find(|c| c.id.to_string() == value)
                .cloned()
            else {
                return;
            };
            let id = c.id.to_string();
            self.edit_form(w, cx, |f| {
                let mut q = Question::default();
                q.column_id = id.clone();
                q.title = c.title;
                q.kind = if c.kind == ColumnKind::Files {
                    QuestionKind::Files
                } else {
                    QuestionKind::Column
                };
                f.questions.push(q)
            });
            if let Some(e) = &mut self.forms.editor {
                e.selected = id;
            }
            self.forms.selects.remove("add-column");
            cx.notify();
            return;
        }
        let selected = self
            .forms
            .editor
            .as_ref()
            .map(|e| e.selected.clone())
            .unwrap_or_default();
        if action == "condition" {
            let first = choices(&self.columns, &value).first().map(|v| v.0.clone());
            self.edit_form(w, cx, |f| {
                if let Some(q) = f.questions.iter_mut().find(|q| q.column_id == selected) {
                    q.show_when = first.map(|id| {
                        let mut condition = BoardFormCondition::default();
                        condition.column_id = value;
                        condition.values = vec![id];
                        condition
                    })
                }
            });
            return;
        }
        self.edit_form(w, cx, |f| match action {
            "alignment" => {
                f.header_alignment = match value.as_str() {
                    "center" => Alignment::Center,
                    "right" => Alignment::Right,
                    _ => Alignment::Left,
                }
            }
            "destination" => f.destination_group_id = value,
            _ => {}
        })
    }
    pub(super) fn form_color(
        &mut self,
        field: &str,
        title: &str,
        value: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = if let Some(state) = self.forms.colors.get(field) {
            state.clone()
        } else {
            let state = cx.new(|cx| {
                ColorPickerState::new(w, cx).default_value(color(value, cx.theme().primary))
            });
            let action = field.to_owned();
            let event = cx.subscribe_in(&state, w, move |s, _, event, w, cx| {
                if let ColorPickerEvent::Change(Some(value)) = event {
                    let rgb = gpui_kit::Rgba::from(*value);
                    s.form_value(
                        &action,
                        format!(
                            "#{:02x}{:02x}{:02x}",
                            (rgb.r * 255.).round() as u8,
                            (rgb.g * 255.).round() as u8,
                            (rgb.b * 255.).round() as u8,
                        ),
                        w,
                        cx,
                    )
                }
            });
            self.forms.input_events.push(event);
            self.forms.colors.insert(field.into(), state.clone());
            state
        };
        div()
            .mb(px(18.))
            .child(div().mb_2().font_medium().child(title.to_owned()))
            .child(div().w(px(90.)).h(px(40.)).child(if self.forms.busy {
                button(key(format!("form-color-{field}")), value.to_owned())
                    .disabled(true)
                    .into_any_element()
            } else {
                ColorPicker::new(&state)
                    .accessibility_label(title.to_owned())
                    .into_any_element()
            }))
            .into_any_element()
    }
    pub(super) fn discard_form_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.accepted_form().cloned() else {
            return;
        };
        if let Some(e) = &mut self.forms.editor {
            e.draft = FormDraft {
                form,
                revision: self.view.revision,
            };
            e.dirty = false;
            e.review = false;
        }
        self.forms.draft = None;
        self.forms.editor_error = None;
        self.clear_form_controls();
        self.persist_form(0, w, cx);
        cx.notify();
    }
    pub(super) fn save_form_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &self.forms.editor else { return };
        if self.forms.busy || !e.dirty || e.draft.revision != self.view.revision {
            return;
        }
        let snapshot = e.draft.clone();
        let mut settings = self.view.settings.clone().unwrap_or_default();
        settings.form = Some(snapshot.form.clone());
        let input = SaveVisualView::new(
            self.view.id,
            self.view.name.clone(),
            snapshot.revision,
            ViewKind::Form,
            settings,
        );
        let (binding, board) = (self.binding.clone(), self.board);
        self.forms.busy = true;
        self.forms.editor_error = None;
        self.forms.request = Some(cx.spawn_in(w, async move |screen, cx| {
            let result =
                session::save_board_form(&binding, board, &input, cx.background_executor()).await;
            let _ = screen.update_in(cx, |s, w, cx| {
                s.forms.busy = false;
                s.forms.request = None;
                match result {
                    Ok(saved) => {
                        s.reconcile_form(saved, w, cx);
                        s.forms.draft = None;
                        if let Some(form) = s.accepted_form().cloned()
                            && let Some(e) = &mut s.forms.editor
                        {
                            e.draft = FormDraft {
                                form,
                                revision: s.view.revision,
                            };
                            e.dirty = false;
                        }
                        s.persist_form(0, w, cx);
                    }
                    Err(error) => {
                        s.forms.editor_error = Some(error.message().into());
                        s.read_form(w, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn form_summary(&self, form: &Definition, cx: &App) -> AnyElement {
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
            .unwrap_or("Unavailable group".into());
        div()
            .child(div().font_bold().child(form.title.clone()))
            .child(div().my_3().child(form.description.clone()))
            .child(format!(
                "Answers: {group} · {}",
                if form.accept_responses {
                    "Accepting responses"
                } else {
                    "Closed"
                }
            ))
            .children(form.questions.iter().enumerate().map(|(i, q)| {
                div().mt_2().child(format!(
                    "{}. {}{}{}{}",
                    i + 1,
                    q.title,
                    if q.required { " · Required" } else { "" },
                    if !q.visible { " · Hidden" } else { "" },
                    if q.show_when.is_some() {
                        " · Conditional"
                    } else {
                        ""
                    }
                ))
            }))
            .into_any_element()
    }
    pub(super) fn render_form_editor(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let e = self.forms.editor.as_ref().unwrap();
        let form = e.draft.form.clone();
        let revision = e.draft.revision;
        let section = e.section;
        let selected = e.selected.clone();
        let preview = e.preview;
        let dirty = e.dirty;
        let review = e.review;
        let busy = self.forms.busy;
        let compact = w.viewport_size().width <= px(600.);
        let tabs = TabBar::new("form-editor-tabs")
            .underline()
            .selected_index(if preview {
                usize::MAX
            } else {
                match section {
                    Section::Edit => 0,
                    Section::Design => 1,
                    Section::Settings => 2,
                }
            })
            .children(["Edit", "Design", "Settings"].map(|label| Tab::new().label(label)))
            .on_click(cx.listener(|s, index, _, cx| {
                if let Some(e) = &mut s.forms.editor {
                    e.section = match *index {
                        1 => Section::Design,
                        2 => Section::Settings,
                        _ => Section::Edit,
                    };
                    e.preview = false;
                }
                cx.notify();
            }));
        let mut toolbar = div()
            .id("form-editor-toolbar")
            .test_support()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .min_h(px(56.))
            .px(px(if compact { 14. } else { 24. }))
            .py(px(8.))
            .bg(cx.theme().background)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                button("form-back", "← Back to view")
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(px(4.))
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.close_form_editor(cx);
                    })),
            )
            .when(!compact, |r| r.child(div().mx_auto().child(tabs)))
            .child(
                button(
                    "form-preview",
                    if preview {
                        "Return to editor"
                    } else {
                        "Preview"
                    },
                )
                .border_1()
                .border_color(cx.theme().border)
                .rounded(px(4.))
                .selected(preview)
                .on_click(cx.listener(|s, _, _, cx| {
                    if let Some(e) = &mut s.forms.editor {
                        e.preview = !e.preview;
                    }
                    cx.notify();
                })),
            )
            .child(
                button("form-save", if busy { "Saving…" } else { "Save form" })
                    .primary()
                    .disabled(busy || !dirty || revision != self.view.revision)
                    .on_click(cx.listener(|s, _, w, cx| s.save_form_editor(w, cx))),
            );
        if compact {
            toolbar = toolbar.child(
                div().w_full().flex().justify_center().child(
                    TabBar::new("form-editor-tabs-mobile")
                        .underline()
                        .selected_index(if preview {
                            usize::MAX
                        } else {
                            match section {
                                Section::Edit => 0,
                                Section::Design => 1,
                                Section::Settings => 2,
                            }
                        })
                        .children(
                            ["Edit", "Design", "Settings"].map(|label| Tab::new().label(label)),
                        )
                        .on_click(cx.listener(|s, index, _, cx| {
                            if let Some(e) = &mut s.forms.editor {
                                e.section = match *index {
                                    1 => Section::Design,
                                    2 => Section::Settings,
                                    _ => Section::Edit,
                                };
                                e.preview = false;
                            }
                            cx.notify();
                        })),
                ),
            );
        }
        let pinned = self.owner.upgrade().map_or(px(0.), |owner| {
            (-owner.read(cx).scroll.offset().y).max(px(0.))
        });
        toolbar = toolbar.relative().top(pinned).block_mouse_except_scroll();
        let mut body = div()
            .id("form-editor")
            .test_support()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(gpui_kit::deferred(toolbar).with_priority(1));
        if let Some(error) = self.forms.editor_error.clone() {
            body = body.child(
                div()
                    .id("form-editor-error")
                    .role(Role::Alert)
                    .p_3()
                    .text_color(cx.theme().danger)
                    .child(error),
            );
        }
        if !form.import_issues.is_empty() {
            body=body.child(div().p_6().bg(crate::theme::map_palette(cx).notice_background).child(div().font_bold().child("Review imported form settings")).children(form.import_issues.iter().map(|i|div().my_2().child(i.clone()))).child("Responses remain blocked until these settings have been reviewed and repaired.").child(button("form-review-import","I have reviewed and resolved these issues").disabled(busy).on_click(cx.listener(|s,_,w,cx|s.edit_form(w,cx,|f|f.import_issues.clear())))));
        }
        if revision != self.view.revision {
            let mut notice = div()
                .id("form-revision-conflict")
                .test_support()
                .p_4()
                .bg(cx.theme().muted)
                .child(format!(
                    "This form changed after your draft started. Your draft uses revision {revision}; the latest saved revision is {}.",
                    self.view.revision
                ))
                .child(
                    button(
                        "form-review-latest",
                        if review {
                            "Hide latest form"
                        } else {
                            "Review latest form"
                        },
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(e) = &mut s.forms.editor {
                            e.review = !e.review;
                        }
                        cx.notify();
                    })),
                );
            if review {
                let latest = self.accepted_form().unwrap();
                notice = notice
                    .child(
                        div()
                            .flex()
                            .when(compact, |r| r.flex_col())
                            .gap(px(18.))
                            .child(
                                div()
                                    .flex_1()
                                    .p_4()
                                    .bg(cx.theme().background)
                                    .child(div().font_bold().mb_3().child("Latest saved form"))
                                    .child(self.form_summary(latest, cx)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .p_4()
                                    .bg(cx.theme().background)
                                    .child(div().font_bold().mb_3().child("Your retained draft"))
                                    .child(self.form_summary(&form, cx)),
                            ),
                    )
                    .child(
                        button(
                            "form-adopt-revision",
                            "Use latest revision and keep my draft",
                        )
                        .on_click(cx.listener(|s, _, w, cx| {
                            let revision = s.view.revision;
                            if let Some(e) = &mut s.forms.editor {
                                e.draft.revision = revision;
                                e.review = false;
                                s.forms.draft = Some(e.draft.clone());
                            }
                            s.forms.editor_error = None;
                            s.persist_form(0, w, cx);
                            cx.notify();
                        })),
                    )
                    .child("Saving will replace the saved form with this retained draft.");
            }
            body = body.child(notice);
        }
        if preview {
            return body
                .child(
                    div()
                        .id("form-preview-background")
                        .test_support()
                        .pt(px(if compact { 24. } else { 40. }))
                        .px(px(if compact { 14. } else { 24. }))
                        .pb(px(if compact { 48. } else { 72. }))
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .id("form-preview-notice")
                                .test_support()
                                .role(Role::Status)
                                .aria_label("Preview · responses entered here are not submitted.")
                                .w_full()
                                .max_w(px(720.))
                                .mx_auto()
                                .mb_5()
                                .min_h(px(40.))
                                .px(px(18.))
                                .py(px(10.))
                                .border_1()
                                .border_color(cx.theme().border)
                                .rounded(px(6.))
                                .text_center()
                                .text_color(cx.theme().muted_foreground)
                                .bg(cx.theme().background)
                                .child("Preview · responses entered here are not submitted."),
                        )
                        .child(self.render_form_canvas(&form, true, false, w, cx)),
                )
                .into_any_element();
        }
        let mut outline = div()
            .id("form-outline")
            .test_support()
            .bg(cx.theme().background)
            .flex_none()
            .p(px(if compact { 10. } else { 24. }))
            .when(!compact, |r| {
                r.w(px(if w.viewport_size().width <= px(900.) {
                    190.
                } else {
                    238.
                }))
                .border_r_1()
                .border_color(cx.theme().border)
            })
            .when(compact, |r| {
                r.flex()
                    .items_center()
                    .gap_2()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.forms.outline_scroll)
            });
        if !compact {
            outline = outline.child(div().text_size(px(15.)).font_bold().mb_4().child("Content"));
        }
        let entries =
            std::iter::once(("$header".to_owned(), "Form title & description".to_owned())).chain(
                form.questions.iter().enumerate().map(|(i, q)| {
                    (
                        q.column_id.clone(),
                        format!(
                            "{}. {}{}{}{}",
                            i + 1,
                            q.title,
                            if q.required { " *" } else { "" },
                            if !q.visible { " · Hidden" } else { "" },
                            if q.show_when.is_some() {
                                " · Logic"
                            } else {
                                ""
                            }
                        ),
                    )
                }),
            );
        for (id, title) in entries {
            let active = selected == id;
            outline = outline.child(
                Button::new(key(format!("form-outline-{id}")))
                    .accessibility_label(title.clone())
                    .ghost()
                    .h_auto()
                    .min_h(px(0.))
                    .p(px(10.))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_left()
                            .whitespace_normal()
                            .text_size(px(if compact { 12. } else { 14. }))
                            .line_height(gpui_kit::relative(1.2))
                            .child(title.clone().test_text(title)),
                    )
                    .selected(active)
                    .my(px(3.))
                    .when(compact, |b| b.w(px(150.)).flex_none())
                    .when(!compact, |b| b.w_full())
                    .justify_start()
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(e) = &mut s.forms.editor {
                            e.selected = id.clone();
                            e.section = Section::Edit;
                        }
                        s.forms.selects.remove("condition");
                        cx.notify();
                    })),
            );
        }
        if !compact {
            outline = outline.child(
                div()
                    .my(px(18.))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} visible questions",
                        form.questions.iter().filter(|q| q.visible).count()
                    )),
            );
        }
        let mut content = div()
            .w_full()
            .min_w_0()
            .max_w(px(900.))
            .mx_auto()
            .p(px(if compact {
                16.
            } else if w.viewport_size().width <= px(900.) {
                20.
            } else {
                36.
            }))
            .pt(px(if compact {
                16.
            } else if w.viewport_size().width <= px(900.) {
                20.
            } else {
                28.
            }))
            .pb(px(if compact {
                16.
            } else if w.viewport_size().width <= px(900.) {
                20.
            } else {
                60.
            }));
        let border = cx.theme().border;
        let background = cx.theme().background;
        let style = |card: gpui_kit::Div| {
            card.p(px(if compact { 18. } else { 24. }))
                .mb(px(18.))
                .rounded(px(8.))
                .border_1()
                .border_color(border)
                .bg(background)
        };
        match section {
            Section::Edit => {
                content = content.child(
                    style(card("Form title & description"))
                        .child(self.form_input(
                            "title".into(),
                            "Title",
                            form.title.clone(),
                            1,
                            240,
                            busy,
                            w,
                            cx,
                        ))
                        .child(self.form_input(
                            "description".into(),
                            "Description",
                            form.description.clone(),
                            3,
                            4000,
                            busy,
                            w,
                            cx,
                        )),
                );
                if let Some(index) = form.questions.iter().position(|q| q.column_id == selected) {
                    let q = form.questions[index].clone();
                    let kind = if selected == "$name" {
                        "Item name".into()
                    } else {
                        match q.kind {
                            QuestionKind::Files => "File upload".into(),
                            QuestionKind::Signature => "Signature".into(),
                            _ => self
                                .columns
                                .iter()
                                .find(|c| c.id.to_string() == selected)
                                .map_or("Unavailable column".into(), |c| format!("{:?}", c.kind)),
                        }
                    };
                    let mut panel = style(div())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .mb(px(18.))
                                .text_size(px(13.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("Question {} · {kind}", index + 1))
                                .child(
                                    div().flex().gap_1().children(
                                        [
                                            (-1isize, "↑", "Move question up"),
                                            (1, "↓", "Move question down"),
                                        ]
                                        .map(
                                            |(delta, label, aria)| {
                                                button(key(format!("form-move-{delta}")), label)
                                                    .accessibility_label(aria)
                                                    .min_h(px(0.))
                                                    .px(px(12.))
                                                    .py(px(6.))
                                                    .border_1()
                                                    .border_color(cx.theme().border)
                                                    .disabled(
                                                        busy || (delta < 0 && index == 0)
                                                            || (delta > 0
                                                                && index + 1
                                                                    == form.questions.len()),
                                                    )
                                                    .on_click(cx.listener(move |s, _, w, cx| {
                                                        s.edit_form(w, cx, |f| {
                                                            f.questions.swap(
                                                                index,
                                                                (index as isize + delta) as usize,
                                                            )
                                                        })
                                                    }))
                                            },
                                        ),
                                    ),
                                ),
                        )
                        .child(self.form_input(
                            format!("q|{selected}|title"),
                            "Question title",
                            q.title.clone(),
                            1,
                            240,
                            busy,
                            w,
                            cx,
                        ))
                        .child(self.form_input(
                            format!("q|{selected}|description"),
                            "Help text",
                            q.description.clone(),
                            2,
                            2000,
                            busy,
                            w,
                            cx,
                        ));
                    let required_id = selected.clone();
                    let visible_id = selected.clone();
                    panel = panel.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(24.))
                            .my(px(20.))
                            .child(
                                Checkbox::new("form-question-required")
                                    .label("Required")
                                    .checked(q.required)
                                    .disabled(busy || selected == "$name")
                                    .on_click(cx.listener(move |s, checked, w, cx| {
                                        s.edit_form(w, cx, |f| {
                                            if let Some(q) = f
                                                .questions
                                                .iter_mut()
                                                .find(|q| q.column_id == required_id)
                                            {
                                                q.required = *checked
                                            }
                                        })
                                    })),
                            )
                            .child(
                                Checkbox::new("form-question-visible")
                                    .label("Show question")
                                    .checked(q.visible)
                                    .disabled(busy || selected == "$name")
                                    .on_click(cx.listener(move |s, checked, w, cx| {
                                        s.edit_form(w, cx, |f| {
                                            if let Some(q) = f
                                                .questions
                                                .iter_mut()
                                                .find(|q| q.column_id == visible_id)
                                            {
                                                q.visible = *checked
                                            }
                                        })
                                    })),
                            ),
                    );
                    if selected != "$name" {
                        let sources = std::iter::once((String::new(), "Always".into()))
                            .chain(
                                form.questions[..index]
                                    .iter()
                                    .filter(|q| {
                                        q.visible
                                            && !choices(&self.columns, &q.column_id).is_empty()
                                    })
                                    .map(|q| (q.column_id.clone(), format!("When {}", q.title))),
                            )
                            .collect();
                        panel = panel.child(
                            div()
                                .pt_5()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .child(
                                    self.form_select(
                                        "condition".into(),
                                        "Show this question",
                                        sources,
                                        q.show_when
                                            .as_ref()
                                            .map_or(String::new(), |c| c.column_id.clone()),
                                        busy,
                                        w,
                                        cx,
                                    ),
                                ),
                        );
                        if let Some(condition) = q.show_when {
                            let values = condition.values.clone();
                            let id = selected.clone();
                            let list = choices(&self.columns, &condition.column_id);
                            panel = panel
                                .child(div().mb_2().font_medium().child("Is any of"))
                                .child(self.form_multi(
                                    "form-condition-values",
                                    list,
                                    values,
                                    busy,
                                    move |s, value, w, cx| {
                                        let id = id.clone();
                                        s.edit_form(w, cx, |f| {
                                            if let Some(c) = f
                                                .questions
                                                .iter_mut()
                                                .find(|q| q.column_id == id)
                                                .and_then(|q| q.show_when.as_mut())
                                            {
                                                if c.values.contains(&value) {
                                                    c.values.retain(|v| v != &value)
                                                } else {
                                                    c.values.push(value)
                                                }
                                            }
                                        })
                                    },
                                    cx,
                                ));
                        }
                        let id = selected.clone();
                        panel = panel.child(
                            button("form-remove-question", "Remove question from form")
                                .text_color(cx.theme().danger)
                                .disabled(busy)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    let id = id.clone();
                                    s.edit_form(w, cx, |f| {
                                        f.questions.retain(|q| q.column_id != id)
                                    });
                                    if let Some(e) = &mut s.forms.editor {
                                        e.selected = "$name".into();
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    content = content.child(panel);
                }
                let missing = std::iter::once((String::new(), "Choose a column…".into()))
                    .chain(
                        self.columns
                            .iter()
                            .filter(|c| {
                                supports(c)
                                    && !form
                                        .questions
                                        .iter()
                                        .any(|q| q.column_id == c.id.to_string())
                            })
                            .map(|c| (c.id.to_string(), c.title.clone())),
                    )
                    .collect();
                let mut add=style(card("Add a question")).child(self.form_select("add-column".into(),"Board column",missing,String::new(),busy,w,cx)).child(div().my_4().text_color(cx.theme().muted_foreground).line_height(gpui_kit::relative(1.5)).child("Text, status, dropdown, people, date, timeline, checkbox, number and Files columns are supported. Board Files questions save to that column; extra file and signature questions save to the item's Files panel."));
                add = add
                    .child(
                        div().flex().gap(px(10.)).children(
                            [
                                (QuestionKind::Files, "File upload"),
                                (QuestionKind::Signature, "Signature"),
                            ]
                            .map(|(kind, title)| {
                                button(key(format!("form-add-{title}")), title)
                                    .icon(IconName::Plus)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .min_h(px(0.))
                                    .px(px(12.))
                                    .py(px(8.))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        let id = format!(
                                            "${}:{}",
                                            if kind == QuestionKind::Files {
                                                "files"
                                            } else {
                                                "signature"
                                            },
                                            Uuid::new_v4()
                                        );
                                        let mut q = Question::default();
                                        q.column_id = id.clone();
                                        q.title = title.into();
                                        q.kind = kind;
                                        s.edit_form(w, cx, |f| f.questions.push(q));
                                        if let Some(e) = &mut s.forms.editor {
                                            e.selected = id;
                                        }
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                    .child(
                        div().my_4().text_color(cx.theme().muted_foreground).child(
                            "Connect boards and read-only columns are unavailable in forms.",
                        ),
                    );
                content = content.child(add);
            }
            Section::Design => {
                content = content.child(
                    style(card("Design"))
                        .child(self.form_color("accent", "Color theme", &form.accent_color, w, cx))
                        .child(self.form_color(
                            "background",
                            "Background",
                            &form.background_color,
                            w,
                            cx,
                        ))
                        .child(
                            self.form_select(
                                "alignment".into(),
                                "Title alignment",
                                vec![
                                    ("left".into(), "Left".into()),
                                    ("center".into(), "Center".into()),
                                    ("right".into(), "Right".into()),
                                ],
                                match form.header_alignment {
                                    Alignment::Left => "left",
                                    Alignment::Center => "center",
                                    Alignment::Right => "right",
                                }
                                .into(),
                                busy,
                                w,
                                cx,
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .mt(px(24.))
                                .pt(px(20.))
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .children(
                                    [
                                        "Logo & header · unavailable",
                                        "Custom font · unavailable",
                                        "Progress bar · unavailable",
                                        "Branding · unavailable",
                                    ]
                                    .map(|t| {
                                        Button::new(key(t))
                                            .accessibility_label(t)
                                            .ghost()
                                            .h_auto()
                                            .min_h(px(0.))
                                            .px(px(10.))
                                            .py(px(8.))
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .disabled(true)
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .line_height(gpui_kit::relative(1.2))
                                                    .child(t),
                                            )
                                    }),
                                ),
                        ),
                );
            }
            Section::Settings => {
                let groups = std::iter::once((String::new(), "Choose a group…".into()))
                    .chain(self.owner.upgrade().map_or_else(Vec::new, |o| {
                        o.read(cx)
                            .read
                            .groups()
                            .iter()
                            .map(|g| (g.id().to_owned(), g.name().to_owned()))
                            .collect()
                    }))
                    .collect();
                content=content.child(style(card("Settings")).child(self.form_select("destination".into(),"Group for answers",groups,form.destination_group_id.clone(),busy,w,cx))
                    .child(
                        Checkbox::new("form-accept-responses")
                            .mb(px(18.))
                            .label("Allow creating items via form")
                            .checked(form.accept_responses)
                            .disabled(busy)
                            .on_click(cx.listener(|s, value, w, cx| {
                                s.edit_form(w, cx, |f| f.accept_responses = *value)
                            })),
                    )
                    .child(self.form_input("submit".into(),"Submit button text",form.submit_button_text.clone(),1,80,busy,w,cx)).child(self.form_input("success-title".into(),"Success title",form.success_title.clone(),1,240,busy,w,cx)).child(self.form_input("success-message".into(),"Success message",form.success_message.clone(),3,4000,busy,w,cx))
                    .child(Checkbox::new("form-submit-again").mb(px(18.)).label("Submit multiple forms").checked(form.submit_again==SubmitAgain::Button).disabled(busy).on_click(cx.listener(|s,value,w,cx|s.edit_form(w,cx,|f|f.submit_again=if *value{SubmitAgain::Button}else{SubmitAgain::None}))))
                    .child(div().my_4().text_color(cx.theme().muted_foreground).line_height(gpui_kit::relative(1.5)).child("Each response creates an item on this board using the respondent’s signed-in Boardcraft account. Sharing this link won’t change who has access."))
                    .child(div().flex().flex_wrap().gap_2().mt(px(24.)).pt(px(20.)).border_t_1().border_color(cx.theme().border).children(["Anonymous form · unavailable","reCAPTCHA · unavailable","Response limit · unavailable","Schedule close date · unavailable","Redirect after submission · unavailable","Translation · unavailable"].map(|t|Button::new(key(t)).accessibility_label(t).ghost().h_auto().min_h(px(0.)).px(px(10.)).py(px(8.)).border_1().border_color(cx.theme().border).disabled(true).child(div().text_size(px(12.)).line_height(gpui_kit::relative(1.2)).child(t))))));
            }
        }
        content = content.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_size(px(13.))
                .text_color(cx.theme().muted_foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(if dirty {
                            "Unsaved changes · draft retained in this browser"
                        } else {
                            "All changes saved"
                        }),
                )
                .child(
                    button("form-discard-draft", "Discard draft")
                        .flex_shrink_0()
                        .px(px(12.))
                        .py(px(8.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .disabled(busy || !dirty)
                        .on_click(cx.listener(|s, _, w, cx| s.discard_form_editor(w, cx))),
                ),
        );
        body.child(
            div()
                .w_full()
                .min_w_0()
                .min_h(px(540.))
                .bg(cx.theme().muted)
                .flex()
                .when(compact, |r| r.flex_col())
                .child(outline)
                .child(content),
        )
        .into_any_element()
    }
    pub(super) fn form_multi(
        &self,
        id: &str,
        options: Vec<(String, String)>,
        values: Vec<String>,
        disabled: bool,
        change: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let change = Rc::new(change);
        div()
            .id(key(id))
            .test_support()
            .h(px(if id == "form-condition-values" {
                112.
            } else {
                104.
            }))
            .min_h(px(if id == "form-condition-values" {
                112.
            } else {
                104.
            }))
            .max_h(px(if id == "form-condition-values" {
                112.
            } else {
                104.
            }))
            .overflow_y_scroll()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(5.))
            .px(px(12.))
            .py(px(10.))
            .children(options.into_iter().map(|(value, title)| {
                let selected = values.contains(&value);
                let change = change.clone();
                Button::new(key(format!("{id}-{value}")))
                    .accessibility_label(title.clone())
                    .ghost()
                    .h(px(20.))
                    .min_h(px(20.))
                    .p_0()
                    .rounded(px(0.))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_left()
                            .text_size(px(14.))
                            .line_height(gpui_kit::relative(1.2))
                            .child(title.clone().test_text(title)),
                    )
                    .w_full()
                    .justify_start()
                    .selected(selected)
                    .toggled(selected)
                    .disabled(disabled)
                    .on_click(cx.listener(move |s, _, w, cx| change(s, value.clone(), w, cx)))
            }))
            .into_any_element()
    }
}
