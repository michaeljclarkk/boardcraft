//! Workspace access controls for desktop and mobile workspace pages.
use super::*;
use boardcraft_client::teams::{
    DirectoryAction, DirectoryPage, DirectoryRequest, WorkspaceChange, WorkspaceSharing,
};
use gpui_kit::{
    WeakEntity,
    assets::IconName,
    component::select::{Select, SelectEvent, SelectItem, SelectState},
};

pub(super) type Access = DirectoryPage;

pub(super) fn read(id: Uuid) -> DirectoryRequest {
    request(id, WorkspaceChange::Read)
}

fn request(id: Uuid, change: WorkspaceChange) -> DirectoryRequest {
    DirectoryRequest {
        query: Default::default(),
        action: Some(DirectoryAction::WorkspaceAccess { id, change }),
    }
}

fn member(info: &WorkspaceSharing, id: Uuid) -> bool {
    info.creator == id || info.members.contains(&id)
}

#[derive(Clone, PartialEq, Eq)]
struct Candidate(Uuid, SharedString);

impl SelectItem for Candidate {
    type Value = Uuid;
    fn title(&self) -> SharedString {
        self.1.clone()
    }
    fn value(&self) -> &Uuid {
        &self.0
    }
}

pub(super) struct Sharing {
    owner: WeakEntity<Workspace>,
    services: Rc<dyn WorkspaceTransport>,
    id: Uuid,
    link: Option<String>,
    invite: bool,
    page: DirectoryPage,
    picker: Option<Entity<SelectState<Vec<Candidate>>>>,
    busy: bool,
    message: String,
    focus: FocusHandle,
}

impl Workspace {
    pub(super) fn workspace_actions(
        &self,
        id: Uuid,
        page: Option<&Access>,
        cx: &Context<Self>,
    ) -> gpui_kit::Div {
        let actions = div()
            .flex()
            .flex_wrap()
            .ml_auto()
            .when(self.presentation.is_touch(), |row| row.px_4().py_2())
            .items_center()
            .gap_2()
            .child(
                Button::new("workspace-share")
                    .outline()
                    .label("Share")
                    .on_click(cx.listener(move |v, _, w, cx| v.sharing_dialog(id, None, w, cx))),
            );
        let Some((page, info)) = page.and_then(|p| p.sharing.as_ref().map(|a| (p, a))) else {
            return actions.when(page.is_none(), |a| {
                a.child(
                    Button::new("retry-workspace-access")
                        .outline()
                        .label("Retry")
                        .on_click(cx.listener(|v, _, w, cx| v.refresh(w, cx))),
                )
            });
        };
        let current = page.current;
        let joined = member(info, current);
        let can_leave = joined && current != info.creator;
        let admin = page.role == "owner";
        let revision = info.revision;
        let open = info.open;
        let count = page.people.iter().filter(|p| member(info, p.id)).count();
        let owner = cx.weak_entity();
        actions
            .child(
                Button::new("workspace-invite")
                    .when(!self.presentation.is_touch(), |button| button.ghost())
                    .when(self.presentation.is_touch(), |button| {
                        button.outline().h_10()
                    })
                    .when(!self.presentation.is_touch(), |button| {
                        button.icon(IconName::UserRound)
                    })
                    .accessibility_label("Invite to this workspace")
                    .label(if self.presentation.is_touch() {
                        format!("Invite ({count})")
                    } else {
                        count.to_string()
                    })
                    .on_click(cx.listener(move |v, _, w, cx| {
                        v.sharing_dialog(id, Some(WorkspaceChange::Read), w, cx)
                    })),
            )
            .when(!joined, |a| {
                a.child(
                    Button::new("workspace-join")
                        .primary()
                        .label("Join workspace")
                        .on_click(cx.listener(move |v, _, w, cx| {
                            v.sharing_dialog(
                                id,
                                Some(WorkspaceChange::Member {
                                    account: current,
                                    joined: true,
                                }),
                                w,
                                cx,
                            )
                        })),
                )
            })
            .child(
                Button::new("workspace-actions")
                    .when(!self.presentation.is_touch(), |button| button.ghost())
                    .when(self.presentation.is_touch(), |button| {
                        button.outline().size(px(40.))
                    })
                    .icon(IconName::Ellipsis)
                    .accessibility_label("Manage workspace actions")
                    .dropdown_menu(move |menu, window, cx| {
                        let change = owner.clone();
                        let leave = owner.clone();
                        let rename = owner.clone();
                        let delete = owner.clone();
                        let menu = menu.item(
                            PopupMenuItem::new("Rename workspace")
                                .disabled(!admin)
                                .on_click(move |_, w, cx| {
                                    _ = rename.update(cx, |v, cx| {
                                        v.edit_workspace(WorkspaceAction::Rename(id), w, cx)
                                    });
                                }),
                        );
                        let menu = if admin {
                            menu.submenu("Change type", window, cx, move |mut menu, _, _| {
                                for (next, label) in
                                    [(true, "Open workspace"), (false, "Closed workspace")]
                                {
                                    let target = change.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label).disabled(open == next).on_click(
                                            move |_, w, cx| {
                                                _ = target.update(cx, |v, cx| {
                                                    v.sharing_dialog(
                                                        id,
                                                        Some(WorkspaceChange::SetOpen {
                                                            open: next,
                                                            revision,
                                                        }),
                                                        w,
                                                        cx,
                                                    )
                                                });
                                            },
                                        ),
                                    );
                                }
                                menu
                            })
                        } else {
                            menu.item(PopupMenuItem::new("Change type").disabled(true))
                        };
                        menu.item(
                            PopupMenuItem::new("Leave workspace")
                                .disabled(!can_leave)
                                .on_click(move |_, w, cx| {
                                    _ = leave.update(cx, |v, cx| {
                                        v.sharing_dialog(
                                            id,
                                            Some(WorkspaceChange::Member {
                                                account: current,
                                                joined: false,
                                            }),
                                            w,
                                            cx,
                                        )
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new("Delete workspace")
                                .disabled(!admin)
                                .on_click(move |_, w, cx| {
                                    _ = delete.update(cx, |v, cx| {
                                        v.edit_workspace(WorkspaceAction::Delete(id), w, cx)
                                    });
                                }),
                        )
                    }),
            )
    }

    pub(super) fn sharing_dialog(
        &mut self,
        id: Uuid,
        change: Option<WorkspaceChange>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.weak_entity();
        self.sharing = Some(cx.new(|cx| {
            let focus = cx.focus_handle();
            focus.focus(w, cx);
            let mut dialog = Sharing {
                owner,
                services: self.services.clone(),
                id,
                link: change
                    .is_none()
                    .then(|| format!("{}/web/workspaces/{id}/home", self.session.web_origin())),
                invite: matches!(change, Some(WorkspaceChange::Read)),
                page: Default::default(),
                picker: None,
                busy: false,
                message: String::new(),
                focus,
            };
            if let Some(change) = change {
                dialog.send(change, w, cx);
            }
            dialog
        }));
        cx.notify();
    }
}

impl Sharing {
    pub(super) fn back(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let owner = self.owner.clone();
        let this = cx.entity();
        cx.defer(move |cx| {
            _ = owner.update(cx, |v, cx| {
                if v.sharing.as_ref() == Some(&this) {
                    v.sharing = None;
                    cx.notify();
                }
            });
        });
    }

    fn send(&mut self, change: WorkspaceChange, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.message.clear();
        let reload = !matches!(change, WorkspaceChange::Read);
        let req = self.services.directory(request(self.id, change));
        cx.spawn_in(w, async move |this, cx| {
            let result = req.await;
            _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                let owner = s.owner.clone();
                match result {
                    Ok(page) if page.sharing.is_some() && page.error.is_none() => {
                        if reload {
                            _ = owner.update(cx, |v, cx| v.refresh(w, cx));
                        }
                        if !s.invite {
                            s.back(cx);
                            return;
                        }
                        s.page = page;
                        s.picker = None;
                        if let Some(info) = &s.page.sharing
                            && (s.page.role == "owner" || s.page.current == info.creator)
                        {
                            let choices: Vec<_> = s
                                .page
                                .people
                                .iter()
                                .filter(|p| p.role != "guest" && !member(info, p.id))
                                .map(|p| Candidate(p.id, p.name.clone().into()))
                                .collect();
                            let picker = cx.new(|cx| SelectState::new(choices, None, w, cx));
                            cx.subscribe(&picker, |_, _, _: &SelectEvent<_>, cx| cx.notify())
                                .detach();
                            s.picker = Some(picker);
                        }
                    }
                    Ok(page) => {
                        s.message = page.error.unwrap_or_else(|| {
                            "Workspace unavailable. Reload your workspaces.".into()
                        });
                        s.page = Default::default();
                        s.picker = None;
                    }
                    Err(EditError::SessionRejected) => {
                        _ = owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                    }
                    Err(e) => s.message = home::reason(&e).into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Sharing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.link.is_some() {
            "Share workspace"
        } else if self.invite {
            "Invite to this workspace"
        } else {
            "Manage workspace actions"
        };
        let mut panel = div()
            .id("workspace-sharing")
            .role(Role::Dialog)
            .aria_label(title)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(510.))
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
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_lg()
                            .child(title),
                    )
                    .child(
                        Button::new("close-workspace-sharing")
                            .ghost()
                            .icon(IconName::Close)
                            .accessibility_label("Close")
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, _, cx| s.back(cx))),
                    ),
            );
        if !self.message.is_empty() {
            panel = panel.child(self.message.clone());
            if self.link.is_none() {
                panel = panel.child(Button::new("retry-sharing").label("Reload").on_click(
                    cx.listener(|s, _, w, cx| {
                        if s.invite {
                            s.send(WorkspaceChange::Read, w, cx);
                        } else {
                            _ = s.owner.update(cx, |v, cx| v.refresh(w, cx));
                            s.back(cx);
                        }
                    }),
                ));
            }
        }
        if let Some(link) = self.link.clone() {
            panel = panel.child("Workspace").child(link.clone()).child(
                Button::new("copy-workspace")
                    .primary()
                    .label("Copy link")
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let Some(owner) = s.owner.upgrade() else {
                            return;
                        };
                        let session = owner.read(cx).session.clone();
                        let copy = session.copy_text_to_clipboard(link.clone(), cx);
                        cx.spawn(async move |this, cx| {
                            let copied = copy.await;
                            _ = this.update(cx, |s, cx| {
                                s.message = if copied {
                                    "Link copied"
                                } else {
                                    "Could not copy link. Retry."
                                }
                                .into();
                                cx.notify();
                            });
                        })
                        .detach();
                    })),
            );
        } else if let Some(info) = &self.page.sharing {
            panel=panel.child(if info.open {"Internal accounts can open this workspace. Private and shareable boards have their own subscribers."}else{"Only workspace members and administrators can open this closed workspace. Guests need an invitation to a shareable board."});
            if let Some(picker) = &self.picker {
                let account = picker.read(cx).selected_value().copied();
                panel = panel
                    .child("Add a collaborator")
                    .child(
                        Select::new(picker)
                            .w_full()
                            .id("workspace-picker")
                            .placeholder("Choose a user")
                            .accessibility_label("Add a collaborator")
                            .disabled(self.busy),
                    )
                    .child(
                        Button::new("workspace-add")
                            .label("Add to workspace")
                            .disabled(self.busy || account.is_none())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(account) = account {
                                    s.send(
                                        WorkspaceChange::Member {
                                            account,
                                            joined: true,
                                        },
                                        w,
                                        cx,
                                    );
                                }
                            })),
                    );
            }
            for person in self.page.people.iter().filter(|p| member(info, p.id)) {
                let account = person.id;
                let mut row = div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .justify_between()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(person.name.clone()),
                    );
                if account == info.creator {
                    row = row.child("Owner");
                } else if self.picker.is_some() {
                    row = row.child(
                        Button::new(SharedString::from(format!("workspace-remove-{account}")))
                            .label("Remove")
                            .accessibility_label(format!("Remove {}", person.name))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.send(
                                    WorkspaceChange::Member {
                                        account,
                                        joined: false,
                                    },
                                    w,
                                    cx,
                                )
                            })),
                    );
                }
                panel = panel.child(row);
            }
        } else if self.busy {
            panel = panel.child("Loading…");
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, e: &gpui_kit::KeyDownEvent, _, cx| {
                if matches!(e.keystroke.key.as_str(), "escape" | "browserback") {
                    s.back(cx);
                    cx.stop_propagation();
                }
            }))
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().overlay)
            .px_3()
            .py_12()
            .child(panel)
    }
}
