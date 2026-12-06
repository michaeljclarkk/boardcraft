//! The one retained Status-label editing workflow shared by the cell dialog and Column settings.
use super::*;
use crate::{LabelEntry, STATUS_LABEL_COLORS, StatusLabelEditor, StatusLabelEvent};
use boardcraft_mobile_edit_client::{
    SavedStatusLabel, StatusChoice, StatusLabelEdit, StatusLabelRevisions, StatusLabels,
};
use gpui_kit::AnyElement;

pub(super) struct Workflow {
    pub(super) column: Uuid,
    pub(super) opening: bool,
    pub(super) saving: bool,
    pub(super) can_edit: bool,
    pub(super) blocked_save: bool,
    pub(super) error: Option<String>,
    pub(super) editor: Option<Entity<StatusLabelEditor>>,
    pub(super) queued: Vec<(String, StatusLabelEdit)>,
    pub(super) request: Option<Task<()>>,
    events: Option<Subscription>,
    observer: Option<Subscription>,
    draft_key: Option<String>,
    retained: Option<String>,
    pub(super) recovered: Vec<(String, StatusLabelEdit)>,
    pub(super) unreadable: bool,
    pub(super) storage_failed: bool,
    pub(super) draft_writing: bool,
    draft_write: Option<Task<()>>,
    generation: Uuid,
    focus_first: bool,
}

impl Workflow {
    pub(super) fn new() -> Self {
        Self {
            column: Uuid::nil(),
            opening: false,
            saving: false,
            can_edit: false,
            blocked_save: false,
            error: None,
            editor: None,
            queued: Vec::new(),
            request: None,
            events: None,
            observer: None,
            draft_key: None,
            retained: None,
            recovered: Vec::new(),
            unreadable: false,
            storage_failed: false,
            draft_writing: false,
            draft_write: None,
            generation: Uuid::nil(),
            focus_first: true,
        }
    }

    pub(super) fn blocked(&self, cx: &App) -> bool {
        self.opening
            || self.saving
            || self.draft_writing
            || self.unreadable
            || self.storage_failed
            || !self.queued.is_empty()
            || self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.read(cx).has_drafts())
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.focus_first(window, cx));
        }
    }
}

fn entry(choice: &StatusChoice) -> LabelEntry {
    LabelEntry {
        key: choice.key.clone(),
        label: choice.label.clone(),
        color: choice.color.clone(),
    }
}

fn satisfies(choice: &StatusChoice, edit: &StatusLabelEdit) -> bool {
    edit.label
        .as_ref()
        .is_none_or(|label| &choice.label == label)
        && edit
            .color
            .as_ref()
            .is_none_or(|color| choice.color.eq_ignore_ascii_case(color))
}

pub(super) fn recover(snapshot: Option<&str>) -> Result<Vec<(String, StatusLabelEdit)>, ()> {
    let Some(snapshot) = snapshot else {
        return Ok(Vec::new());
    };
    let entries: Vec<(String, StatusLabelEdit)> = serde_json::from_str(snapshot)
        .or_else(|_| {
            serde_json::from_str::<Vec<(String, Option<String>, Option<String>)>>(snapshot).map(
                |entries| {
                    entries
                        .into_iter()
                        .map(|(key, label, color)| (key, StatusLabelEdit { label, color }))
                        .collect()
                },
            )
        })
        .map_err(|_| ())?;
    if entries.len() > 250 {
        return Err(());
    }
    let mut seen = std::collections::HashSet::new();
    for (key, patch) in &entries {
        if key.is_empty()
            || key.len() > 128
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !seen.insert(key)
            || (patch.label.is_none() && patch.color.is_none())
            || patch
                .label
                .as_ref()
                .is_some_and(|label| label.encode_utf16().count() > 160)
            || patch.color.as_ref().is_some_and(|color| {
                color.len() != 7
                    || !color.starts_with('#')
                    || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
            })
        {
            return Err(());
        }
    }
    Ok(entries)
}

fn merge(queue: &mut Vec<(String, StatusLabelEdit)>, key: String, patch: StatusLabelEdit) {
    if let Some((_, current)) = queue.iter_mut().find(|(id, _)| id == &key) {
        if patch.label.is_some() {
            current.label = patch.label;
        }
        if patch.color.is_some() {
            current.color = patch.color;
        }
    } else {
        queue.push((key, patch));
    }
}

/// The owning screen supplies storage, visible label choices and revision updates.
pub(super) trait Host: Sized + 'static {
    fn labels(&self) -> &Workflow;
    fn labels_mut(&mut self) -> &mut Workflow;
    fn labels_binding(&self) -> session::Session;
    fn labels_board(&self) -> Uuid;
    fn labels_generation(&self) -> Uuid;
    fn labels_focus_first(&self) -> bool {
        true
    }
    /// Label fields per row: the source auto-fits 145px columns.
    fn labels_columns(&self) -> usize {
        2
    }
    /// Only the cell popover bounds the label editor's height.
    fn labels_scrollable(&self) -> bool {
        true
    }
    fn labels_picker_open(&self) -> bool {
        true
    }
    /// Mirror the accepted read into the host's visible labels.
    fn accept_labels_read(&mut self, read: &StatusLabels, w: &mut Window, cx: &mut Context<Self>);
    /// Mirror one accepted label and, when present, apply its board/column revisions.
    fn accept_label_choice(
        &mut self,
        choice: &StatusChoice,
        revisions: Option<StatusLabelRevisions>,
        w: &mut Window,
        cx: &mut Context<Self>,
    );
    /// The host repaints or reloads after the workflow changed.
    fn labels_updated(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }
    /// A label save was accepted; hosts that show the whole board reload it here.
    fn labels_saved(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.labels_updated(w, cx);
    }

    fn open_labels(&mut self, column: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let generation = self.labels_generation();
        let focus_first = self.labels_focus_first();
        {
            let labels = self.labels_mut();
            labels.column = column;
            labels.generation = generation;
            labels.focus_first = focus_first;
        }
        self.read_labels(w, cx);
    }

    fn read_labels(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.labels().opening || self.labels().saving {
            return;
        }
        self.labels_mut().opening = true;
        self.labels_mut().error = None;
        let generation = self.labels_generation();
        let column = self.labels().column;
        self.labels_mut().generation = generation;
        let binding = self.labels_binding();
        let board = self.labels_board();
        let executor = cx.background_executor().clone();
        let request_binding = binding.clone();
        self.labels_mut().request = Some(cx.spawn_in(w, async move |host, cx| {
            let result =
                session::read_status_labels(&request_binding, board, column, &executor).await;
            let draft = if let Ok(read) = &result {
                let key = format!("status-labels:{}:{board}:{column}", read.actor_id);
                let result = request_binding.read_label_draft(key.clone()).await;
                Some((key, result))
            } else {
                None
            };
            let _ = host.update_in(cx, |host, w, cx| {
                if let Some((key, draft)) = draft {
                    let labels = host.labels_mut();
                    labels.draft_key = Some(key);
                    match draft {
                        Ok(raw) => {
                            labels.storage_failed = false;
                            labels.retained = raw;
                            match recover(labels.retained.as_deref()) {
                                Ok(patches) => {
                                    labels.unreadable = false;
                                    labels.recovered = patches;
                                }
                                Err(()) => {
                                    labels.unreadable = true;
                                    labels.recovered.clear();
                                }
                            }
                        }
                        Err(()) => labels.storage_failed = true,
                    }
                }
                host.finish_labels_read(generation, result, w, cx)
            });
        }));
        cx.notify();
    }

    fn finish_labels_read(
        &mut self,
        generation: Uuid,
        result: Result<StatusLabels, EditError>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.labels().generation || !self.labels_picker_open() {
            return;
        }
        self.labels_mut().opening = false;
        match result {
            Ok(read) if read.column_id == self.labels().column => {
                self.labels_mut().can_edit = read.can_edit;
                self.accept_labels_read(&read, w, cx);
                if self.labels().unreadable || self.labels().storage_failed {
                    self.labels_updated(w, cx);
                    return;
                }
                self.labels_mut().blocked_save = !read.can_edit;
                if !read.can_edit {
                    self.labels_mut().error =
                        Some("Only an Owner can edit labels. Your draft is kept.".into());
                } else if self.labels().editor.is_none() {
                    let entries = read
                        .choices
                        .iter()
                        .filter(|choice| choice.state == 0)
                        .map(entry)
                        .collect();
                    let columns = self.labels_columns();
                    let scrollable = self.labels_scrollable();
                    let editor = cx.new(|cx| {
                        StatusLabelEditor::new(entries, w, cx)
                            .with_columns(columns)
                            .scrollable(scrollable)
                    });
                    let events = cx.subscribe_in(&editor, w, |host, _, event, w, cx| {
                        host.label_event(event, w, cx)
                    });
                    let observer = cx.observe_in(&editor, w, |host, _, w, cx| {
                        host.persist_label_draft(w, cx);
                        cx.notify();
                    });
                    {
                        let labels = self.labels_mut();
                        labels.events = Some(events);
                        labels.observer = Some(observer);
                        labels.editor = Some(editor.clone());
                    }
                    let recovered = std::mem::take(&mut self.labels_mut().recovered);
                    for (key, patch) in recovered {
                        editor.update(cx, |editor, cx| {
                            editor.restore_patch(key, patch.label, patch.color, w, cx)
                        });
                    }
                } else {
                    self.labels_mut().recovered.clear();
                }
                if read.can_edit
                    && let Some(editor) = &self.labels().editor
                {
                    let editor = editor.clone();
                    if self.labels().focus_first {
                        editor.update(cx, |editor, cx| editor.focus_first(w, cx));
                    }
                    self.labels_mut().queued.clear();
                    // A recovered patch may already have committed before its reply
                    // was lost. Reconcile those fields without resubmitting them.
                    for choice in &read.choices {
                        editor.update(cx, |editor, cx| editor.accept_in(entry(choice), w, cx));
                    }
                    let dirty = editor.read(cx).has_drafts();
                    self.labels_mut().blocked_save = false;
                    self.labels_mut().error = None;
                    if dirty {
                        cx.defer_in(w, move |_, _, cx| {
                            editor.update(cx, |editor, cx| editor.retry_drafts(cx));
                        });
                    }
                }
            }
            _ => {
                self.labels_mut().error =
                    Some("Could not load labels. Retry to check current labels and access.".into())
            }
        }
        if let Some(editor) = &self.labels().editor {
            let error = self.labels().error.clone();
            editor.update(cx, |editor, cx| editor.set_error(error, cx));
        }
        self.labels_updated(w, cx);
    }

    fn label_event(&mut self, event: &StatusLabelEvent, w: &mut Window, cx: &mut Context<Self>) {
        if (self.labels().unreadable || self.labels().storage_failed)
            && !matches!(event, StatusLabelEvent::Recover | StatusLabelEvent::Discard)
        {
            return;
        }
        match event {
            StatusLabelEvent::Edit { key, label, color } => {
                if !self.labels().can_edit {
                    return;
                }
                // A new deliberate edit resumes this editor's retained patches,
                // matching the source's normal autosave after a failed flush.
                self.labels_mut().blocked_save = false;
                self.labels_mut().error = None;
                merge(
                    &mut self.labels_mut().queued,
                    key.clone(),
                    StatusLabelEdit {
                        label: label.clone(),
                        color: color.clone(),
                    },
                );
                self.save_next_label(w, cx);
            }
            StatusLabelEvent::Retry | StatusLabelEvent::Recover => self.read_labels(w, cx),
            StatusLabelEvent::Discard => self.discard_label_draft(w, cx),
            StatusLabelEvent::New => {
                if !self.labels().can_edit {
                    return;
                }
                if let Some(editor) = &self.labels().editor {
                    let count = editor.read(cx).entries().len();
                    if count >= 250 {
                        return;
                    }
                    let editor = editor.clone();
                    let entry = LabelEntry {
                        key: format!("l-{}", Uuid::new_v4()),
                        label: "New label".into(),
                        color: STATUS_LABEL_COLORS[count % STATUS_LABEL_COLORS.len()].into(),
                    };
                    cx.defer_in(w, move |_, w, cx| {
                        editor.update(cx, |editor, cx| editor.insert(entry, w, cx));
                    });
                }
            }
        }
        cx.notify();
    }

    fn save_next_label(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.labels().saving
            || self.labels().blocked_save
            || self.labels().queued.is_empty()
            || !self.labels().can_edit
        {
            return;
        }
        let (key, patch) = self.labels_mut().queued.remove(0);
        self.labels_mut().saving = true;
        if let Some(editor) = &self.labels().editor {
            editor.update(cx, |editor, cx| {
                editor.set_pending(true, cx);
                editor.set_error(None, cx);
            });
        }
        let generation = self.labels().generation;
        let column = self.labels().column;
        let binding = self.labels_binding();
        let board = self.labels_board();
        let executor = cx.background_executor().clone();
        self.labels_mut().request = Some(cx.spawn_in(w, async move |host, cx| {
            let result =
                session::save_status_label(&binding, board, column, &key, &patch, &executor).await;
            let reread = if result.is_err() {
                Some(session::read_status_labels(&binding, board, column, &executor).await)
            } else {
                None
            };
            let _ = host.update_in(cx, |host, w, cx| {
                host.finish_label_save(generation, key, patch, result, reread, w, cx)
            });
        }));
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_label_save(
        &mut self,
        generation: Uuid,
        key: String,
        patch: StatusLabelEdit,
        result: Result<SavedStatusLabel, EditError>,
        reread: Option<Result<StatusLabels, EditError>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.labels().generation {
            return;
        }
        self.labels_mut().saving = false;
        let accepted = match result {
            Ok(saved) => {
                self.accept_label_choice(&saved.choice, saved.revisions, w, cx);
                Some(saved.choice)
            }
            Err(_) => match reread {
                Some(Ok(read)) if read.column_id == self.labels().column => {
                    self.labels_mut().can_edit = read.can_edit;
                    self.accept_labels_read(&read, w, cx);
                    read.choices
                        .into_iter()
                        .find(|choice| choice.key == key && satisfies(choice, &patch))
                }
                _ => None,
            },
        };
        if let Some(choice) = accepted {
            if let Some(editor) = &self.labels().editor {
                editor.update(cx, |editor, cx| editor.accept_in(entry(&choice), w, cx));
            }
            self.labels_mut().error = None;
            self.labels_saved(w, cx);
            self.save_next_label(w, cx);
        } else {
            let newer = std::mem::take(&mut self.labels_mut().queued);
            merge(&mut self.labels_mut().queued, key, patch);
            for (key, patch) in newer {
                merge(&mut self.labels_mut().queued, key, patch);
            }
            self.labels_mut().blocked_save = true;
            self.labels_mut().error = Some(if self.labels().can_edit {
                "Label change not confirmed. Your draft is kept. Retry to review current labels before sending it again.".into()
            } else {
                "Only an Owner can edit labels. Your draft is kept.".into()
            });
        }
        if let Some(editor) = &self.labels().editor {
            let pending = self.labels().saving;
            let error = self.labels().error.clone();
            editor.update(cx, |editor, cx| {
                editor.set_pending(pending, cx);
                editor.set_error(error, cx);
            });
        }
        self.labels_updated(w, cx);
    }

    fn persist_label_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.labels().draft_writing || self.labels().unreadable || self.labels().storage_failed {
            return;
        }
        let Some(key) = self.labels().draft_key.clone() else {
            return;
        };
        let Some(editor) = &self.labels().editor else {
            return;
        };
        let patches: Vec<_> = editor
            .read(cx)
            .drafts()
            .into_iter()
            .map(|(key, label, color)| (key, StatusLabelEdit { label, color }))
            .collect();
        let wanted = if patches.is_empty() {
            None
        } else {
            serde_json::to_string(&patches).ok()
        };
        if wanted == self.labels().retained {
            return;
        }
        let expected = self.labels().retained.clone();
        let binding = self.labels_binding();
        let generation = self.labels().generation;
        self.labels_mut().draft_writing = true;
        self.labels_mut().draft_write = Some(cx.spawn_in(w, async move |host, cx| {
            let result = binding
                .update_label_draft(key.clone(), expected, wanted.clone())
                .await;
            let _ = host.update_in(cx, |host, w, cx| {
                if generation != host.labels().generation
                    || host.labels().draft_key.as_deref() != Some(&key)
                {
                    return;
                }
                host.labels_mut().draft_writing = false;
                if result == Ok(true) {
                    host.labels_mut().retained = wanted;
                    host.persist_label_draft(w, cx);
                } else {
                    host.labels_mut().storage_failed = true;
                    host.labels_mut().blocked_save = true;
                    host.labels_mut().error=Some("The label draft could not be retained or changed in another tab. Keep this editor open and retry label recovery.".into());
                }
                host.labels_updated(w, cx);
            });
        }));
    }

    fn discard_label_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.labels().draft_key.clone() else {
            return;
        };
        let expected = self.labels().retained.clone();
        let binding = self.labels_binding();
        let generation = self.labels().generation;
        self.labels_mut().opening = true;
        self.labels_mut().request = Some(cx.spawn_in(w, async move |host, cx| {
            let result = binding.update_label_draft(key.clone(), expected, None).await;
            let _ = host.update_in(cx, |host, w, cx| {
                if generation != host.labels().generation {
                    return;
                }
                host.labels_mut().opening = false;
                if result == Ok(true) {
                    host.labels_mut().retained = None;
                    host.labels_mut().unreadable = false;
                    host.read_labels(w, cx);
                } else {
                    host.labels_mut().error=Some("The saved label draft changed or could not be discarded. Retry label recovery.".into());
                }
                host.labels_updated(w, cx);
            });
        }));
        cx.notify();
    }

    fn labels_content(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut content = div()
            .id("status-label-content")
            .flex()
            .flex_col()
            .gap_2()
            .w_full();
        if self.labels().opening {
            content = content.child("Loading labels…");
        } else if self.labels().unreadable || self.labels().storage_failed {
            content = content
                .child(if self.labels().unreadable {
                    "The saved label draft could not be read. Its original bytes are kept; no labels were sent."
                } else {
                    "Could not read saved labels. No changes were sent. Retry label recovery."
                })
                .child(
                    Button::new("status-label-recovery")
                        .label("Retry label recovery")
                        .on_click(cx.listener(|host, _, w, cx| host.read_labels(w, cx))),
                )
                .children(self.labels().unreadable.then(|| {
                    Button::new("status-label-discard-draft")
                        .label("Discard saved label draft")
                        .on_click(cx.listener(|host, _, w, cx| host.discard_label_draft(w, cx)))
                }))
                .children(self.labels().error.clone());
        } else if let Some(editor) = &self.labels().editor {
            content = content.child(editor.clone());
        } else if let Some(error) = &self.labels().error {
            content = content
                .child(
                    div()
                        .id("status-label-error")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                )
                .child(
                    Button::new("status-label-read-retry")
                        .label("Retry")
                        .on_click(cx.listener(|host, _, w, cx| host.read_labels(w, cx))),
                );
        }
        content.into_any_element()
    }
}
