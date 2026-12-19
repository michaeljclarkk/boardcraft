//! Owner-only board organization for the shared UI: the board-list row menu's
//! dialogs, the board heading actions, archived board recovery, and the
//! archive/delete confirmation. Hosts supply only `WorkspaceTransport`.
use super::*;
use boardcraft_client::{
    BoardRecord, ChangeBoardState, CopyBoardStructure, MoveBoard, RenameBoard, SetBoardAccess,
    SetBoardFolder, SetBoardTemplate,
};
use gpui_kit::{
    AnyElement, Hsla, ListSizingBehavior, Pixels, Size, TestSupportExt, WeakEntity,
    assets::IconName,
    component::{VirtualListScrollHandle, checkbox::Checkbox, v_virtual_list},
    px, size,
};

mod integrations;
pub(crate) use integrations::BoardIntegrationsDialog;

const NAME_LIMIT: usize = 160;
pub(super) const STATE_ARCHIVED: &str = "archived";
pub(super) const STATE_DELETED: &str = "deleted";

/// One owner-scoped command in the board heading's `...` menu, in menu
/// order. The mobile action sheet lists the same commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BoardHeadingAction {
    ActivityLog,
    Integrate,
    ImportItems,
    Rename,
    ImportData,
    Recovery,
    Archive,
    Delete,
}

impl BoardHeadingAction {
    pub(super) const ALL: [Self; 8] = [
        Self::ActivityLog,
        Self::Integrate,
        Self::ImportItems,
        Self::Rename,
        Self::ImportData,
        Self::Recovery,
        Self::Archive,
        Self::Delete,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::ActivityLog => "Activity log",
            Self::Integrate => "Integrate",
            Self::ImportItems => "Import items",
            Self::Rename => "Rename board",
            Self::ImportData => "Import data to a new board",
            Self::Recovery => "Archived & deleted content",
            Self::Archive => "Archive board",
            Self::Delete => "Delete board",
        }
    }

    pub(super) fn mobile_id(self) -> &'static str {
        match self {
            Self::ActivityLog => "mobile-board-actions-activity",
            Self::Integrate => "mobile-board-actions-integrate",
            Self::ImportItems => "mobile-board-actions-import-items",
            Self::Rename => "mobile-board-actions-rename",
            Self::ImportData => "mobile-board-actions-import-data",
            Self::Recovery => "mobile-board-actions-archived",
            Self::Archive => "mobile-board-actions-archive",
            Self::Delete => "mobile-board-actions-delete",
        }
    }

    pub(super) fn disabled(self, owner: bool, can_import: bool, has_board: bool) -> bool {
        match self {
            Self::ActivityLog | Self::Recovery => !has_board,
            Self::Integrate => !has_board,
            Self::ImportData => !owner,
            Self::ImportItems => !owner || !can_import,
            Self::Rename | Self::Archive | Self::Delete => !owner,
        }
    }
}

/// One organization command from the application `BoardOrganizationDialog`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BoardCommand {
    MoveToWorkspace,
    MoveToFolder,
    MoveToTemplate,
    ConvertToBoard,
    Duplicate,
    SaveAsTemplate,
    UseTemplate,
    ChangeType,
}

impl BoardCommand {
    fn label(self) -> &'static str {
        match self {
            Self::MoveToWorkspace => "Move to workspace",
            Self::MoveToFolder => "Move to folder",
            Self::MoveToTemplate => "Move to template",
            Self::ConvertToBoard => "Convert to board",
            Self::Duplicate => "Duplicate",
            Self::SaveAsTemplate => "Save as a template",
            Self::UseTemplate => "Use template",
            Self::ChangeType => "Change type",
        }
    }

    fn copying(self) -> bool {
        matches!(
            self,
            Self::Duplicate | Self::SaveAsTemplate | Self::UseTemplate
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoardCopyContent {
    Structure,
    Items,
}

impl BoardCopyContent {
    fn label(self) -> &'static str {
        match self {
            Self::Structure => "Structure only",
            Self::Items => "Structure and items",
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Structure => "structure",
            Self::Items => "items",
        }
    }
}

fn board_reason(error: &EditError) -> String {
    match error {
        EditError::PermissionDenied => "Only owners can change this board.".into(),
        EditError::Missing => "This board is no longer available.".into(),
        EditError::Conflict => "This board changed. Close this dialog and try again.".into(),
        EditError::InvalidDraft => "Check the values and try again.".into(),
        error => home::reason(error).into(),
    }
}

fn error_notice(error: Option<&EditError>, cx: &App) -> Option<impl IntoElement> {
    error.map(|error| {
        div()
            .id("board-dialog-error")
            .test_support()
            .role(Role::Alert)
            .text_color(cx.theme().danger)
            .child(board_reason(error))
    })
}

impl Workspace {
    /// True for an account-wide owner. The catalogue read carries
    /// `can_create_board`, which the host sets only for `Role::Owner`.
    pub(super) fn is_owner(&self) -> bool {
        self.home.as_ref().is_some_and(|home| home.can_create_board)
    }

    pub(super) fn board_entry(&self, board: Uuid) -> Option<BoardRecord> {
        self.boards.iter().find(|entry| entry.id == board).cloned()
    }

    pub(super) fn board_workspace_choices(&self) -> Vec<(Uuid, String)> {
        self.home
            .as_ref()
            .map(|home| {
                home.workspaces
                    .iter()
                    .filter(|workspace| workspace.is_active())
                    .map(|workspace| (workspace.id, workspace.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Reload the navigation catalogue after an organization write.
    pub(super) fn reload_board_catalogue(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let request = self.services.list_boards();
        cx.spawn_in(w, async move |view, cx| {
            let boards = request.await;
            let _ = view.update_in(cx, |view, w, cx| {
                match boards {
                    Ok(boards) => {
                        view.boards = boards;
                        let selected = view.destination.map(|destination| destination.board_id);
                        let boards = view.boards.clone();
                        view.navigation.update(cx, |navigation, cx| {
                            navigation.loaded(Some(&boards), selected, false, w, cx)
                        });
                        if let Some(table) = view.table.clone() {
                            view.set_table_selection_boards(&table, cx);
                        }
                    }
                    Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The product's board Integrate surface: a catalogue of templates and the
    /// saved integrations of this board, with the owner's accepted record saved
    /// at its revision. Provider delivery belongs to the integration service.
    pub(super) fn open_board_integrations(
        &mut self,
        board: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.board_integrations.is_some() {
            return;
        }
        let Some(entry) = self.board_entry(board) else {
            return;
        };
        let (groups, columns) = self
            .table
            .as_ref()
            .map(|table| table.read(cx).integration_destinations())
            .unwrap_or_default();
        let owner = cx.weak_entity();
        let view = cx.new(|cx| {
            BoardIntegrationsDialog::new(
                owner.clone(),
                self.services.clone(),
                entry,
                groups,
                columns,
                self.presentation.is_touch(),
                w,
                cx,
            )
        });
        self.board_integrations = Some(view.clone());
        let dialog_view = view.clone();
        w.open_dialog(cx, move |dialog, _, cx| {
            let saving = dialog_view.read(cx).saving;
            let close_owner = owner.clone();
            let close_view = dialog_view.clone();
            let cancel_view = dialog_view.clone();
            let footer_view = dialog_view.clone();
            let mut dialog = dialog
                .title(dialog_view.read(cx).title())
                .centered()
                .width(px(if dialog_view.read(cx).touch {
                    360.
                } else {
                    620.
                }))
                .overlay_closable(!saving)
                .close_button(!saving)
                .keyboard(!saving)
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, _, cx| !cancel_view.read(cx).saving)
                .on_close(move |_, _, cx| {
                    let _ = close_owner.update(cx, |owner, cx| {
                        if owner.board_integrations.as_ref() == Some(&close_view) {
                            owner.board_integrations = None;
                            cx.notify();
                        }
                    });
                });
            // Editor actions live in the dialog's own footer, outside the
            // scrolling body, so Save and Discard stay with the accepted
            // dialog rather than the editor content.
            if dialog_view.read(cx).has_draft() {
                let discard_view = footer_view.clone();
                let save_view = footer_view.clone();
                let saving = dialog_view.read(cx).saving;
                let can_save = dialog_view.read(cx).can_save();
                dialog = dialog.footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("integration-discard")
                                .outline()
                                .small()
                                .label("Discard")
                                .disabled(saving)
                                .on_click(move |_, w, cx| {
                                    discard_view.update(cx, |view, cx| view.discard(w, cx));
                                }),
                        )
                        .child(
                            Button::new("integration-save")
                                .primary()
                                .small()
                                .label(if saving {
                                    "Saving…"
                                } else {
                                    "Save integration"
                                })
                                .disabled(saving || !can_save)
                                .on_click(move |_, w, cx| {
                                    save_view.update(cx, |view, cx| view.submit(w, cx));
                                }),
                        ),
                );
            }
            dialog.child(dialog_view.clone())
        });
        cx.notify();
    }

    /// The board heading's `...` menu, beside the title.
    pub(super) fn board_actions_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let board = self.destination.map(|destination| destination.board_id);
        let owner = self.is_owner();
        let can_import = self
            .table
            .as_ref()
            .is_some_and(|table| table.read(cx).item_import_source().is_some());
        Button::new("board-heading-actions")
            .ghost()
            .icon(IconName::Ellipsis)
            .accessibility_label("Board actions")
            .disabled(self.is_busy(cx))
            .dropdown_menu(move |menu, _, _| {
                BoardHeadingAction::ALL
                    .into_iter()
                    .fold(menu, |menu, action| {
                        let weak = weak.clone();
                        menu.item(
                            PopupMenuItem::new(action.label())
                                .disabled(action.disabled(owner, can_import, board.is_some()))
                                .on_click(move |_, w, cx| {
                                    let _ = weak.update(cx, |view, cx| {
                                        view.run_board_heading_action(action, board, w, cx)
                                    });
                                }),
                        )
                    })
            })
    }

    pub(super) fn run_board_heading_action(
        &mut self,
        action: BoardHeadingAction,
        board: Option<Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            BoardHeadingAction::ActivityLog => {
                if let Some(board) = board {
                    self.open_activity(board, None, "Activity Log".into(), w, cx);
                }
            }
            BoardHeadingAction::ImportItems => self.open_item_import(w, cx),
            BoardHeadingAction::Rename => {
                if let Some(board) = board {
                    self.open_board_rename(board, w, cx);
                }
            }
            BoardHeadingAction::Recovery => {
                if let Some(table) = self.table.clone() {
                    table.update(cx, |table, cx| table.open_archived_content(w, cx));
                }
            }
            BoardHeadingAction::Archive => {
                if let Some(board) = board {
                    self.open_board_state_confirm(board, STATE_ARCHIVED, w, cx);
                }
            }
            BoardHeadingAction::Delete => {
                if let Some(board) = board {
                    self.open_board_state_confirm(board, STATE_DELETED, w, cx);
                }
            }
            BoardHeadingAction::Integrate => {
                if let Some(board) = board {
                    self.open_board_integrations(board, w, cx);
                }
            }
            BoardHeadingAction::ImportData => {
                if let Some(workspace) = board
                    .and_then(|board| self.board_entry(board))
                    .map(|entry| entry.workspace_id)
                {
                    self.open_new_board_for_import(workspace, w, cx);
                }
            }
        }
    }

    pub(super) fn board_row_action(
        &mut self,
        board: Uuid,
        action: crate::navigation::BoardRowAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.board_entry(board) else {
            return;
        };
        use crate::navigation::BoardRowAction as Row;
        match action {
            Row::Rename => self.open_board_rename(board, w, cx),
            Row::MoveToFolder => {
                self.open_board_organization(BoardCommand::MoveToFolder, entry, w, cx)
            }
            Row::MoveToWorkspace => {
                self.open_board_organization(BoardCommand::MoveToWorkspace, entry, w, cx)
            }
            Row::MoveToTemplate => {
                self.open_board_organization(BoardCommand::MoveToTemplate, entry, w, cx)
            }
            Row::ConvertToBoard => {
                self.open_board_organization(BoardCommand::ConvertToBoard, entry, w, cx)
            }
            Row::ChangeType => self.open_board_organization(BoardCommand::ChangeType, entry, w, cx),
            Row::Duplicate => self.open_board_organization(BoardCommand::Duplicate, entry, w, cx),
            Row::SaveAsTemplate => {
                self.open_board_organization(BoardCommand::SaveAsTemplate, entry, w, cx)
            }
            Row::UseTemplate => {
                self.open_board_organization(BoardCommand::UseTemplate, entry, w, cx)
            }
            Row::ToggleFavorite => self.toggle_board_favorite(entry, w, cx),
            Row::Archive => self.open_board_state_confirm(board, STATE_ARCHIVED, w, cx),
            Row::Delete => self.open_board_state_confirm(board, STATE_DELETED, w, cx),
            Row::Recovery => self.open_board_recovery(w, cx),
        }
    }

    fn toggle_board_favorite(
        &mut self,
        entry: BoardRecord,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let services = self.services.clone();
        let favorite = !entry.favorite;
        cx.spawn_in(w, async move |view, cx| {
            let result = services.set_board_favorite(entry.id, favorite).await;
            let _ = view.update_in(cx, |view, w, cx| match result {
                Ok(()) => view.reload_board_catalogue(w, cx),
                Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                Err(error) => {
                    view.message = format!("Could not update favorites. {}", home::reason(&error));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn open_board_organization(
        &mut self,
        command: BoardCommand,
        entry: BoardRecord,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) || self.board_organization.is_some() {
            return;
        }
        let destinations = self
            .board_workspace_choices()
            .into_iter()
            .filter(|(id, _)| *id != entry.workspace_id)
            .collect();
        let touch = self.presentation.is_touch();
        let owner = cx.weak_entity();
        let view = cx.new(|cx| {
            BoardOrganizationDialog::new(
                owner.clone(),
                self.services.clone(),
                entry,
                command,
                destinations,
                touch,
                w,
                cx,
            )
        });
        self.board_organization = Some(view.clone());
        let dialog_view = view.clone();
        w.open_dialog(cx, move |dialog, _, cx| {
            let saving = dialog_view.read(cx).saving;
            let close_owner = owner.clone();
            let close_view = dialog_view.clone();
            let cancel_view = dialog_view.clone();
            dialog
                .title(dialog_view.read(cx).command.label())
                .centered()
                .width(px(if dialog_view.read(cx).touch {
                    340.
                } else {
                    520.
                }))
                .overlay_closable(!saving)
                .close_button(!saving)
                .keyboard(!saving)
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, _, cx| !cancel_view.read(cx).saving)
                .on_close(move |_, _, cx| {
                    let _ = close_owner.update(cx, |owner, cx| {
                        if owner.board_organization.as_ref() == Some(&close_view) {
                            owner.board_organization = None;
                            cx.notify();
                        }
                    });
                })
                .child(dialog_view.clone())
        });
        cx.notify();
    }

    pub(super) fn open_board_rename(
        &mut self,
        board: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) || self.board_name.is_some() {
            return;
        }
        let Some(entry) = self.board_entry(board) else {
            return;
        };
        let owner = cx.weak_entity();
        let view = cx.new(|cx| {
            BoardNameDialog::new(
                owner.clone(),
                self.services.clone(),
                entry,
                self.presentation.is_touch(),
                w,
                cx,
            )
        });
        self.board_name = Some(view.clone());
        let name = view.read(cx).name.clone();
        let dialog_view = view.clone();
        w.open_dialog(cx, move |dialog, _, cx| {
            let saving = dialog_view.read(cx).saving;
            let close_owner = owner.clone();
            let close_view = dialog_view.clone();
            let cancel_view = dialog_view.clone();
            dialog
                .title("Rename board")
                .centered()
                .width(px(if dialog_view.read(cx).touch {
                    340.
                } else {
                    480.
                }))
                .overlay_closable(!saving)
                .close_button(!saving)
                .keyboard(!saving)
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, _, cx| !cancel_view.read(cx).saving)
                .on_close(move |_, _, cx| {
                    let _ = close_owner.update(cx, |owner, cx| {
                        if owner.board_name.as_ref() == Some(&close_view) {
                            owner.board_name = None;
                            cx.notify();
                        }
                    });
                })
                .child(dialog_view.clone())
        });
        name.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    pub(super) fn open_board_state_confirm(
        &mut self,
        board: Uuid,
        state: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.board_state.is_some() {
            return;
        }
        let Some(entry) = self.board_entry(board) else {
            return;
        };
        let owner = cx.weak_entity();
        let view = cx.new(|cx| {
            BoardStateConfirm::new(
                owner.clone(),
                self.services.clone(),
                entry,
                state,
                self.presentation.is_touch(),
                cx,
            )
        });
        self.board_state = Some(view.clone());
        let dialog_view = view.clone();
        w.open_dialog(cx, move |dialog, _, cx| {
            let saving = dialog_view.read(cx).saving;
            let close_owner = owner.clone();
            let close_view = dialog_view.clone();
            let cancel_view = dialog_view.clone();
            let title = if dialog_view.read(cx).archiving() {
                "Archive this board?"
            } else {
                "Delete this board?"
            };
            dialog
                .title(title)
                .centered()
                .width(px(if dialog_view.read(cx).touch {
                    340.
                } else {
                    480.
                }))
                .overlay_closable(!saving)
                .close_button(!saving)
                .keyboard(!saving)
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, _, cx| !cancel_view.read(cx).saving)
                .on_close(move |_, _, cx| {
                    let _ = close_owner.update(cx, |owner, cx| {
                        if owner.board_state.as_ref() == Some(&close_view) {
                            owner.board_state = None;
                            cx.notify();
                        }
                    });
                })
                .child(dialog_view.clone())
        });
        cx.notify();
    }

    pub(super) fn open_board_recovery(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.board_recovery.is_some() {
            return;
        }
        let Some(workspace) = self.navigation.read(cx).current_workspace().or_else(|| {
            self.destination
                .and_then(|d| self.board_entry(d.board_id))
                .map(|entry| entry.workspace_id)
        }) else {
            return;
        };
        self.open_workspace_recovery(workspace, None, w, cx);
    }

    pub(super) fn open_workspace_recovery(
        &mut self,
        workspace: Uuid,
        target: Option<Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.board_recovery.is_some() {
            return;
        }
        let owner = cx.weak_entity();
        let view = cx.new(|cx| {
            BoardRecoveryDialog::new(
                owner.clone(),
                self.services.clone(),
                workspace,
                target,
                self.presentation.is_touch(),
                w,
                cx,
            )
        });
        self.board_recovery = Some(view.clone());
        let dialog_view = view.clone();
        w.open_dialog(cx, move |dialog, _, cx| {
            let saving = dialog_view.read(cx).saving();
            let close_owner = owner.clone();
            let close_view = dialog_view.clone();
            let cancel_view = dialog_view.clone();
            dialog
                .title("Archived & deleted boards")
                .centered()
                .width(px(if dialog_view.read(cx).touch {
                    340.
                } else {
                    560.
                }))
                .overlay_closable(!saving)
                .close_button(!saving)
                .keyboard(!saving)
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, _, cx| !cancel_view.read(cx).saving())
                .on_close(move |_, _, cx| {
                    let _ = close_owner.update(cx, |owner, cx| {
                        if owner.board_recovery.as_ref() == Some(&close_view) {
                            owner.board_recovery = None;
                            cx.notify();
                        }
                    });
                })
                .child(dialog_view.clone())
        });
        cx.notify();
    }

    pub(super) fn dismiss_board_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.board_organization.is_some()
            || self.board_name.is_some()
            || self.board_state.is_some()
            || self.board_recovery.is_some()
            || self.board_integrations.is_some();
        if !open {
            return false;
        }
        let busy = self
            .board_organization
            .as_ref()
            .is_some_and(|dialog| dialog.read(cx).saving)
            || self
                .board_name
                .as_ref()
                .is_some_and(|dialog| dialog.read(cx).saving)
            || self
                .board_state
                .as_ref()
                .is_some_and(|dialog| dialog.read(cx).saving)
            || self
                .board_recovery
                .as_ref()
                .is_some_and(|dialog| dialog.read(cx).saving())
            || self
                .board_integrations
                .as_ref()
                .is_some_and(|dialog| dialog.read(cx).saving);
        if !busy {
            self.board_organization = None;
            self.board_name = None;
            self.board_state = None;
            self.board_recovery = None;
            self.board_integrations = None;
            w.close_dialog(cx);
            cx.notify();
        }
        true
    }

    /// Apply an accepted organization record to the open board, then reload the
    /// catalogue. Archiving or deleting the open board leaves it.
    pub(super) fn accept_board_change(
        &mut self,
        record: BoardRecord,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let removed = !matches!(
            record.state.to_ascii_lowercase().as_str(),
            "active" | "staging"
        );
        let id = record.id;
        if let Some(board) = self.boards.iter_mut().find(|board| board.id == id) {
            *board = record;
        }
        if removed && self.destination.is_some_and(|d| d.board_id == id) {
            self.navigate(None, w, cx);
        } else {
            self.reload_board_catalogue(w, cx);
        }
    }
}

// ---------------------------------------------------------------------------
// Move / change type / duplicate / template dialog
// ---------------------------------------------------------------------------

pub(super) struct BoardOrganizationDialog {
    owner: WeakEntity<Workspace>,
    services: Rc<dyn WorkspaceTransport>,
    entry: BoardRecord,
    command: BoardCommand,
    touch: bool,
    destinations: Vec<(Uuid, String)>,
    destination: Option<Uuid>,
    folders: Vec<String>,
    folders_failed: bool,
    folder: Entity<InputState>,
    name: Entity<InputState>,
    content: BoardCopyContent,
    access_type: String,
    people: Vec<DirectoryUser>,
    people_failed: bool,
    members: Vec<Uuid>,
    copy_id: Uuid,
    saving: bool,
    error: Option<EditError>,
    _name_events: Subscription,
    _folder_events: Subscription,
}

impl BoardOrganizationDialog {
    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn new(
        owner: WeakEntity<Workspace>,
        services: Rc<dyn WorkspaceTransport>,
        entry: BoardRecord,
        command: BoardCommand,
        destinations: Vec<(Uuid, String)>,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_name = match command {
            BoardCommand::Duplicate => format!("{} (copy)", entry.name),
            BoardCommand::SaveAsTemplate => format!("{} template", entry.name),
            _ => entry.name.clone(),
        };
        let name = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(initial_name)
                .validate(|value, _| value.encode_utf16().count() <= NAME_LIMIT)
        });
        let folder = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(entry.folder.clone().unwrap_or_default())
                .placeholder("Workspace root")
                .validate(|value, _| value.encode_utf16().count() <= NAME_LIMIT)
        });
        let name_events = cx.subscribe_in(&name, w, |view, _, event, w, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            } else if matches!(event, InputEvent::PressEnter { .. }) {
                view.submit(w, cx);
            }
        });
        let folder_events = cx.subscribe(&folder, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let dialog = Self {
            owner,
            services: services.clone(),
            entry: entry.clone(),
            command,
            touch,
            destination: None,
            destinations,
            folders: Vec::new(),
            folders_failed: false,
            folder,
            name,
            content: if command == BoardCommand::Duplicate {
                BoardCopyContent::Items
            } else {
                BoardCopyContent::Structure
            },
            access_type: entry.access_type.clone(),
            people: Vec::new(),
            people_failed: false,
            members: entry.subscriber_ids.clone(),
            copy_id: Uuid::new_v4(),
            saving: false,
            error: None,
            _name_events: name_events,
            _folder_events: folder_events,
        };
        if dialog.command == BoardCommand::MoveToFolder {
            let services = services.clone();
            let workspace = entry.workspace_id;
            cx.spawn_in(w, async move |view, cx| {
                let details = services.workspace_details(workspace).await;
                let _ = view.update(cx, |view, cx| {
                    match details {
                        Ok(details) => {
                            let mut folders: Vec<String> = details
                                .assets
                                .into_iter()
                                .filter_map(|asset| asset.folder)
                                .collect();
                            folders.sort_by_key(|folder| folder.to_lowercase());
                            folders.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
                            view.folders = folders;
                        }
                        Err(_) => view.folders_failed = true,
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        if dialog.command == BoardCommand::ChangeType {
            let services = services.clone();
            let board = entry.id;
            cx.spawn_in(w, async move |view, cx| {
                let (people, record) =
                    futures::join!(services.people(String::new()), services.board_record(board));
                let _ = view.update(cx, |view, cx| {
                    match people {
                        Ok(people) => view.people = people,
                        Err(_) => view.people_failed = true,
                    }
                    // The board's own record is the accepted access type,
                    // revision and subscriber list. Reading it here keeps the
                    // preselect independent of which catalogue field (or how
                    // old a catalogue entry) the list was built from.
                    if let Ok(record) = record {
                        view.entry = record.clone();
                        view.access_type = record.access_type;
                        view.members = record.subscriber_ids;
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        dialog
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let revision = self.entry.revision;
        let board = self.entry.id;
        let name = self.name.read(cx).value().trim().to_owned();
        if self.command.copying() && name.is_empty() {
            return;
        }
        if self.command == BoardCommand::MoveToWorkspace && self.destination.is_none() {
            return;
        }
        let services = self.services.clone();
        let command = self.command;
        let folder = self.folder.read(cx).value().trim().to_owned();
        let folder = (!folder.is_empty()).then_some(folder);
        let content = self.content;
        let access_type = self.access_type.clone();
        let members = self.members.clone();
        let people = self.people.clone();
        let copy_id = self.copy_id;
        let destination = self.destination;
        self.saving = true;
        self.error = None;
        let owner = self.owner.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = match command {
                BoardCommand::MoveToWorkspace => {
                    let workspace_id = destination.unwrap_or_default();
                    services
                        .move_board(
                            board,
                            MoveBoard {
                                workspace_id,
                                revision,
                            },
                        )
                        .await
                }
                BoardCommand::MoveToFolder => {
                    services
                        .set_board_folder(
                            board,
                            SetBoardFolder {
                                folder: folder.clone(),
                                revision,
                            },
                        )
                        .await
                }
                BoardCommand::ChangeType => {
                    let subscriber_ids = if access_type == "main" {
                        Vec::new()
                    } else {
                        members
                            .iter()
                            .copied()
                            .filter(|id| {
                                access_type == "shareable"
                                    || people
                                        .iter()
                                        .find(|p| p.id == *id)
                                        .is_none_or(|p| !p.role.eq_ignore_ascii_case("guest"))
                            })
                            .collect()
                    };
                    services
                        .set_board_access(
                            board,
                            SetBoardAccess {
                                access_type: access_type.clone(),
                                subscriber_ids,
                                revision,
                            },
                        )
                        .await
                }
                BoardCommand::MoveToTemplate | BoardCommand::ConvertToBoard => {
                    services
                        .set_board_template(
                            board,
                            SetBoardTemplate {
                                template: command == BoardCommand::MoveToTemplate,
                                revision,
                            },
                        )
                        .await
                }
                BoardCommand::Duplicate
                | BoardCommand::SaveAsTemplate
                | BoardCommand::UseTemplate => {
                    services
                        .copy_board_structure(
                            board,
                            CopyBoardStructure {
                                id: copy_id,
                                name: name.clone(),
                                revision,
                                content: content.wire().into(),
                                template: command == BoardCommand::SaveAsTemplate,
                            },
                        )
                        .await
                }
            };
            let _ = view.update_in(cx, |view, w, cx| {
                view.saving = false;
                match result {
                    Ok(record) => {
                        view.close(w, cx);
                        let _ =
                            owner.update(cx, |owner, cx| owner.accept_board_change(record, w, cx));
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            let _ =
                                owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        }
                        view.error = Some(error);
                        cx.notify();
                        w.refresh();
                    }
                }
            });
        })
        .detach();
        cx.notify();
        w.refresh();
    }

    fn close(&self, w: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let _ = self.owner.update(cx, |owner, cx| {
            if owner.board_organization.as_ref() == Some(&entity) {
                owner.board_organization = None;
                w.close_dialog(cx);
                cx.notify();
            }
        });
    }

    fn choice(
        &self,
        id: &'static str,
        label: &'static str,
        current: String,
        choices: Vec<(String, String)>,
        change: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        choice_button(
            cx.weak_entity(),
            id,
            label,
            current,
            choices,
            self.saving,
            change,
        )
    }
}

/// One full-width outline button that opens a menu of choices. The board
/// organization and Integrate editors share this single control.
fn choice_button<T, F>(
    owner: WeakEntity<T>,
    id: &'static str,
    label: &'static str,
    current: String,
    choices: Vec<(String, String)>,
    disabled: bool,
    change: F,
) -> impl IntoElement
where
    T: 'static,
    F: Fn(&mut T, String, &mut Window, &mut Context<T>) + 'static,
{
    let change = Rc::new(change);
    Button::new(id)
        .outline()
        .justify_start()
        .w_full()
        .label(current)
        .accessibility_label(label)
        .icon(IconName::ChevronDown)
        .disabled(disabled)
        .dropdown_menu(move |menu, _, _| {
            choices
                .iter()
                .fold(menu.scrollable(true), |menu, (value, title)| {
                    let value = value.clone();
                    let owner = owner.clone();
                    let change = change.clone();
                    menu.item(PopupMenuItem::new(title.clone()).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |view, cx| change(view, value.clone(), w, cx));
                    }))
                })
        })
}

impl Render for BoardOrganizationDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.muted_foreground;
        let border = theme.border;
        let saving = self.saving;
        let body = div().flex().flex_col().gap_3().py_4();
        let mut body = body.children(error_notice(self.error.as_ref(), cx)).child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(self.entry.name.clone()),
        );
        match self.command {
            BoardCommand::MoveToWorkspace => {
                let label = self
                    .destination
                    .and_then(|id| {
                        self.destinations
                            .iter()
                            .find(|(candidate, _)| *candidate == id)
                            .map(|(_, name)| name.clone())
                    })
                    .unwrap_or_else(|| {
                        if self.destinations.is_empty() {
                            "No other active workspaces".into()
                        } else {
                            "Choose a workspace".into()
                        }
                    });
                let choices = self
                    .destinations
                    .iter()
                    .map(|(id, name)| (id.to_string(), name.clone()))
                    .collect();
                let choice = self.choice(
                    "board-destination-workspace",
                    "Destination workspace",
                    label,
                    choices,
                    |view, value, _, cx| {
                        view.destination = Uuid::parse_str(&value).ok();
                        cx.notify();
                    },
                    cx,
                );
                body = body.child(field("Destination workspace", choice));
            }
            BoardCommand::MoveToFolder => {
                let mut folder_field = div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Folder"))
                    .child(
                        Input::new(&self.folder)
                            .id("board-folder-input")
                            .aria_label("Folder")
                            .h(px(38.))
                            .disabled(saving),
                    );
                if !self.folders.is_empty() {
                    let choices = self
                        .folders
                        .iter()
                        .map(|folder| (folder.clone(), folder.clone()))
                        .collect();
                    let choice = self.choice(
                        "board-existing-folder",
                        "Existing folders",
                        "Existing folders".into(),
                        choices,
                        |view, folder, w, cx| {
                            view.folder.update(cx, |input, cx| {
                                input.set_value(folder, w, cx);
                            });
                        },
                        cx,
                    );
                    folder_field = folder_field.child(choice);
                }
                if self.folders_failed {
                    folder_field = folder_field.child(
                        div()
                            .text_sm()
                            .text_color(secondary)
                            .child("Existing folders could not be loaded. Enter a folder name."),
                    );
                }
                body = body.child(folder_field).child(
                    div()
                        .text_sm()
                        .text_color(secondary)
                        .child("Choose an existing folder or enter a new folder name."),
                );
            }
            BoardCommand::Duplicate | BoardCommand::SaveAsTemplate | BoardCommand::UseTemplate => {
                let include = self.choice(
                    "board-copy-content",
                    "Include",
                    self.content.label().into(),
                    vec![
                        (
                            "structure".into(),
                            BoardCopyContent::Structure.label().into(),
                        ),
                        ("items".into(), BoardCopyContent::Items.label().into()),
                    ],
                    |view, value, _, cx| {
                        view.content = if value == "structure" {
                            BoardCopyContent::Structure
                        } else {
                            BoardCopyContent::Items
                        };
                        cx.notify();
                    },
                    cx,
                );
                body = body
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Name"))
                            .child(
                                Input::new(&self.name)
                                    .id("board-copy-name")
                                    .aria_label("Name")
                                    .h(px(38.))
                                    .disabled(saving),
                            ),
                    )
                    .child(field("Include", include))
                    .child(div().text_sm().text_color(secondary).child(
                        "Copies retain board access, saved views, groups, columns and labels. \
                         Item copies include subitems, cell values and files. Automations and \
                         integrations stay on the source board.",
                    ));
            }
            BoardCommand::MoveToTemplate => {
                body = body.child(div().child(
                    "Keep this board and its items as a reusable template. New boards created \
                         from it start with its structure.",
                ));
            }
            BoardCommand::ConvertToBoard => {
                body =
                    body.child(div().child("Return this template to regular workspace content."));
            }
            BoardCommand::ChangeType => {
                let selected = match self.access_type.as_str() {
                    "private" => "Private",
                    "shareable" => "Shareable",
                    _ => "Main",
                };
                let choice = self.choice(
                    "board-access-type",
                    "Board type",
                    selected.into(),
                    vec![
                        ("main".into(), "Main".into()),
                        ("private".into(), "Private".into()),
                        ("shareable".into(), "Shareable".into()),
                    ],
                    |view, value, _, cx| {
                        view.access_type = value;
                        cx.notify();
                    },
                    cx,
                );
                let explanation = match self.access_type.as_str() {
                    "private" => {
                        "Administrators, the board creator and selected internal accounts can \
                         access this board."
                    }
                    "shareable" => {
                        "Administrators, the board creator and selected accounts can access this \
                         board. Invited guests have read-only access."
                    }
                    _ => "All internal accounts can access this board.",
                };
                body = body
                    .child(field("Board type", choice))
                    .child(div().text_sm().text_color(secondary).child(explanation));
                if self.access_type != "main" {
                    let shareable = self.access_type == "shareable";
                    let members = self.members.clone();
                    let people = self.people.clone();
                    let weak = cx.weak_entity();
                    let options = people
                        .into_iter()
                        .filter(|person| {
                            !person.role.eq_ignore_ascii_case("owner")
                                && (shareable || !person.role.eq_ignore_ascii_case("guest"))
                        })
                        .map(|person| {
                            let selected = members.contains(&person.id);
                            let id = person.id;
                            let weak = weak.clone();
                            Checkbox::new(SharedString::from(format!(
                                "board-subscriber-{}",
                                person.id
                            )))
                            .label(SharedString::from(format!(
                                "{} ({})",
                                person.username, person.role
                            )))
                            .checked(selected)
                            .on_click(move |checked, _, cx| {
                                let _ = weak.update(cx, |view, cx| {
                                    view.members.retain(|member| *member != id);
                                    if *checked {
                                        view.members.push(id);
                                    }
                                    cx.notify();
                                });
                            })
                        });
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Board subscribers"),
                            )
                            .children(options)
                            .children(self.people_failed.then(|| {
                                div().text_sm().text_color(secondary).child(
                                    "The people directory could not be loaded. Type only saves \
                                     the board type.",
                                )
                            })),
                    );
                }
            }
        }
        let mut actions = div().flex().justify_end().gap_3();
        if self.touch {
            actions = actions.flex_col().w_full();
        }
        let entity = cx.entity();
        let cancel = entity.clone();
        let submit = entity.clone();
        let submit_label = if saving {
            "Saving…"
        } else {
            self.command.label()
        };
        let submit_disabled = saving
            || (self.command == BoardCommand::MoveToWorkspace && self.destination.is_none())
            || (self.command.copying() && self.name.read(cx).value().trim().is_empty());
        div().flex().flex_col().child(body).child(
            actions
                .child(
                    Button::new("board-dialog-cancel")
                        .outline()
                        .small()
                        .label("Cancel")
                        .disabled(saving)
                        .on_click(move |_, w, cx| cancel.update(cx, |view, cx| view.close(w, cx))),
                )
                .child(
                    Button::new("board-dialog-submit")
                        .primary()
                        .small()
                        .label(submit_label)
                        .disabled(submit_disabled)
                        .on_click(move |_, w, cx| submit.update(cx, |view, cx| view.submit(w, cx))),
                )
                .border_t_1()
                .border_color(border)
                .pt_4(),
        )
    }
}

fn field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
        .child(control)
}

// ---------------------------------------------------------------------------
// Rename dialog
// ---------------------------------------------------------------------------

pub(super) struct BoardNameDialog {
    owner: WeakEntity<Workspace>,
    services: Rc<dyn WorkspaceTransport>,
    entry: BoardRecord,
    touch: bool,
    name: Entity<InputState>,
    saving: bool,
    error: Option<EditError>,
    _name_events: Subscription,
}

impl BoardNameDialog {
    fn new(
        owner: WeakEntity<Workspace>,
        services: Rc<dyn WorkspaceTransport>,
        entry: BoardRecord,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(entry.name.clone())
                .validate(|value, _| value.encode_utf16().count() <= NAME_LIMIT)
        });
        let name_events = cx.subscribe_in(&name, w, |view, _, event, w, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            } else if matches!(event, InputEvent::PressEnter { .. }) {
                view.submit(w, cx);
            }
        });
        Self {
            owner,
            services,
            entry,
            touch,
            name,
            saving: false,
            error: None,
            _name_events: name_events,
        }
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let value = self.name.read(cx).value();
        let name = value.trim().to_owned();
        if self.saving || name.is_empty() {
            return;
        }
        if value.encode_utf16().count() > NAME_LIMIT {
            self.error = Some(EditError::InvalidDraft);
            cx.notify();
            return;
        }
        let services = self.services.clone();
        let board = self.entry.id;
        let revision = self.entry.revision;
        self.saving = true;
        self.error = None;
        let owner = self.owner.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = services
                .rename_board(board, RenameBoard { name, revision })
                .await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.saving = false;
                match result {
                    Ok(record) => {
                        view.close(w, cx);
                        let _ =
                            owner.update(cx, |owner, cx| owner.accept_board_change(record, w, cx));
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            let _ =
                                owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        }
                        view.error = Some(error);
                        view.name.update(cx, |input, cx| input.focus(w, cx));
                        cx.notify();
                        w.refresh();
                    }
                }
            });
        })
        .detach();
        cx.notify();
        w.refresh();
    }

    fn close(&self, w: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let _ = self.owner.update(cx, |owner, cx| {
            if owner.board_name.as_ref() == Some(&entity) {
                owner.board_name = None;
                w.close_dialog(cx);
                cx.notify();
            }
        });
    }
}

impl Render for BoardNameDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let saving = self.saving;
        let border = cx.theme().border;
        let entity = cx.entity();
        let cancel = entity.clone();
        let submit = entity.clone();
        div()
            .flex()
            .flex_col()
            .py_4()
            .gap_3()
            .children(error_notice(self.error.as_ref(), cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Board name"))
                    .child(
                        Input::new(&self.name)
                            .id("board-name-input")
                            .aria_label("Board name")
                            .h(px(38.))
                            .disabled(saving),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_3()
                    .border_t_1()
                    .border_color(border)
                    .pt_4()
                    .child(
                        Button::new("board-rename-cancel")
                            .outline()
                            .small()
                            .label("Cancel")
                            .disabled(saving)
                            .on_click(move |_, w, cx| {
                                cancel.update(cx, |view, cx| view.close(w, cx))
                            }),
                    )
                    .child(
                        Button::new("board-rename-save")
                            .primary()
                            .small()
                            .label(if saving { "Saving…" } else { "Save name" })
                            .disabled(saving || self.name.read(cx).value().trim().is_empty())
                            .on_click(move |_, w, cx| {
                                submit.update(cx, |view, cx| view.submit(w, cx))
                            }),
                    ),
            )
    }
}

// ---------------------------------------------------------------------------
// Archive / delete confirmation
// ---------------------------------------------------------------------------

pub(super) struct BoardStateConfirm {
    owner: WeakEntity<Workspace>,
    services: Rc<dyn WorkspaceTransport>,
    entry: BoardRecord,
    state: &'static str,
    touch: bool,
    saving: bool,
    error: Option<EditError>,
}

impl BoardStateConfirm {
    fn new(
        owner: WeakEntity<Workspace>,
        services: Rc<dyn WorkspaceTransport>,
        entry: BoardRecord,
        state: &'static str,
        touch: bool,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            owner,
            services,
            entry,
            state,
            touch,
            saving: false,
            error: None,
        }
    }

    fn archiving(&self) -> bool {
        self.state == STATE_ARCHIVED
    }

    fn confirm(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        let services = self.services.clone();
        let entry = self.entry.clone();
        let state = self.state.to_owned();
        let owner = self.owner.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = services
                .change_board_state(
                    entry.id,
                    ChangeBoardState {
                        state,
                        revision: entry.revision,
                    },
                )
                .await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.saving = false;
                match result {
                    Ok(record) => {
                        view.close(w, cx);
                        let _ =
                            owner.update(cx, |owner, cx| owner.accept_board_change(record, w, cx));
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            let _ =
                                owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        }
                        view.error = Some(error);
                        cx.notify();
                        w.refresh();
                    }
                }
            });
        })
        .detach();
        cx.notify();
        w.refresh();
    }

    fn close(&self, w: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let _ = self.owner.update(cx, |owner, cx| {
            if owner.board_state.as_ref() == Some(&entity) {
                owner.board_state = None;
                w.close_dialog(cx);
                cx.notify();
            }
        });
    }
}

impl Render for BoardStateConfirm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let saving = self.saving;
        let border = cx.theme().border;
        let archiving = self.archiving();
        let button = if archiving {
            "Archive board"
        } else {
            "Delete board"
        };
        let entity = cx.entity();
        let cancel = entity.clone();
        let confirm = entity.clone();
        let description = format!(
            "{} and its contents will be hidden. Restore it from Archived & deleted boards in this workspace.",
            self.entry.name
        );
        div()
            .flex()
            .flex_col()
            .py_4()
            .gap_3()
            .children(error_notice(self.error.as_ref(), cx))
            .child(
                div()
                    .id("board-state-description")
                    .test_support()
                    .aria_label(description)
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.entry.name.clone()),
                    )
                    .child(
                        "and its contents will be hidden. Restore it from Archived & deleted \
                         boards in this workspace.",
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_3()
                    .border_t_1()
                    .border_color(border)
                    .pt_4()
                    .child(
                        Button::new("board-state-cancel")
                            .outline()
                            .small()
                            .label("Cancel")
                            .disabled(saving)
                            .on_click(move |_, w, cx| {
                                cancel.update(cx, |view, cx| view.close(w, cx))
                            }),
                    )
                    .child(
                        Button::new("board-state-confirm")
                            .primary()
                            .small()
                            .label(if saving { "Saving…" } else { button })
                            .disabled(saving)
                            .on_click(move |_, w, cx| {
                                confirm.update(cx, |view, cx| view.confirm(w, cx))
                            }),
                    ),
            )
    }
}

// ---------------------------------------------------------------------------
// Archived & deleted boards recovery
// ---------------------------------------------------------------------------

pub(super) struct BoardRecoveryDialog {
    owner: WeakEntity<Workspace>,
    services: Rc<dyn WorkspaceTransport>,
    workspace: Uuid,
    target: Option<Uuid>,
    touch: bool,
    records: Option<Vec<BoardRecord>>,
    failed: bool,
    restoring: Option<Uuid>,
    error: Option<EditError>,
    scroll: VirtualListScrollHandle,
}

impl BoardRecoveryDialog {
    fn new(
        owner: WeakEntity<Workspace>,
        services: Rc<dyn WorkspaceTransport>,
        workspace: Uuid,
        target: Option<Uuid>,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut dialog = Self {
            owner,
            services: services.clone(),
            workspace,
            target,
            touch,
            records: None,
            failed: false,
            restoring: None,
            error: None,
            scroll: VirtualListScrollHandle::new(),
        };
        dialog.load(w, cx);
        dialog
    }

    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        let workspace = self.workspace;
        cx.spawn_in(w, async move |view, cx| {
            let records = services.archived_boards(workspace).await;
            let _ = view.update(cx, |view, cx| {
                match records {
                    Ok(records) => view.records = Some(records),
                    Err(_) => view.failed = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn saving(&self) -> bool {
        self.restoring.is_some()
    }

    fn restore(&mut self, record: BoardRecord, w: &mut Window, cx: &mut Context<Self>) {
        if self.restoring.is_some() {
            return;
        }
        self.restoring = Some(record.id);
        self.error = None;
        let services = self.services.clone();
        let owner = self.owner.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = services
                .change_board_state(
                    record.id,
                    ChangeBoardState {
                        state: "active".into(),
                        revision: record.revision,
                    },
                )
                .await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.restoring = None;
                match result {
                    Ok(restored) => {
                        if view.target == Some(restored.id) {
                            view.target = None;
                        }
                        if let Some(records) = &mut view.records {
                            records.retain(|candidate| candidate.id != restored.id);
                        }
                        let _ = owner
                            .update(cx, |owner, cx| owner.accept_board_change(restored, w, cx));
                    }
                    Err(error) => {
                        if matches!(error, EditError::SessionRejected) {
                            let _ =
                                owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                        }
                        view.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum BoardRecoveryRow {
    Note(&'static str),
    Record(usize),
}

fn board_recovery_line_height(font_size: f32) -> f32 {
    (font_size * std::f32::consts::GOLDEN_RATIO).round()
}

fn board_recovery_text_lines(window: &Window, text: &str, font_size: f32, width: f32) -> usize {
    if text.is_empty() {
        return 1;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = FontWeight::NORMAL;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            Some(px(width.max(1.))),
            None,
        )
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.wrap_boundaries.len() + 1)
                .sum::<usize>()
                .max(1)
        })
        .unwrap_or(1)
}

impl BoardRecoveryDialog {
    fn recovery_record_row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let secondary = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let Some(records) = &self.records else {
            return div().into_any_element();
        };
        let Some(record) = records.get(index) else {
            return div().into_any_element();
        };
        let id = record.id;
        let busy = self.restoring == Some(id);
        let name = record.name.clone();
        let state = record.state.clone();
        let record = record.clone();
        div()
            .when(self.target == Some(id), |row| {
                row.bg(cx.theme().selection)
                    .border_1()
                    .border_color(cx.theme().ring)
            })
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .border_b_1()
            .when(self.target != Some(id), |row| row.border_color(border))
            .pb_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                    .child(
                        div()
                            .text_sm()
                            .text_color(secondary)
                            .child(state.to_lowercase()),
                    ),
            )
            .child(
                Button::new(SharedString::from(format!("board-restore-{id}")))
                    .outline()
                    .small()
                    .label(if busy { "Restoring…" } else { "Restore" })
                    .disabled(self.restoring.is_some())
                    .on_click(
                        cx.listener(move |view, _, w, cx| view.restore(record.clone(), w, cx)),
                    ),
            )
            .into_any_element()
    }

    fn render_recovery_row(
        &self,
        row: BoardRecoveryRow,
        secondary: Hsla,
        cx: &Context<Self>,
    ) -> AnyElement {
        match row {
            BoardRecoveryRow::Note(text) => {
                div().text_color(secondary).child(text).into_any_element()
            }
            BoardRecoveryRow::Record(index) => self.recovery_record_row(index, cx),
        }
    }
}

impl Render for BoardRecoveryDialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let secondary = cx.theme().muted_foreground;
        let margin = cx.theme().spacing_tokens().lg;
        let dialog_width = px(if self.touch { 340. } else { 560. })
            .min((w.viewport_size().width - margin * 2.).max(px(0.)));
        let inner_width = (f32::from(dialog_width) - 34.).max(80.);
        let mut rows: Vec<BoardRecoveryRow> = Vec::new();
        let mut content_heights: Vec<f32> = Vec::new();
        match &self.records {
            None if self.failed => {
                let text = "Could not load archived boards. Close and try again.";
                rows.push(BoardRecoveryRow::Note(text));
                content_heights.push(
                    board_recovery_text_lines(w, text, 16., inner_width) as f32
                        * board_recovery_line_height(16.),
                );
            }
            None => {
                let text = "Loading archived boards.";
                rows.push(BoardRecoveryRow::Note(text));
                content_heights.push(
                    board_recovery_text_lines(w, text, 16., inner_width) as f32
                        * board_recovery_line_height(16.),
                );
            }
            Some(records) if records.is_empty() => {
                let text = "No archived or deleted boards in this workspace.";
                rows.push(BoardRecoveryRow::Note(text));
                content_heights.push(
                    board_recovery_text_lines(w, text, 16., inner_width) as f32
                        * board_recovery_line_height(16.),
                );
            }
            Some(records) => {
                for (index, record) in records.iter().enumerate() {
                    rows.push(BoardRecoveryRow::Record(index));
                    let target = self.target == Some(record.id);
                    content_heights.push(58. + if target { 1. } else { 0. });
                }
            }
        }
        let row_count = rows.len();
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            content_heights
                .iter()
                .enumerate()
                .map(|(index, height)| {
                    let gap = if index + 1 < row_count { 8. } else { 0. };
                    size(px(0.), px(height + gap))
                })
                .collect(),
        );
        let total: Pixels = sizes.iter().map(|size| size.height).sum();
        let list_height = total.min(px(360.));
        let rows = Rc::new(rows);
        let row_sizes = sizes.clone();
        let list = v_virtual_list(
            cx.entity(),
            "board-recovery-list-virtual",
            sizes,
            move |dialog, visible, _window, cx| {
                visible
                    .filter_map(|index| {
                        let row = *rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let gap = if index + 1 < row_count { 8. } else { 0. };
                        Some(
                            div()
                                .w_full()
                                .h(height)
                                .pb(px(gap))
                                .child(dialog.render_recovery_row(row, secondary, cx))
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .w_full()
        .h(list_height);
        div()
            .flex()
            .flex_col()
            .py_4()
            .gap_3()
            .children(error_notice(self.error.as_ref(), cx))
            .child(
                div()
                    .text_color(secondary)
                    .child("Restore a board with its groups, columns, items and history."),
            )
            .when(self.target.is_some(), |body| {
                body.child("The search result belongs to the highlighted board. Restore it to open its retained contents.")
            })
            .child(
                div()
                    .id("board-recovery-list")
                    .max_h(px(360.))
                    .child(list),
            )
    }
}
