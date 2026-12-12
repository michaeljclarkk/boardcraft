use super::*;
use futures::FutureExt;
use gpui_kit::{TestAppContext, test::TestWindowExt};
use serde_json::json;
use std::cell::RefCell;

fn definition() -> Definition {
    let mut f = Definition::default();
    f.title = "Venue form".into();
    let mut name = Question::default();
    name.column_id = "$name".into();
    name.title = "Name".into();
    name.required = true;
    let mut gate = Question::default();
    gate.column_id = Uuid::from_u128(500).to_string();
    gate.title = "Confirm".into();
    f.questions = vec![name, gate];
    f
}
fn saved(form: Definition) -> SavedView {
    serde_json::from_value(json!({"id":Uuid::from_u128(908),"name":"Form","filter":"","shared":false,"owner":Uuid::from_u128(1),"filters":{},"kind":"form","settings":{"form":form},"issues":[],"revision":1})).unwrap()
}
fn mount(
    table: &Entity<Table>,
    view: SavedView,
    w: &mut Window,
    cx: &mut App,
) -> Entity<ViewScreen> {
    table.update(cx, |t, cx| {
        let mut schema = crate::groups::columns::tests::snapshot(160);
        schema.columns.truncate(1);
        schema.columns[0].kind = ColumnKind::Checkbox;
        t.columns.accepted = Some(schema);
        t.mount_saved_view(&view, None, None, w, cx)
    });
    let screen = table.read(cx).map_view.clone().unwrap();
    screen.update(cx, |s, cx| {
        s.request = None;
        s.loading = false;
        cx.notify();
    });
    screen
}
#[test]
fn forms_condition_chain_retains_hidden_answers_and_uses_only_earlier_visible_sources() {
    let mut f = definition();
    let gate = f.questions[1].column_id.clone();
    let mut q = Question::default();
    q.column_id = "dependent".into();
    q.title = "Capacity".into();
    q.required = true;
    let mut condition = BoardFormCondition::default();
    condition.column_id = gate.clone();
    condition.values = vec!["true".into()];
    q.show_when = Some(condition);
    f.questions.push(q);
    let mut answers = BTreeMap::new();
    let mut a = Answer::new(gate.clone());
    a.checked = Some(true);
    answers.insert(gate.clone(), a);
    let mut retained = Answer::new("dependent".into());
    retained.number_text = Some("42".into());
    answers.insert("dependent".into(), retained);
    assert_eq!(visible(&f, &answers).len(), 3);
    answers.get_mut(&gate).unwrap().checked = Some(false);
    assert_eq!(visible(&f, &answers).len(), 2);
    assert_eq!(answers["dependent"].number_text.as_deref(), Some("42"));
    f.questions[1].visible = false;
    answers.get_mut(&gate).unwrap().checked = Some(true);
    assert_eq!(visible(&f, &answers).len(), 1);
}
#[gpui_kit::test]
fn forms_editor_retains_typed_draft_across_peer_revision_preview_and_remount(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(window, gpui_kit::size(px(1400.), px(900.)));
    cx.update_window(window, |_, w, cx| {
        let mut form = definition();
        let mut q = Question::default();
        q.column_id = format!("$files:{}", Uuid::from_u128(910));
        q.title = "Conditional attachment".into();
        q.kind = QuestionKind::Files;
        let mut condition = BoardFormCondition::default();
        condition.column_id = Uuid::from_u128(500).to_string();
        condition.values = vec!["true".into()];
        q.show_when = Some(condition);
        form.questions.push(q);
        mount(&table, saved(form), w, cx);
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("form-edit", cx);
        w.render_frame(cx);
        table.update(cx, |table, cx| table.reload(w, cx));
        let screen = table.read(cx).map_view.clone().unwrap();
        screen.update(cx, |s, cx| {
            s.forms.editor.as_mut().unwrap().section = Section::Design;
            cx.notify();
        });
        w.render_frame(cx);
        let mut pristine = screen.read(cx).view.clone();
        pristine.revision = 2;
        let form = pristine.settings.as_mut().unwrap().form.as_mut().unwrap();
        form.description = "Pristine peer description".into();
        form.accent_color = "#123456".into();
        screen.update(cx, |s, cx| s.reconcile_form(pristine, w, cx));
        w.render_frame(cx);
        assert_eq!(
            screen.read(cx).forms.colors["accent"].read(cx).value(),
            Some(Hsla::parse_hex("#123456").unwrap())
        );
        let picker = screen.read(cx).forms.colors["accent"].clone();
        picker.update(cx, |picker, cx| {
            picker.commit_hex("#123456", w, cx).unwrap();
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        assert_eq!(
            screen
                .read(cx)
                .forms
                .editor
                .as_ref()
                .unwrap()
                .draft
                .form
                .accent_color,
            "#123456"
        );
        screen.update(cx, |s, cx| {
            s.forms.editor.as_mut().unwrap().section = Section::Edit;
            cx.notify();
        });
        w.render_frame(cx);
        assert_eq!(
            screen.read(cx).forms.textareas["description"]
                .read(cx)
                .value()
                .as_ref(),
            "Pristine peer description"
        );
        w.click(format!("form-outline-$files:{}", Uuid::from_u128(910)), cx);
        w.render_frame(cx);
        assert_eq!(
            screen.read(cx).forms.selects["condition"]
                .read(cx)
                .selected_value()
                .as_deref()
                .map(String::as_str),
            Some(Uuid::from_u128(500).to_string().as_str())
        );
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
            cx,
        );
        w.click("form-add-File upload", cx);
        w.render_frame(cx);
        let selected = screen
            .read(cx)
            .forms
            .editor
            .as_ref()
            .unwrap()
            .selected
            .clone();
        assert!(
            screen
                .read(cx)
                .forms
                .editor
                .as_ref()
                .unwrap()
                .draft
                .form
                .questions
                .iter()
                .find(|q| q.column_id == selected)
                .unwrap()
                .show_when
                .is_none()
        );
        assert_eq!(
            screen.read(cx).forms.selects["condition"]
                .read(cx)
                .selected_value()
                .as_deref()
                .map(String::as_str),
            Some("")
        );
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(2000.))),
            cx,
        );
        w.render_frame(cx);
        w.click("form-input-title", cx);
        w.press("ctrl-a", cx);
        w.input("Venue intake", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        assert_eq!(
            screen.read(cx).forms.draft.as_ref().unwrap().form.title,
            "Venue intake"
        );
        w.render_frame(cx);
        let top = w.find("form-editor-toolbar").bounds().top();
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-900.))),
            cx,
        );
        w.render_frame(cx);
        assert!(
            table.read(cx).scroll.offset().y < px(0.),
            "fixture must scroll the actual board owner"
        );
        assert!((w.find("form-editor-toolbar").bounds().top() - top).abs() < px(1.));
        assert!(w.find("form-save").visible());
        w.click("form-preview", cx);
        w.render_frame(cx);
        w.click("form-preview", cx);
        w.render_frame(cx);
        let mut peer = saved(definition());
        peer.revision = 3;
        peer.settings
            .as_mut()
            .unwrap()
            .form
            .as_mut()
            .unwrap()
            .description = "Peer description".into();
        screen.update(cx, |s, cx| s.reconcile_form(peer, w, cx));
        w.render_frame(cx);
        assert_eq!(
            screen
                .read(cx)
                .forms
                .editor
                .as_ref()
                .unwrap()
                .draft
                .revision,
            2
        );
        w.click("form-review-latest", cx);
        w.render_frame(cx);
        w.click("form-adopt-revision", cx);
        assert_eq!(
            screen
                .read(cx)
                .forms
                .editor
                .as_ref()
                .unwrap()
                .draft
                .revision,
            3
        );
        w.click("form-preview", cx);
        w.render_frame(cx);
        assert!(w.find("form-preview-canvas").visible());
        assert_eq!(w.find("form-preview-submit").disabled(), Some(true));
        w.click("form-preview", cx);
        w.click("form-back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        mount(&table, saved(definition()), w, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("form-edit", cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        assert_eq!(
            screen
                .read(cx)
                .forms
                .editor
                .as_ref()
                .unwrap()
                .draft
                .form
                .title,
            "Venue intake"
        );
        assert_eq!(
            screen
                .read(cx)
                .forms
                .editor
                .as_ref()
                .unwrap()
                .draft
                .revision,
            3
        );
    })
    .unwrap();
}
#[gpui_kit::test]
fn forms_file_fields_share_one_full_width_picker_command_and_retain_cancelled_answers(
    cx: &mut TestAppContext,
) {
    for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
        for preview in [false, true] {
            let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
            cx.simulate_window_resize(
                window,
                gpui_kit::size(
                    px(if presentation.is_touch() { 420. } else { 1400. }),
                    px(1100.),
                ),
            );
            let picks = Rc::new(RefCell::new(Vec::<session::FilePickOptions>::new()));
            let screen = cx
                .update_window(window, |_, w, cx| {
                    let picks = picks.clone();
                    table.update(cx, |table, cx| {
                        table.set_presentation(presentation, cx);
                        table.binding =
                            table.binding.clone().with_file_picker(move |options, _| {
                                let first = !picks
                                    .borrow()
                                    .iter()
                                    .any(|previous| previous.multiple == options.multiple);
                                picks.borrow_mut().push(options);
                                let selected = first.then(|| {
                                    vec![session::SelectedFile::new(
                                        if options.multiple {
                                            "evidence.txt"
                                        } else {
                                            "signature.png"
                                        }
                                        .into(),
                                        3,
                                        || futures::future::ready(Ok(vec![1, 2, 3])).boxed_local(),
                                    )]
                                });
                                futures::future::ready(Ok(selected)).boxed_local()
                            });
                    });
                    let mut form = Definition::default();
                    form.title = "Upload form".into();
                    form.questions = [
                        (QuestionKind::Files, "$files:field", "Evidence"),
                        (QuestionKind::Signature, "$signature:field", "Signature"),
                    ]
                    .into_iter()
                    .map(|(kind, id, title)| {
                        let mut question = Question::default();
                        question.kind = kind;
                        question.column_id = id.into();
                        question.title = title.into();
                        question.required = !preview && id == "$files:field";
                        question
                    })
                    .collect();
                    mount(&table, saved(form), w, cx)
                })
                .unwrap();
            cx.run_until_parked();
            if preview {
                cx.update_window(window, |_, w, cx| {
                    w.click("form-edit", cx);
                    w.click("form-preview", cx);
                })
                .unwrap();
                cx.run_until_parked();
            } else {
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    assert!(w.find("form-submit").visible());
                    w.click("form-submit", cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(window, |_, w, cx| {
                    w.simulate_next_frame(cx);
                    w.render_frame(cx);
                    let alert = w.find("form-invalid-$files:field");
                    assert!(alert.visible());
                    assert_eq!(alert.role(), Some(Role::Alert));
                    assert_eq!(w.find("form-files-0-$files:field").focused(), Some(true));
                    assert_ne!(
                        w.find("form-files-0-$signature:field").focused(),
                        Some(true)
                    );
                })
                .unwrap();
                assert!(
                    picks.borrow().is_empty(),
                    "required validation focuses the file field without opening its picker"
                );
            }
            let context = usize::from(preview);
            for (id, question, filename, multiple) in [
                ("$files:field", "Evidence", "evidence.txt", true),
                ("$signature:field", "Signature", "signature.png", false),
            ] {
                let field = format!("form-files-{context}-{id}");
                let mut retained = None;
                for action in ["summary", "right", "chooser", "label", "enter", "space"] {
                    let before = picks.borrow().len();
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        let input = w.find(field.clone());
                        assert_eq!(input.role(), Some(Role::Button));
                        assert!(!input.disabled().unwrap_or(false));
                        if action == "summary" {
                            assert_eq!(input.label(), Some(format!("{question}: No file chosen").as_str()));
                        }
                        let bounds = input.bounds();
                        assert!(bounds.left() >= px(0.) && bounds.right() <= w.viewport_size().width
                            && bounds.top() >= px(0.) && bounds.bottom() <= w.viewport_size().height,
                            "{presentation:?}/{preview}/{id}: the full picker field is reachable: {bounds:?}");
                        let row = w.find(format!("form-question-{context}-{id}")).bounds();
                        assert!((bounds.size.height - px(44.)).abs() < px(1.));
                        assert!((bounds.size.width - (row.size.width - px(38.))).abs() < px(1.));
                        let chooser = w.find(format!("form-files-chooser-{context}-{id}"));
                        let summary = w.find(format!("form-files-summary-{context}-{id}"));
                        assert_ne!(chooser.role(), Some(Role::Button));
                        assert_ne!(summary.role(), Some(Role::Button));
                        assert!(bounds.contains(&chooser.bounds().center()) && bounds.contains(&summary.bounds().center()));
                        let label = w.find(format!("form-question-label-{context}-{id}")).bounds().center();
                        assert!(label.x >= px(0.) && label.x <= w.viewport_size().width && label.y >= px(0.) && label.y <= w.viewport_size().height);
                        match action {
                            "summary" => {
                                let summary = summary.bounds();
                                w.click_at(field.clone(), summary.center() - bounds.origin, cx);
                            }
                            "right" => w.click_at(field.clone(), gpui_kit::point(bounds.size.width - px(3.), bounds.size.height / 2.), cx),
                            "chooser" => w.click(format!("form-files-chooser-{context}-{id}"), cx),
                            "label" => w.click(format!("form-question-label-{context}-{id}"), cx),
                            key => {
                                assert_eq!(w.find(field.clone()).focused(), Some(true));
                                w.press(key, cx);
                            }
                        }
                    }).unwrap();
                    cx.run_until_parked();
                    assert_eq!(
                        picks.borrow().len(),
                        before + 1,
                        "{presentation:?}/{preview}/{id}/{action}: one picker activation"
                    );
                    let options = *picks.borrow().last().unwrap();
                    assert_eq!(options.multiple, multiple);
                    assert_eq!(
                        options.accepted_mime_types,
                        if multiple {
                            &[][..]
                        } else {
                            &["image/png", "image/jpeg"][..]
                        }
                    );
                    cx.update_window(window, |_, w, cx| {
                        w.render_frame(cx);
                        assert_eq!(w.find(field.clone()).focused(), Some(true));
                        assert_eq!(
                            w.find(field.clone()).label(),
                            Some(format!("{question}: {filename}").as_str())
                        );
                        let screen = screen.read(cx);
                        let answer = &screen.form_answers(preview)[id];
                        let ids = answer.attachment_ids.clone().unwrap();
                        assert_eq!(ids.len(), 1);
                        assert_eq!(screen.form_files(preview)[&ids[0]].name(), filename);
                        if let Some(retained) = &retained {
                            assert_eq!(&ids, retained, "cancellation retains the accepted answer");
                        } else {
                            retained = Some(ids);
                        }
                    })
                    .unwrap();
                }
            }
            let before = picks.borrow().len();
            cx.update_window(window, |_, w, cx| {
                w.press("shift-tab", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert_eq!(
                    w.find(format!("form-files-{context}-$files:field"))
                        .focused(),
                    Some(true)
                );
                w.press("tab", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                assert_eq!(
                    w.find(format!("form-files-{context}-$signature:field"))
                        .focused(),
                    Some(true)
                );
                screen.update(cx, |screen, cx| {
                    screen.forms.busy = true;
                    cx.notify();
                });
                w.render_frame(cx);
                let disabled = w
                    .find(format!("form-files-{context}-$files:field"))
                    .disabled();
                if preview {
                    assert!(!disabled.unwrap_or(false));
                } else {
                    assert_eq!(disabled, Some(true));
                }
                let field = w
                    .find(format!("form-files-{context}-$files:field"))
                    .bounds();
                assert!(
                    field.left() >= px(0.)
                        && field.right() <= w.viewport_size().width
                        && field.top() >= px(0.)
                        && field.bottom() <= w.viewport_size().height
                );
                w.click(format!("form-files-{context}-$files:field"), cx);
                w.click(format!("form-question-label-{context}-$files:field"), cx);
            })
            .unwrap();
            cx.run_until_parked();
            assert_eq!(
                picks.borrow().len(),
                before + if preview { 2 } else { 0 },
                "disabled response blocks both field and label; preview retains its picker"
            );
        }
    }
}

#[gpui_kit::test]
fn forms_timeline_end_bound_tracks_its_start_without_replacing_picker_or_answers(
    cx: &mut TestAppContext,
) {
    for presentation in [UiPresentation::Desktop, UiPresentation::Mobile] {
        for preview in [false, true] {
            let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
            cx.simulate_window_resize(
                window,
                gpui_kit::size(
                    px(if presentation.is_touch() { 420. } else { 1400. }),
                    px(1200.),
                ),
            );
            let timeline = Uuid::from_u128(1005).to_string();
            let independent = Uuid::from_u128(1004).to_string();
            let other = Uuid::from_u128(1006).to_string();
            let screen = cx
                .update_window(window, |_, w, cx| {
                    table.update(cx, |table, cx| table.set_presentation(presentation, cx));
                    let mut form = Definition::default();
                    form.title = "Visit dates".into();
                    form.questions = [
                        (&timeline, "Visit"),
                        (&independent, "Independent date"),
                        (&other, "Other visit"),
                    ]
                    .into_iter()
                    .map(|(id, title)| {
                        let mut question = Question::default();
                        question.column_id = id.clone();
                        question.title = title.into();
                        question
                    })
                    .collect();
                    let screen = mount(&table, saved(form), w, cx);
                    screen.update(cx, |screen, cx| {
                        let template = screen.columns[0].clone();
                        for (id, kind) in [
                            (1005, ColumnKind::Timeline),
                            (1004, ColumnKind::Date),
                            (1006, ColumnKind::Timeline),
                        ] {
                            let mut column = template.clone();
                            column.id = Uuid::from_u128(id);
                            column.kind = kind;
                            screen.columns.push(column);
                        }
                        let mut answer = Answer::new(timeline.clone());
                        answer.timeline_start = Some("2026-12-11".into());
                        answer.timeline_end = Some("2026-12-13".into());
                        screen
                            .forms
                            .response
                            .answers
                            .insert(timeline.clone(), answer);
                        let mut answer = Answer::new(independent.clone());
                        answer.date = Some("2026-12-07".into());
                        screen
                            .forms
                            .response
                            .answers
                            .insert(independent.clone(), answer);
                        let mut answer = Answer::new(other.clone());
                        answer.timeline_end = Some("2026-12-07".into());
                        screen.forms.response.answers.insert(other.clone(), answer);
                        cx.notify();
                    });
                    screen
                })
                .unwrap();
            cx.run_until_parked();
            if preview {
                cx.update_window(window, |_, w, cx| {
                    w.click("form-edit", cx);
                    screen.update(cx, |screen, cx| {
                        let editor = screen.forms.editor.as_mut().unwrap();
                        editor.answers = screen.forms.response.answers.clone();
                        let answer = editor.answers.get_mut(&timeline).unwrap();
                        answer.timeline_start = Some("2026-12-20".into());
                        answer.timeline_end = Some("2026-12-22".into());
                        cx.notify();
                    });
                    w.click("form-preview", cx);
                })
                .unwrap();
                cx.run_until_parked();
            }
            let context = usize::from(preview);
            let first = if preview { 20 } else { 11 };
            let later = if preview { 25 } else { 15 };
            let original_end = if preview { 22 } else { 13 };
            let (start, end, date, other_end, end_focus) = cx
                .update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    let screen = screen.read(cx);
                    let start = screen.forms.dates[&format!("a|{context}|{timeline}|start")]
                        .0
                        .clone();
                    let end = screen.forms.dates[&format!("a|{context}|{timeline}|end")]
                        .0
                        .clone();
                    let date = screen.forms.dates[&format!("a|{context}|{independent}|date")]
                        .0
                        .clone();
                    let other_end = screen.forms.dates[&format!("a|{context}|{other}|end")]
                        .0
                        .clone();
                    let focus = end.read(cx).focus_handle(cx);
                    (start, end, date, other_end, focus)
                })
                .unwrap();
            let end_changes = Rc::new(std::cell::Cell::new(0));
            let _end_events = cx.update(|cx| {
                let changes = end_changes.clone();
                cx.subscribe(&end, move |_, _: &DatePickerEvent, _| {
                    changes.set(changes.get() + 1)
                })
            });
            cx.update_window(window, |_, w, cx| {
                let trigger: gpui_kit::ElementId = ("date-picker", end.entity_id()).into();
                w.click(trigger.clone(), cx);
                w.render_frame(cx);
                let earlier = (0..6)
                    .map(|week| format!("calendar-2026-12-{:02}-0-{week}", first - 1))
                    .find(|id| w.try_find(id.clone()).is_some())
                    .unwrap();
                assert!(w.find(earlier.clone()).visible());
                w.click(earlier, cx);
                w.render_frame(cx);
                assert_eq!(
                    w.find(trigger.clone()).expanded(),
                    Some(true),
                    "an earlier date leaves the picker open"
                );
                assert_eq!(
                    w.find(trigger).value(),
                    Some(format!("{original_end:02}/12/2026").as_str())
                );
                let same_day = (0..6)
                    .map(|week| format!("calendar-2026-12-{first:02}-0-{week}"))
                    .find(|id| w.try_find(id.clone()).is_some())
                    .unwrap();
                assert!(!w.find(same_day.clone()).disabled().unwrap_or(false));
                w.click(same_day, cx);
            })
            .unwrap();
            cx.run_until_parked();
            assert_eq!(
                end_changes.get(),
                1,
                "only the accepted same-day click emits a date change"
            );
            cx.update_window(window, |_, w, cx| {
                assert_eq!(
                    screen.read(cx).form_answers(preview)[&timeline]
                        .timeline_end
                        .as_deref(),
                    Some(format!("2026-12-{first:02}").as_str())
                );
                w.click(("date-picker", start.entity_id()), cx);
                w.render_frame(cx);
                let target = (0..6)
                    .map(|week| format!("calendar-2026-12-{later:02}-0-{week}"))
                    .find(|id| w.try_find(id.clone()).is_some())
                    .unwrap();
                w.click(target, cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.render_frame(cx);
                let state = screen.read(cx);
                assert_eq!(
                    state.form_answers(preview)[&timeline]
                        .timeline_start
                        .as_deref(),
                    Some(format!("2026-12-{later:02}").as_str())
                );
                assert_eq!(
                    state.form_answers(preview)[&timeline]
                        .timeline_end
                        .as_deref(),
                    Some(format!("2026-12-{first:02}").as_str())
                );
                assert_eq!(
                    state.forms.dates[&format!("a|{context}|{timeline}|end")]
                        .0
                        .entity_id(),
                    end.entity_id()
                );
                assert_eq!(end.read(cx).focus_handle(cx), end_focus);
                let trigger: gpui_kit::ElementId = ("date-picker", end.entity_id()).into();
                assert_eq!(
                    w.find(trigger.clone()).value(),
                    Some(format!("{first:02}/12/2026").as_str())
                );
                w.click(trigger, cx);
                w.render_frame(cx);
                let earlier = (0..6)
                    .map(|week| format!("calendar-2026-12-{:02}-0-{week}", later - 1))
                    .find(|id| w.try_find(id.clone()).is_some())
                    .unwrap();
                assert!(w.find(earlier.clone()).visible());
                w.click(earlier, cx);
                w.render_frame(cx);
                let trigger: gpui_kit::ElementId = ("date-picker", end.entity_id()).into();
                assert_eq!(w.find(trigger.clone()).expanded(), Some(true));
                assert_eq!(
                    w.find(trigger).value(),
                    Some(format!("{first:02}/12/2026").as_str())
                );
                let same_day = (0..6)
                    .map(|week| format!("calendar-2026-12-{later:02}-0-{week}"))
                    .find(|id| w.try_find(id.clone()).is_some())
                    .unwrap();
                assert!(!w.find(same_day).disabled().unwrap_or(false));
                w.press("escape", cx);
            })
            .unwrap();
            cx.run_until_parked();
            assert_eq!(
                end_changes.get(),
                1,
                "a date before the updated Start emits no change"
            );
            for picker in [&date, &other_end] {
                cx.update_window(window, |_, w, cx| {
                    w.click(("date-picker", picker.entity_id()), cx);
                    w.render_frame(cx);
                    let target = (0..6)
                        .map(|week| format!("calendar-2026-12-01-0-{week}"))
                        .find(|id| w.try_find(id.clone()).is_some())
                        .unwrap();
                    assert!(!w.find(target.clone()).disabled().unwrap_or(false));
                    w.click(target, cx);
                })
                .unwrap();
                cx.run_until_parked();
            }
            cx.update_window(window, |_, w, cx| {
                assert_eq!(
                    screen.read(cx).form_answers(preview)[&independent]
                        .date
                        .as_deref(),
                    Some("2026-12-01")
                );
                assert_eq!(
                    screen.read(cx).form_answers(preview)[&other]
                        .timeline_end
                        .as_deref(),
                    Some("2026-12-01")
                );
                assert_eq!(
                    screen.read(cx).form_answers(preview)[&timeline]
                        .timeline_end
                        .as_deref(),
                    Some(format!("2026-12-{first:02}").as_str())
                );
                w.click(("date-picker", start.entity_id()), cx);
                w.press("escape", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                w.simulate_next_frame(cx);
                w.render_frame(cx);
                assert!(start.read(cx).focus_handle(cx).is_focused(w));
                w.press("backspace", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, w, cx| {
                assert!(
                    screen.read(cx).form_answers(preview)[&timeline]
                        .timeline_start
                        .is_none()
                );
                assert_eq!(
                    screen.read(cx).forms.dates[&format!("a|{context}|{timeline}|end")]
                        .0
                        .entity_id(),
                    end.entity_id()
                );
                assert_eq!(end.read(cx).focus_handle(cx), end_focus);
                w.click(("date-picker", end.entity_id()), cx);
                w.render_frame(cx);
                let target = (0..6)
                    .map(|week| format!("calendar-2026-12-01-0-{week}"))
                    .find(|id| w.try_find(id.clone()).is_some())
                    .unwrap();
                assert!(!w.find(target.clone()).disabled().unwrap_or(false));
                w.click(target, cx);
            })
            .unwrap();
            cx.run_until_parked();
            assert_eq!(
                end_changes.get(),
                2,
                "the retained picker subscription accepts a date after Start clears"
            );
            cx.update_window(window, |_, w, cx| {
                assert_eq!(
                    screen.read(cx).form_answers(preview)[&timeline]
                        .timeline_end
                        .as_deref(),
                    Some("2026-12-01")
                );
                if preview {
                    assert_eq!(
                        screen.read(cx).forms.response.answers[&timeline]
                            .timeline_start
                            .as_deref(),
                        Some("2026-12-11")
                    );
                    assert_eq!(
                        screen.read(cx).forms.response.answers[&timeline]
                            .timeline_end
                            .as_deref(),
                        Some("2026-12-13")
                    );
                    w.click("form-back", cx);
                    w.render_frame(cx);
                    let response_end = screen.read(cx).forms.dates[&format!("a|0|{timeline}|end")]
                        .0
                        .clone();
                    w.click(("date-picker", response_end.entity_id()), cx);
                    w.render_frame(cx);
                    let earlier = (0..6)
                        .map(|week| format!("calendar-2026-12-10-0-{week}"))
                        .find(|id| w.try_find(id.clone()).is_some())
                        .unwrap();
                    assert!(w.find(earlier.clone()).visible());
                    w.click(earlier, cx);
                    w.render_frame(cx);
                    let trigger: gpui_kit::ElementId =
                        ("date-picker", response_end.entity_id()).into();
                    assert_eq!(w.find(trigger.clone()).expanded(), Some(true));
                    assert_eq!(w.find(trigger).value(), Some("13/12/2026"));
                    assert_eq!(
                        screen.read(cx).forms.response.answers[&timeline]
                            .timeline_end
                            .as_deref(),
                        Some("2026-12-13")
                    );
                    w.press("escape", cx);
                }
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn forms_required_validation_then_uncertain_retry_keeps_immutable_answers_and_id(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(window, gpui_kit::size(px(1400.), px(900.)));
    let fields = [
        (1001, ColumnKind::Text, "Notes"),
        (1002, ColumnKind::Status, "Status"),
        (1003, ColumnKind::People, "People"),
        (1004, ColumnKind::Date, "Date"),
        (1005, ColumnKind::Timeline, "Timeline"),
        (1006, ColumnKind::Number, "Capacity"),
        (1007, ColumnKind::Dropdown, "Options"),
        (1008, ColumnKind::Files, "Board files"),
    ];
    let mut form = definition();
    for (id, kind, title) in fields {
        let mut q = Question::default();
        q.column_id = Uuid::from_u128(id).to_string();
        q.title = title.into();
        if kind == ColumnKind::Files {
            q.kind = QuestionKind::Files;
        }
        if kind == ColumnKind::Text {
            let mut condition = BoardFormCondition::default();
            condition.column_id = Uuid::from_u128(500).to_string();
            condition.values = vec!["true".into()];
            q.show_when = Some(condition);
        }
        form.questions.push(q);
    }
    for (kind, id, title) in [
        (QuestionKind::Files, "$files:test", "File upload"),
        (QuestionKind::Signature, "$signature:test", "Signature"),
    ] {
        let mut q = Question::default();
        q.column_id = id.into();
        q.title = title.into();
        q.kind = kind;
        form.questions.push(q);
    }
    let reads = Rc::new(std::cell::Cell::new(0));
    let picks = Rc::new(std::cell::Cell::new(0));
    cx.update_window(window, |_, w, cx| {
        let reads = reads.clone();
        let picks = picks.clone();
        table.update(cx, |t, _| {
            t.binding = t.binding.clone().with_file_picker(move |options, _| {
                picks.set(picks.get() + 1);
                if picks.get() == 3 {
                    assert!(!options.multiple);
                    assert_eq!(options.accepted_mime_types, &["image/png", "image/jpeg"]);
                } else {
                    assert!(options.multiple);
                    assert!(options.accepted_mime_types.is_empty());
                }
                let reads = reads.clone();
                let name = if picks.get() == 3 {
                    "signature.png"
                } else {
                    "evidence.txt"
                };
                futures::future::ready(Ok(Some(vec![session::SelectedFile::new(
                    name.into(),
                    3,
                    move || {
                        reads.set(reads.get() + 1);
                        futures::future::ready(Ok(vec![1, 2, 3])).boxed_local()
                    },
                )])))
                .boxed_local()
            });
        });
        let screen = mount(&table, saved(form.clone()), w, cx);
        screen.update(cx, |s, _| {
            let template = s.columns[0].clone();
            for (id, kind, title) in fields {
                let mut column = template.clone();
                column.id = Uuid::from_u128(id);
                column.kind = kind;
                column.title = title.into();
                column.labels = vec![
                    boardcraft_mobile_edit_client::DropdownOption::new(
                        "stuck".into(),
                        "Stuck".into(),
                        "#ff9900".into(),
                        0,
                        false,
                    ),
                    boardcraft_mobile_edit_client::DropdownOption::new(
                        "done".into(),
                        "Done".into(),
                        "#00aa00".into(),
                        1,
                        false,
                    ),
                ];
                s.columns.push(column);
            }
            for (id, part) in [(1004, "date"), (1005, "timeline")] {
                let mut a = Answer::new(Uuid::from_u128(id).to_string());
                if part == "date" {
                    a.date = Some("2026-12-11".into())
                } else {
                    a.timeline_start = Some("2026-12-11".into());
                    a.timeline_end = Some("2026-12-11".into());
                }
                s.forms.response.answers.insert(a.column_id.clone(), a);
            }
        });
    })
    .unwrap();
    cx.run_until_parked();
    let id = cx
        .update_window(window, |_, w, cx| {
            w.render_frame(cx);
            let screen = table.read(cx).map_view.clone().unwrap();
            w.scroll(
                "content-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-5000.))),
                cx,
            );
            w.render_frame(cx);
            assert!(!w.find("form-input-a|0|$name|text").visible());
            assert!(w.find("form-submit").visible());
            w.click("form-submit", cx);
            assert!(screen.read(cx).forms.response.attempt.is_none());
            assert_eq!(screen.read(cx).forms.invalid.as_ref().unwrap().0, "$name");
            screen.read(cx).forms.response.id
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(w.find("form-input-a|0|$name|text").visible());
        assert!(
            (w.find("form-input-a|0|$name|text").bounds().size.height - px(44.)).abs() < px(1.)
        );
        assert_eq!(w.find("form-input-a|0|$name|text").focused(), Some(true));
        assert!(w.find("form-invalid-$name").visible());
        w.input("A retained response", cx);
    })
    .unwrap();
    cx.simulate_window_resize(window, gpui_kit::size(px(1400.), px(5000.)));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        screen.update(cx, |s, _| {
            let mut p = ViewPrincipal::default();
            p.id = "person-a".into();
            p.name = "Alex Owner".into();
            p.eligible = true;
            s.forms.people = vec![p];
        });
        w.render_frame(cx);
        let people = w
            .find(format!("form-multi-0-{}", Uuid::from_u128(1003)))
            .bounds();
        assert!((people.size.height - px(104.)).abs() < px(1.));
        let option = w
            .find(format!("form-multi-0-{}-person-a", Uuid::from_u128(1003)))
            .bounds();
        assert!((option.size.height - px(20.)).abs() < px(1.));
        let status = w
            .find(format!("form-select-a|0|{}|status", Uuid::from_u128(1002)))
            .bounds();
        assert!((status.size.height - px(44.)).abs() < px(1.));
        assert!(
            status.top()
                - w.find(format!("form-question-0-{}", Uuid::from_u128(1002)))
                    .bounds()
                    .top()
                < px(40.)
        );
        let gate = Uuid::from_u128(500);
        w.click(format!("form-check-0-{gate}"), cx);
        w.render_frame(cx);
        w.click(format!("form-input-a|0|{}|text", Uuid::from_u128(1001)), cx);
        w.input("Retained hidden note", cx);
        w.click(format!("form-check-0-{gate}"), cx);
        w.render_frame(cx);
        assert!(
            w.try_find(format!("form-question-0-{}", Uuid::from_u128(1001)))
                .is_none()
        );
        w.click(
            format!("form-select-a|0|{}|status", Uuid::from_u128(1002)),
            cx,
        );
        w.render_frame(cx);
        w.press("down", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click(
            format!("form-multi-0-{}-person-a", Uuid::from_u128(1003)),
            cx,
        );
        w.click(
            format!("form-input-a|0|{}|number", Uuid::from_u128(1006)),
            cx,
        );
        w.input("0", cx);
        w.click(format!("form-multi-0-{}-stuck", Uuid::from_u128(1007)), cx);
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    for (id, part, day) in [(1004, "date", 12), (1005, "end", 13)] {
        cx.update_window(window, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            let screen = table.read(cx).map_view.clone().unwrap();
            let action = format!("a|0|{}|{part}", Uuid::from_u128(id));
            let date = screen.read(cx).forms.dates[&action].0.clone();
            let trigger: gpui_kit::ElementId = ("date-picker", date.entity_id()).into();
            assert!((w.find(trigger.clone()).bounds().size.height - px(44.)).abs() < px(1.));
            // The bottom of the visible input must open the picker too, rather
            // than a 32px control sitting inside a taller wrapper.
            w.click_at(trigger.clone(), gpui_kit::point(px(12.), px(40.)), cx);
            w.render_frame(cx);
            assert_eq!(
                w.find(trigger.clone()).expanded(),
                Some(true),
                "{action}: trigger={:?}, rem={:?}, wrapper={:?}",
                w.find(trigger).bounds(),
                w.rem_size(),
                w.find(format!("form-date-{action}")).bounds()
            );
            let target = (0..6)
                .map(|week| format!("calendar-2026-12-{day:02}-0-{week}"))
                .find(|id| w.try_find(id.clone()).is_some())
                .expect("visible date control day");
            w.click(target, cx);
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window, |_, w, cx| {
        w.click(format!("form-files-0-{}", Uuid::from_u128(1008)), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("form-files-0-$files:test", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("form-files-0-$signature:test", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        let state = screen.read(cx);
        let answers = &state.forms.response.answers;
        assert_eq!(
            answers[&Uuid::from_u128(1002).to_string()]
                .label_id
                .as_deref(),
            Some("stuck")
        );
        assert_eq!(
            answers[&Uuid::from_u128(1003).to_string()]
                .people
                .as_ref()
                .unwrap(),
            &vec!["person-a".to_string()]
        );
        assert_eq!(
            answers[&Uuid::from_u128(1004).to_string()].date.as_deref(),
            Some("2026-12-12")
        );
        assert_eq!(
            answers[&Uuid::from_u128(1005).to_string()]
                .timeline_end
                .as_deref(),
            Some("2026-12-13")
        );
        assert_eq!(
            answers[&Uuid::from_u128(1006).to_string()]
                .number_text
                .as_deref(),
            Some("0")
        );
        assert_eq!(
            answers[&Uuid::from_u128(1007).to_string()]
                .label_ids
                .as_ref()
                .unwrap(),
            &vec!["stuck".to_string()]
        );
        assert_eq!(state.forms.files.len(), 3);
        assert!(
            state
                .forms
                .files
                .values()
                .any(|f| f.name() == "signature.png")
        );
        assert_eq!(reads.get(), 0);
    })
    .unwrap();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("form-input-a|0|$name|text", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        assert_eq!(screen.read(cx).forms.response.id, id);
        assert_eq!(
            screen.read(cx).forms.response.attempt.as_ref().unwrap()[0]
                .text
                .as_deref(),
            Some("A retained response")
        );
        assert!(w.find("form-response-unconfirmed").visible());
        assert!(
            !screen
                .read(cx)
                .forms
                .response
                .attempt
                .as_ref()
                .unwrap()
                .iter()
                .any(|a| a.column_id == Uuid::from_u128(1001).to_string())
        );
        assert_eq!(
            screen.read(cx).forms.response.answers[&Uuid::from_u128(1001).to_string()]
                .text
                .as_deref(),
            Some("Retained hidden note")
        );
        assert_eq!(reads.get(), 3);
        assert_eq!(w.find("form-discard-response").disabled(), Some(true));
        w.click("form-submit", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        mount(&table, saved(form.clone()), w, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let screen = table.read(cx).map_view.clone().unwrap();
        assert_eq!(screen.read(cx).forms.response.id, id);
        assert_eq!(
            screen.read(cx).forms.response.attempt.as_ref().unwrap()[0]
                .text
                .as_deref(),
            Some("A retained response")
        );
    })
    .unwrap();
}
#[gpui_kit::test]
fn forms_mobile_has_no_dock_and_uses_horizontal_outline_and_real_share_dialog(
    cx: &mut TestAppContext,
) {
    let (window, table) = crate::groups::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
    cx.simulate_window_resize(window, gpui_kit::size(px(390.), px(1200.)));
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |t, cx| t.set_presentation(UiPresentation::Mobile, cx));
        mount(&table, saved(definition()), w, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("map-find-dock-overlay").is_none());
        w.click("form-share", cx);
        w.render_frame(cx);
        assert!(w.find("form-share-url").visible());
        assert!(w.find("form-copy-link").visible());
        w.press("escape", cx);
        w.click("form-edit", cx);
        w.render_frame(cx);
        let outline = w.find("form-outline").bounds();
        let card = w.find("form-input-title").bounds();
        assert!(outline.bottom() < card.top());
        assert!(w.try_find("map-find-dock-overlay").is_none());
        w.click("form-input-title", cx);
        w.press("ctrl-a", cx);
        w.input("Retained mobile draft", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            table
                .read(cx)
                .map_view
                .as_ref()
                .unwrap()
                .read(cx)
                .forms
                .response
                .attempt
                .is_none()
        );
        w.within("form-editor-tabs-mobile").click(1usize, cx);
        w.render_frame(cx);
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
            cx,
        );
        w.render_frame(cx);
        let discard = w.find("form-discard-draft").bounds();
        assert!(w.find("form-discard-draft").visible());
        assert!(discard.left() >= px(0.) && discard.right() <= w.viewport_size().width);
        assert!(discard.size.height >= px(34.) && discard.size.height <= px(36.));
        assert_ne!(w.find("form-discard-draft").disabled(), Some(true));
        w.click_at(
            "form-discard-draft",
            gpui_kit::point(discard.size.width - px(2.), discard.size.height / 2.),
            cx,
        );
        w.render_frame(cx);
        assert_eq!(w.find("form-discard-draft").disabled(), Some(true));
    })
    .unwrap();
}
