use super::*;
use gpui_kit::{TestSupportExt, WeakEntity, assets::IconName};

const NAME_LIMIT: usize = 160;

pub(super) struct NewBoardDialog {
    owner: WeakEntity<Workspace>,
    services: Rc<dyn WorkspaceTransport>,
    id: Uuid,
    workspace_id: Uuid,
    import_after_create: bool,
    touch: bool,
    name: Entity<InputState>,
    saving: bool,
    error: Option<EditError>,
    _name_events: Subscription,
}

impl Workspace {
    pub(super) fn open_new_board(
        &mut self,
        workspace: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_new_board_with(workspace, false, w, cx);
    }

    pub(super) fn open_new_board_for_import(
        &mut self,
        workspace: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_new_board_with(workspace, true, w, cx);
    }

    fn open_new_board_with(
        &mut self,
        workspace: Uuid,
        import_after_create: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) || self.new_board.is_some() {
            return;
        }
        let owner = cx.weak_entity();
        let touch = self.presentation.is_touch();
        let view = cx.new(|cx| {
            NewBoardDialog::new(
                owner.clone(),
                self.services.clone(),
                workspace,
                import_after_create,
                touch,
                w,
                cx,
            )
        });
        self.new_board = Some(view.clone());
        let dialog_view = view.clone();
        w.open_dialog(cx, move |dialog, _, cx| {
            let importing = dialog_view.read(cx).import_after_create;
            let saving = dialog_view.read(cx).saving;
            let close_owner = owner.clone();
            let close_view = dialog_view.clone();
            let cancel_view = dialog_view.clone();
            dialog
                .title(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(if touch { 18. } else { 21. }))
                        .child(if importing {
                            "Import data to a new board"
                        } else {
                            "Create board"
                        })
                        .child(
                            Button::new("new-board-close")
                                .ghost()
                                .size(px(32.))
                                .icon(IconName::Close)
                                .accessibility_label(if importing {
                                    "Close Import data to a new board"
                                } else {
                                    "Close Create board"
                                })
                                .disabled(saving)
                                .on_click(move |_, w, cx| {
                                    cancel_view.update(cx, |view, cx| view.close(None, w, cx));
                                }),
                        ),
                )
                .centered()
                .width(px(560.))
                .px(px(if touch { 16. } else { 24. }))
                .pt(px(if touch { 14. } else { 20. }))
                .overlay_closable(false)
                .keyboard(!saving)
                .close_button(false)
                .on_cancel({
                    let view = dialog_view.clone();
                    move |_, _, cx| !view.read(cx).saving
                })
                .on_ok(|_, _, _| false)
                .on_close(move |_, _, cx| {
                    let _ = close_owner.update(cx, |owner, cx| {
                        if owner.new_board.as_ref() == Some(&close_view) {
                            owner.new_board = None;
                            cx.notify();
                        }
                    });
                })
                .child(dialog_view.clone())
        });
        let name = view.read(cx).name.clone();
        name.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    pub(super) fn new_board_is_saving(&self, cx: &App) -> bool {
        self.new_board
            .as_ref()
            .is_some_and(|view| view.read(cx).saving)
    }

    pub(super) fn dismiss_new_board(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.new_board.is_none() {
            return false;
        }
        if !self.new_board_is_saving(cx) {
            self.new_board = None;
            w.close_dialog(cx);
            cx.notify();
        }
        true
    }
}

impl NewBoardDialog {
    fn new(
        owner: WeakEntity<Workspace>,
        services: Rc<dyn WorkspaceTransport>,
        workspace_id: Uuid,
        import_after_create: bool,
        touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            InputState::new(w, cx).validate(|value, _| value.encode_utf16().count() <= NAME_LIMIT)
        });
        let name_events = cx.subscribe_in(&name, w, |view, _, event, w, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => view.submit(w, cx),
            _ => (),
        });
        Self {
            owner,
            services,
            id: Uuid::new_v4(),
            workspace_id,
            import_after_create,
            touch,
            name,
            saving: false,
            error: None,
            _name_events: name_events,
        }
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let value = self.name.read(cx).value();
        let name = value.trim();
        if self.saving || name.is_empty() {
            return;
        }
        if value.encode_utf16().count() > NAME_LIMIT {
            self.error = Some(EditError::InvalidDraft);
            cx.notify();
            return;
        }
        self.saving = true;
        self.error = None;
        let request = self.services.create_board(CreateBoard {
            id: self.id,
            workspace_id: self.workspace_id,
            name: name.to_owned(),
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = request.await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.saving = false;
                match result {
                    Ok(board) => view.close(Some(BoardDestination::board(board.id)), w, cx),
                    Err(error) => {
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

    fn close(&self, destination: Option<BoardDestination>, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let entity = cx.entity();
        let _ = self.owner.update(cx, |owner, cx| {
            if owner.new_board.as_ref() != Some(&entity) {
                return;
            }
            owner.new_board = None;
            w.close_dialog(cx);
            if let Some(destination) = destination {
                if self.import_after_create {
                    owner.pending_board_import = Some(destination.board_id);
                }
                owner.navigation.update(cx, |nav, cx| nav.dismiss(w, cx));
                owner.navigate(Some(destination), w, cx);
            }
            cx.notify();
        });
    }
}

impl Render for NewBoardDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let saving = self.saving;
        let theme = cx.theme();
        let border = theme.border;
        let secondary = theme.muted_foreground;
        let danger = theme.danger;
        let explanation = if self.import_after_create {
            "Create the destination board, then choose the file to import into its first group. \
             The import wizard maps its columns and groups."
        } else {
            "Your board starts with an item-name column and an empty group. \
             Add the columns and automations you need."
        };
        let actions = div()
            .flex()
            .justify_end()
            .border_t_1()
            .border_color(border)
            .pt(px(if self.touch { 12. } else { 16. }))
            .gap_3()
            .child(
                Button::new("new-board-cancel")
                    .outline()
                    .small()
                    .label("Cancel")
                    .disabled(saving)
                    .on_click(cx.listener(|view, _, w, cx| view.close(None, w, cx))),
            )
            .child(
                Button::new("new-board-create")
                    .primary()
                    .small()
                    .label(if saving {
                        "Saving…"
                    } else if self.import_after_create {
                        "Create and import"
                    } else {
                        "Create board"
                    })
                    .disabled(saving || self.name.read(cx).value().trim().is_empty())
                    .on_click(cx.listener(|view, _, w, cx| view.submit(w, cx))),
            );
        div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(border)
            .child(
                div()
                    .py(px(if self.touch { 16. } else { 24. }))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(self.error.map(|error| {
                        let message = match error {
                            EditError::PermissionDenied => "Only owners can create boards.",
                            EditError::Missing => "This workspace is no longer available.",
                            EditError::InvalidDraft => "Enter a board name of 1–160 characters.",
                            _ => home::reason(&error),
                        };
                        div()
                            .id("new-board-error")
                            .test_support()
                            .role(Role::Alert)
                            .text_color(danger)
                            .child(message)
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Board name"))
                            .child(
                                Input::new(&self.name)
                                    .id("new-board-name")
                                    .aria_label("Board name")
                                    .h(px(38.))
                                    .disabled(saving),
                            ),
                    )
                    .child(
                        div()
                            .whitespace_normal()
                            .text_color(secondary)
                            .child(explanation),
                    ),
            )
            .child(actions)
    }
}
