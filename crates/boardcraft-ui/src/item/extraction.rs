use super::*;
use boardcraft_mobile_edit_client::{CellEdit, EditError, TypedCell};
use gpui_kit::{
    AppContext, ClipboardItem,
    base::Disableable,
    component::input::{Textarea, TextareaState},
};

pub(super) struct Field {
    pub(super) column: Uuid,
    input: gpui_kit::Entity<TextareaState>,
    revision: i64,
    error: Option<String>,
    conflict: bool,
    replacement: bool,
    copied: bool,
}

impl ItemScreen {
    fn extraction_cell(&self, column: Uuid) -> Option<&TypedCell> {
        self.preview
            .as_ref()?
            .columns
            .cells
            .iter()
            .find(|cell| cell.column_id == column && cell.value.kind() == ColumnKind::ExtractInfo)
    }

    pub(super) fn edit_extraction(&mut self, column: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.extraction.is_some()
            || !self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit)
        {
            return;
        }
        let Some(cell) = self.extraction_cell(column) else {
            return;
        };
        let revision = cell.revision;
        let text = cell.value.content().unwrap_or("").to_owned();
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(w, cx).auto_grow(4, 8);
            input.set_value(text, w, cx);
            input.focus(w, cx);
            input
        });
        self.extraction = Some(Field {
            column,
            input,
            revision,
            error: None,
            conflict: false,
            replacement: false,
            copied: false,
        });
        cx.notify();
    }

    fn save_extraction_field(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = &mut self.extraction else {
            return;
        };
        if self.extraction_save.is_some()
            || field.conflict
            || !self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.can_edit)
        {
            return;
        }
        let text = field.input.read(cx).value().to_string();
        if text.encode_utf16().count() > crate::groups::MAX_EXTRACTION_TEXT {
            field.error = Some("Text cells support up to 100,000 characters.".into());
            cx.notify();
            return;
        }
        let edit = CellEdit {
            revision: field.revision,
            value: CellValue::ExtractInfo((!text.is_empty()).then_some(text)),
        };
        field.error = None;
        let (binding, board, item, column, executor) = (
            self.session.clone(),
            self.board,
            self.item,
            field.column,
            cx.background_executor().clone(),
        );
        self.extraction_save = Some(cx.spawn_in(w, async move |screen, cx| {
            let result = crate::session::save_cell(&binding, board, column, item, &edit, &executor).await;
            let _ = screen.update_in(cx, |screen, w, cx| {
                screen.extraction_save = None;
                match result {
                    Ok(cell) => {
                        if let Some(preview) = &mut screen.preview
                            && let Some(current) = preview.columns.cells.iter_mut().find(|current| current.column_id == column)
                            && cell.revision >= current.revision
                        {
                            *current = cell.clone();
                        }
                        screen.extraction = None;
                        cx.emit(ItemScreenEvent::ExtractionSaved { board, cell });
                        screen.reload(w, cx);
                    }
                    Err(error) => {
                        if let Some(field) = &mut screen.extraction {
                            let conflict = error == EditError::Conflict;
                            field.conflict = conflict;
                            field.error = Some(if conflict {
                                "This value changed elsewhere. Review the latest value before saving."
                            } else {
                                crate::home::reason(&error)
                            }.into());
                            if conflict {
                                screen.reload(w, cx);
                            }
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn review_extraction_field(&mut self, cx: &mut Context<Self>) {
        let Some(column) = self.extraction.as_ref().map(|field| field.column) else {
            return;
        };
        let Some(revision) = self.extraction_cell(column).map(|cell| cell.revision) else {
            return;
        };
        if let Some(field) = &mut self.extraction
            && revision > field.revision
        {
            field.revision = revision;
            field.error = None;
            field.conflict = false;
            field.replacement = true;
            cx.notify();
        }
    }

    pub(crate) fn dismiss_extraction_field(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.extraction.is_none() {
            return false;
        }
        if self.extraction_save.is_some() {
            return true;
        }
        if self.extraction_confirmation {
            self.extraction_confirmation = false;
            w.close_dialog(cx);
            cx.notify();
            return true;
        }
        self.extraction_confirmation = true;
        let owner = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let discard = owner.clone();
            let close = owner.clone();
            dialog
                .title("Discard column changes?")
                .centered()
                .child("Your unsaved column values will be discarded.")
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .flex_wrap()
                        .gap_2()
                        .mt_3()
                        .child(
                            Button::new("mobile-extraction-keep")
                                .label("Keep editing")
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        )
                        .child(
                            Button::new("mobile-extraction-discard")
                                .label("Discard")
                                .danger()
                                .on_click(move |_, w, cx| {
                                    let _ = discard.update(cx, |screen, cx| {
                                        screen.extraction = None;
                                        screen.extraction_confirmation = false;
                                        cx.notify();
                                    });
                                    w.close_dialog(cx);
                                }),
                        ),
                )
                .on_close(move |_, _, cx| {
                    let _ = close.update(cx, |screen, cx| {
                        screen.extraction_confirmation = false;
                        cx.notify();
                    });
                })
        });
        cx.notify();
        true
    }

    pub(super) fn extraction_field(
        &self,
        field: &Field,
        shown: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let saving = self.extraction_save.is_some();
        let input = field.input.clone();
        let latest = self
            .extraction_cell(field.column)
            .is_some_and(|cell| cell.revision > field.revision);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Textarea::new(&field.input)
                    .accessibility_id("mobile-extraction-value")
                    .aria_label("Value")
                    .w_full()
                    .disabled(saving),
            )
            .when_some(field.error.as_ref(), |body, error| {
                body.child(
                    div()
                        .id("mobile-extraction-error")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                )
            })
            .when(field.conflict || field.replacement, |body| {
                body.child(format!("Latest value: {shown}"))
                    .when(field.conflict, |body| {
                        body.child(
                            Button::new("mobile-extraction-replace")
                                .label("Replace latest value")
                                .disabled(saving || self.loading || !latest)
                                .on_click(cx.listener(|screen, _, _, cx| {
                                    screen.review_extraction_field(cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("mobile-extraction-copy")
                            .label(if field.copied { "Copied" } else { "Copy draft" })
                            .on_click(cx.listener(|screen, _, _, cx| {
                                if let Some(field) = &mut screen.extraction {
                                    let text = field.input.read(cx).value().to_string();
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    field.copied = true;
                                    cx.notify();
                                }
                            })),
                    )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("mobile-extraction-save")
                            .label(if saving {
                                "Saving…"
                            } else if field.replacement {
                                "Save replacement"
                            } else {
                                "Save"
                            })
                            .primary()
                            .disabled(saving || field.conflict)
                            .on_click(
                                cx.listener(|screen, _, w, cx| screen.save_extraction_field(w, cx)),
                            ),
                    )
                    .child(
                        Button::new("mobile-extraction-cancel")
                            .label("Cancel")
                            .disabled(saving)
                            .on_click(cx.listener(|screen, _, _, cx| {
                                screen.extraction = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("mobile-extraction-clear")
                            .label("Clear")
                            .disabled(saving)
                            .on_click(move |_, w, cx| {
                                input.update(cx, |input, cx| input.set_value("", w, cx))
                            }),
                    ),
            )
    }
}
