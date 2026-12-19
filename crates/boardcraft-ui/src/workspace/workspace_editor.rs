//! The same creation, rename and recovery dialogs are used by all workspace menus.
use super::*;
use boardcraft_client::teams::{
    DirectoryAction, DirectoryRequest, WorkspaceChange as Change, WorkspaceEntry,
};
use gpui_kit::{WeakEntity, assets::IconName};

pub(super) struct Editor {
    owner: WeakEntity<Workspace>,
    services: Rc<dyn WorkspaceTransport>,
    action: WorkspaceAction,
    id: Uuid,
    name: Entity<InputState>,
    saved: Option<WorkspaceEntry>,
    latest: Option<WorkspaceEntry>,
    deleted: Vec<WorkspaceEntry>,
    busy: Option<Uuid>,
    message: String,
    focus: FocusHandle,
}

impl Workspace {
    pub(super) fn edit_workspace(
        &mut self,
        action: WorkspaceAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace_editor.is_some() || self.is_busy(cx) {
            return;
        }
        let id = match action {
            WorkspaceAction::Create => Uuid::new_v4(),
            WorkspaceAction::Rename(id) | WorkspaceAction::Delete(id) => id,
            WorkspaceAction::Recovery => Uuid::nil(),
        };
        let owner = cx.weak_entity();
        self.workspace_editor = Some(cx.new(|cx| {
            let name = cx.new(|cx| {
                InputState::new(w, cx).validate(|value, _| value.encode_utf16().count() <= 160)
            });
            cx.subscribe_in(&name, w, |s: &mut Editor, _, event, w, cx| match event {
                InputEvent::PressEnter { .. } => s.submit(w, cx),
                InputEvent::Change => cx.notify(),
                _ => (),
            })
            .detach();
            let focus = cx.focus_handle();
            focus.focus(w, cx);
            let mut editor = Editor {
                owner,
                services: self.services.clone(),
                id,
                action,
                name,
                saved: None,
                latest: None,
                deleted: Vec::new(),
                busy: None,
                message: String::new(),
                focus,
            };
            match action {
                WorkspaceAction::Create => editor.name.update(cx, |i, cx| i.focus(w, cx)),
                WorkspaceAction::Recovery => editor.send(id, Change::Recovery, w, cx),
                _ => editor.send(id, Change::Read, w, cx),
            }
            editor
        }));
        cx.notify();
    }

    fn workspace_changed(
        &mut self,
        entry: WorkspaceEntry,
        action: WorkspaceAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace_editor = None;
        if matches!(action, WorkspaceAction::Rename(_)) {
            if let Some(home) = self.home.as_mut() {
                if let Some(workspace) = home.workspaces.iter_mut().find(|a| a.id == entry.id) {
                    workspace.name = entry.name;
                }
                self.navigation.update(cx, |nav, cx| {
                    nav.set_workspaces(&home.workspaces, home.can_create_board, cx)
                });
            }
            if matches!(
                self.page,
                Page::MobileBrowse | Page::ManageWorkspace | Page::WorkspaceDirectory
            ) {
                self.refresh(w, cx);
            }
        } else if self.presentation.is_touch() {
            self.after_mobile_workspace_change(entry, w, cx);
        } else if entry.active {
            self.manage_workspace(entry.id, w, cx);
        } else {
            self.boards.retain(|b| b.workspace_id != entry.id);
            self.navigation
                .update(cx, |nav, cx| nav.refresh_workspace_boards(&self.boards, cx));
            if let Some(next) = self
                .home
                .as_ref()
                .and_then(|h| {
                    h.workspaces
                        .iter()
                        .find(|a| a.id != entry.id && a.is_active())
                })
                .map(|a| a.id)
            {
                self.manage_workspace(next, w, cx);
            } else {
                self.browse_workspaces(w, cx);
            }
        }
        cx.notify();
    }
}

impl Editor {
    pub(super) fn dismiss(&self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let this = cx.entity();
        let owner = self.owner.clone();
        cx.defer(move |cx| {
            _ = owner.update(cx, |v, cx| {
                if v.workspace_editor.as_ref() == Some(&this) {
                    v.workspace_editor = None;
                    cx.notify();
                }
            });
        });
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let change = match (self.action, &self.saved) {
            (WorkspaceAction::Create, _) if !name.is_empty() => Change::Create { name },
            (WorkspaceAction::Rename(_), Some(saved)) if !name.is_empty() => Change::Rename {
                name,
                revision: saved.revision,
            },
            (WorkspaceAction::Delete(_), Some(saved)) => Change::Delete {
                revision: saved.revision,
            },
            _ => return,
        };
        self.send(self.id, change, w, cx);
    }

    fn send(&mut self, id: Uuid, change: Change, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(id);
        self.message.clear();
        self.latest = None;
        let read = matches!(change, Change::Read);
        let recovery = matches!(change, Change::Recovery);
        let request = self.services.directory(DirectoryRequest {
            query: Default::default(),
            action: Some(DirectoryAction::WorkspaceAccess { id, change }),
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = request.await;
            _ = this.update_in(cx, |s, w, cx| {
                s.busy = None;
                match result {
                    Err(EditError::SessionRejected) => {
                        _ = s
                            .owner
                            .update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                    }
                    Err(e) => s.message = home::reason(&e).into(),
                    Ok(page) if page.error.is_some() => s.message = page.error.unwrap_or_default(),
                    Ok(page) if recovery => {
                        s.deleted = page.workspaces.into_iter().filter(|e| !e.active).collect()
                    }
                    Ok(page) => {
                        if let Some(entry) = page.workspaces.into_iter().find(|a| a.id == id) {
                            if !read {
                                _ = s.owner.update(cx, |v, cx| {
                                    v.workspace_changed(entry, s.action, w, cx)
                                });
                            } else if s.saved.is_some()
                                && matches!(s.action, WorkspaceAction::Rename(_))
                            {
                                s.latest = Some(entry);
                            } else {
                                if matches!(s.action, WorkspaceAction::Rename(_)) {
                                    s.name.update(cx, |i, cx| {
                                        i.set_value(entry.name.clone(), w, cx);
                                        i.focus(w, cx);
                                        i.select_all(w, cx);
                                    });
                                }
                                s.saved = Some(entry);
                            }
                        } else {
                            s.message = "Workspace unavailable. Reload your workspaces.".into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy.is_some();
        let creating = matches!(self.action, WorkspaceAction::Create);
        let deleting = matches!(self.action, WorkspaceAction::Delete(_));
        let recovery = matches!(self.action, WorkspaceAction::Recovery);
        let title = match self.action {
            WorkspaceAction::Create => "Create workspace",
            WorkspaceAction::Rename(_) => "Rename workspace",
            WorkspaceAction::Delete(_) => "Delete this workspace?",
            WorkspaceAction::Recovery => "Archived & deleted workspaces",
        };
        let (top, bottom) = self.owner.upgrade().map_or((px(0.), px(0.)), |o| {
            let v = o.read(cx);
            (v.safe_top, v.safe_bottom.max(v.keyboard_occlusion))
        });
        let mut panel = div()
            .id("workspace-editor")
            .role(Role::Dialog)
            .aria_label(title)
            .overflow_y_scroll()
            .w_full()
            .max_w(px(520.))
            .max_h_full()
            .p_5()
            .rounded_lg()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_4()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        Button::new("workspace-editor-close")
                            .ghost()
                            .icon(IconName::Close)
                            .accessibility_label("Close")
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, _, cx| s.dismiss(cx))),
                    ),
            );
        if !self.message.is_empty() {
            panel = panel.child(
                div()
                    .mb_3()
                    .text_color(cx.theme().danger)
                    .child(self.message.clone()),
            );
            if !creating {
                panel = panel.child(
                    Button::new("workspace-review")
                        .outline()
                        .disabled(busy)
                        .label(if !deleting && !recovery && self.saved.is_some() {
                            "Review latest saved name"
                        } else {
                            "Reload"
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.send(
                                s.id,
                                if recovery {
                                    Change::Recovery
                                } else {
                                    Change::Read
                                },
                                w,
                                cx,
                            )
                        })),
                );
            }
        }
        if recovery {
            panel = panel.child("Restore a workspace to make its retained boards available again.");
            if self.deleted.is_empty() && self.message.is_empty() {
                panel = panel.child(if busy {
                    "Loading…"
                } else {
                    "No archived or deleted workspaces."
                });
            }
            for entry in &self.deleted {
                let id = entry.id;
                let revision = entry.revision;
                panel = panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .py_3()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(entry.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(if entry.archived {
                                            "archived"
                                        } else {
                                            "deleted"
                                        }),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("restore-workspace-{id}")))
                                .outline()
                                .label(if self.busy == Some(id) {
                                    "Restoring…"
                                } else {
                                    "Restore workspace"
                                })
                                .disabled(busy)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.send(id, Change::Restore { revision }, w, cx)
                                })),
                        ),
                );
            }
        } else if !creating && self.saved.is_none() {
            if busy {
                panel = panel.child("Loading…");
            }
        } else {
            let name = self.name.read(cx).value();
            if deleting {
                if let Some(saved) = &self.saved {
                    panel=panel.child(format!("{} and its boards will be hidden. Their contents are retained. Restore the workspace from Workspace actions → View archived & deleted workspaces.",saved.name));
                }
            } else {
                panel = panel.child(div().mb_1().child("Workspace name")).child(
                    Input::new(&self.name)
                        .aria_label("Workspace name")
                        .id("workspace-name")
                        .disabled(busy)
                        .w_full(),
                );
                if let Some(latest) = &self.latest {
                    panel = panel.child(
                        div()
                            .mt_3()
                            .bg(cx.theme().muted)
                            .p_3()
                            .child(format!("Latest saved name: {}", latest.name))
                            .child(div().py_2().child(format!("Your draft: {name}")))
                            .child(
                                Button::new("workspace-keep-draft")
                                    .outline()
                                    .label("Keep my draft and use this revision")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.saved = s.latest.take();
                                        s.message.clear();
                                        cx.notify();
                                    })),
                            ),
                    );
                }
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .mt_5()
                    .gap_2()
                    .child(
                        Button::new("workspace-cancel")
                            .outline()
                            .label("Cancel")
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, _, cx| s.dismiss(cx))),
                    )
                    .child(
                        Button::new("workspace-submit")
                            .when(!deleting, |b| b.primary())
                            .when(deleting, |b| b.outline().text_color(cx.theme().danger))
                            .label(if busy {
                                "Saving…"
                            } else if creating {
                                "Create workspace"
                            } else if deleting {
                                "Delete workspace"
                            } else {
                                "Save name"
                            })
                            .disabled(busy || (!deleting && name.trim().is_empty()))
                            .on_click(cx.listener(|s, _, w, cx| s.submit(w, cx))),
                    ),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, e: &gpui_kit::KeyDownEvent, _, cx| {
                if matches!(e.keystroke.key.as_str(), "escape" | "browserback") {
                    s.dismiss(cx);
                    cx.stop_propagation();
                }
            }))
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().overlay)
            .px_3()
            .pt(top + px(12.))
            .pb(bottom + px(12.))
            .child(panel)
    }
}
