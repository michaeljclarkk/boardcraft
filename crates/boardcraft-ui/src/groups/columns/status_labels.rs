//! Column settings host for the shared retained Status-label workflow.
use super::*;
use crate::groups::labels::{Host, Workflow};
use boardcraft_mobile_edit_client::{StatusChoice, StatusLabelRevisions, StatusLabels};

impl ColumnEditor {
    fn apply_status_labels(&mut self, choices: &[StatusChoice]) {
        let Some(column) = self
            .snapshot
            .columns
            .iter_mut()
            .find(|column| column.id == self.id)
        else {
            return;
        };
        for label in &mut column.status_completion {
            if let Some(choice) = choices.iter().find(|choice| choice.key == label.key) {
                label.label = choice.label.clone();
            }
        }
    }
}

impl Host for ColumnEditor {
    fn labels(&self) -> &Workflow {
        self.labels
            .as_ref()
            .expect("label settings only exist for an opened Status column")
    }

    fn labels_mut(&mut self) -> &mut Workflow {
        self.labels
            .as_mut()
            .expect("label settings only exist for an opened Status column")
    }

    fn labels_binding(&self) -> session::Session {
        self.binding.clone()
    }

    fn labels_board(&self) -> Uuid {
        self.board
    }

    fn labels_generation(&self) -> Uuid {
        self.labels_generation
    }

    fn labels_focus_first(&self) -> bool {
        false
    }

    /// Column settings is 560px wide on desktop, so the source's auto-fit grid
    /// shows three label fields per row there.
    fn labels_columns(&self) -> usize {
        if self.presentation.is_touch() { 2 } else { 3 }
    }

    /// The settings form scrolls as a whole, like the reference dialog body.
    fn labels_scrollable(&self) -> bool {
        false
    }

    fn accept_labels_read(&mut self, read: &StatusLabels, _: &mut Window, _: &mut Context<Self>) {
        self.apply_status_labels(&read.choices);
    }

    fn accept_label_choice(
        &mut self,
        choice: &StatusChoice,
        revisions: Option<StatusLabelRevisions>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(revisions) = revisions
            && revisions.is_valid()
            && self.snapshot.board_revision == revisions.previous_board_revision
            && self
                .snapshot
                .columns
                .iter()
                .find(|column| column.id == self.id)
                .is_some_and(|column| column.revision == revisions.previous_column_revision)
        {
            self.snapshot.board_revision = revisions.board_revision;
            if let Some(column) = self
                .snapshot
                .columns
                .iter_mut()
                .find(|column| column.id == self.id)
            {
                column.revision = revisions.column_revision;
            }
            self.column_revision = revisions.column_revision;
        }
        self.apply_status_labels(std::slice::from_ref(choice));
        if let Some(revisions) = revisions
            && revisions.is_valid()
        {
            let column = self.id;
            let _ = self.owner.update(cx, |table, cx| {
                table.accept_status_label_revisions(column, revisions);
                table.status.apply_external_label(column, choice);
                cx.notify();
            });
        }
    }

    /// The accepted patch already repainted the open table in place; a board
    /// reload here would rebuild the rows underneath the open dialog.
    fn labels_saved(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }
}
