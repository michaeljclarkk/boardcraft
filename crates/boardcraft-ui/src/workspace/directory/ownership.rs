//! Administration → Directory → Board ownership.
use super::*;
use gpui_kit::component::{
    radio::Radio,
    select::{Select, SelectEvent, SelectItem, SelectState},
};
use std::{collections::HashSet, time::Duration};

pub(super) const DENIED: &str = "Sign in as an administrator to manage board ownership.";

#[derive(Clone, PartialEq, Eq)]
struct Account(OwnershipAccount);
impl SelectItem for Account {
    type Value = Uuid;
    fn title(&self) -> SharedString {
        if self.0.disabled {
            format!("{} (disabled)", self.0.username).into()
        } else {
            self.0.username.clone().into()
        }
    }
    fn value(&self) -> &Uuid {
        &self.0.id
    }
}

struct Picker {
    search: Entity<InputState>,
    select: Entity<SelectState<Vec<Account>>>,
    accounts: Vec<OwnershipAccount>,
    request: Option<Task<()>>,
    error: String,
}
impl Picker {
    fn new(
        recipients: bool,
        accounts: Vec<OwnershipAccount>,
        w: &mut Window,
        cx: &mut Context<Directory>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search by username"));
        let select = cx.new(|cx| {
            SelectState::new(
                accounts.iter().cloned().map(Account).collect::<Vec<_>>(),
                None,
                w,
                cx,
            )
        });
        cx.subscribe_in(&search, w, move |d, _, event, w, cx| {
            if matches!(event, InputEvent::Change) && !d.busy {
                if let Some(form) = &mut d.ownership {
                    form.reset();
                    form.pickers[recipients as usize]
                        .select
                        .update(cx, |s, cx| s.set_selected_index(None, w, cx));
                }
                d.search_owners(recipients, w, cx);
            }
        })
        .detach();
        cx.subscribe(&select, |d, _, _: &SelectEvent<_>, cx| {
            if let Some(form) = &mut d.ownership {
                form.reset();
                cx.notify();
            }
        })
        .detach();
        Self {
            search,
            select,
            accounts,
            request: None,
            error: String::new(),
        }
    }

    fn chosen(&self, cx: &App) -> Option<&OwnershipAccount> {
        let id = self.select.read(cx).selected_value()?;
        self.accounts.iter().find(|a| a.id == *id)
    }

    fn render(&self, recipient: bool, mobile: bool, busy: bool, cx: &Context<Directory>) -> Div {
        let (search, label, input, menu, retry) = if recipient {
            (
                "Find new owner",
                "New owner",
                "ownership-find-new",
                "ownership-new",
                "ownership-retry-new",
            )
        } else {
            (
                "Find current owner",
                "Current owner",
                "ownership-find-current",
                "ownership-current",
                "ownership-retry-current",
            )
        };
        let loading = self.request.is_some();
        let placeholder = if !self.error.is_empty() {
            "Choices unavailable"
        } else if loading {
            "Loading accounts…"
        } else if self.accounts.is_empty() {
            "No matching accounts"
        } else {
            "Choose an account"
        };
        col()
            .when(mobile, |d| d.w_full())
            .when(!mobile, |d| d.flex_1().min_w(rems(14.)))
            .child(search)
            .child(
                Input::new(&self.search)
                    .id(input)
                    .aria_label(search)
                    .disabled(busy)
                    .w_full(),
            )
            .child(label)
            .child(
                Select::new(&self.select)
                    .id(menu)
                    .accessibility_label(label)
                    .w_full()
                    .placeholder(placeholder)
                    .disabled(busy || loading || self.accounts.is_empty() || !self.error.is_empty())
                    .when(mobile, |s| s.large()),
            )
            .when(!self.error.is_empty(), |d| {
                d.child(self.error.clone())
                    .child(button(cx, retry, "Retry", move |d, w, cx| {
                        d.search_owners(recipient, w, cx)
                    }))
            })
    }
}

pub(super) struct OwnerForm {
    ownerless: bool,
    pickers: [Picker; 2],
    preview: Option<OwnershipPage>,
    chosen: HashSet<Uuid>,
    message: String,
}
impl OwnerForm {
    fn reset(&mut self) {
        self.preview = None;
        self.chosen.clear();
        self.message.clear();
    }

    fn target(&self, cx: &App) -> Option<(Option<Uuid>, Uuid)> {
        let recipient = self.pickers[1].chosen(cx)?.id;
        let source = if self.ownerless {
            None
        } else {
            Some(self.pickers[0].chosen(cx)?.id)
        };
        (source != Some(recipient)).then_some((source, recipient))
    }

    pub(super) fn render(&self, mobile: bool, busy: bool, cx: &Context<Directory>) -> Div {
        let mut body=col().max_w(rems(54.)).p_4().gap_4().child("Add a co-owner to active boards. Existing owners keep ownership. The new owner must already have access to each board.");
        let mut group = col()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Choose boards"),
            );
        for (ownerless, id, label) in [
            (false, "ownership-with", "Boards with a current owner"),
            (true, "ownership-without", "Boards without an active owner"),
        ] {
            group = group.child(
                Radio::new(id)
                    .checked(self.ownerless == ownerless)
                    .label(label)
                    .disabled(busy)
                    .on_click(cx.listener(move |d, _, w, cx| {
                        if let Some(form) = &mut d.ownership
                            && form.ownerless != ownerless
                        {
                            form.ownerless = ownerless;
                            form.reset();
                            let picker = &mut form.pickers[0];
                            picker
                                .select
                                .update(cx, |s, cx| s.set_selected_index(None, w, cx));
                            picker.search.update(cx, |s, cx| s.set_value("", w, cx));
                            cx.notify();
                        }
                    })),
            );
        }
        let mut pickers = div()
            .flex()
            .flex_wrap()
            .gap_4()
            .my_3()
            .when(mobile, |d| d.flex_col());
        if !self.ownerless {
            pickers = pickers.child(self.pickers[0].render(false, mobile, busy, cx));
        }
        group = group.child(pickers.child(self.pickers[1].render(true, mobile, busy, cx)));
        if self.ownerless {
            group=group.child("Includes boards with no recorded owner and boards whose owners can no longer sign in as a Member or Admin.");
        } else if let (Some(a), Some(b)) = (self.pickers[0].chosen(cx), self.pickers[1].chosen(cx))
            && a.id == b.id
        {
            group = group.child(
                div()
                    .text_color(cx.theme().danger)
                    .child("Choose a different new owner."),
            );
        }
        body = body.child(
            group.child(
                div().child(
                    button(cx, "ownership-preview", "Preview boards", |d, w, cx| {
                        d.apply_ownership(false, None, w, cx)
                    })
                    .disabled(busy || self.target(cx).is_none()),
                ),
            ),
        );
        if busy {
            body = body.child("Working…");
        }
        if !self.message.is_empty() {
            body = body.child(
                div()
                    .id("ownership-result")
                    .aria_label(self.message.clone())
                    .test_support()
                    .child(self.message.clone()),
            );
        }
        if let Some(preview) = &self.preview
            && let Some(recipient) = self.pickers[1].chosen(cx)
        {
            body = body.child(heading(format!("Preview for {}", recipient.username)));
            if preview.boards.is_empty() {
                return body.child("No eligible boards. The account may already own the matching boards or lack access.");
            }
            body = body.child(format!(
                "{} eligible on this page{}. Restricted board names are hidden.",
                preview.boards.len(),
                if preview.has_more {
                    " · more available"
                } else {
                    ""
                }
            ));
            let mut list = div()
                .id("ownership-boards")
                .max_h(rems(20.))
                .overflow_y_scroll();
            for board in &preview.boards {
                let id = board.board_id;
                let label = board
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Restricted board · {}", &id.to_string()[..8]));
                list = list.child(
                    div().py_1().child(
                        Checkbox::new(SharedString::from(format!("ownership-board-{id}")))
                            .accessibility_label(label.clone())
                            .label(label)
                            .checked(self.chosen.contains(&id))
                            .disabled(busy)
                            .on_click(cx.listener(move |d, checked: &bool, _, cx| {
                                if let Some(form) = &mut d.ownership {
                                    if *checked {
                                        form.chosen.insert(id);
                                    } else {
                                        form.chosen.remove(&id);
                                    }
                                    cx.notify();
                                }
                            })),
                    ),
                );
            }
            let count = self.chosen.len();
            let mut actions = row().gap_4().child(
                button(
                    cx,
                    "ownership-add",
                    format!(
                        "Add owner to {count} {}",
                        if count == 1 { "board" } else { "boards" }
                    ),
                    |d, w, cx| d.apply_ownership(true, None, w, cx),
                )
                .primary()
                .disabled(count == 0 || busy),
            );
            if preview.has_more
                && let Some(last) = preview.boards.last()
            {
                let id = last.board_id;
                actions = actions.child(
                    button(
                        cx,
                        "ownership-next",
                        "Preview next page",
                        move |d, w, cx| d.apply_ownership(false, Some(id), w, cx),
                    )
                    .disabled(busy),
                );
            }
            body = body.child(list).child(actions);
        }
        body
    }
}

impl Directory {
    fn ownership_response(
        &mut self,
        response: Result<DirectoryPage, EditError>,
        cx: &mut Context<Self>,
    ) -> Result<OwnershipPage, String> {
        match response {
            Ok(mut page)
                if page.role == "owner"
                    && !page.error.as_deref().is_some_and(|e| {
                        e.starts_with("ACCESS:") || e.starts_with("FORBIDDEN:")
                    }) =>
            {
                if let Some(error) = page.error {
                    return Err(error);
                }
                let data = page
                    .ownership
                    .take()
                    .ok_or_else(|| "Could not load board ownership. Try again.".to_owned())?;
                self.page = page;
                Ok(data)
            }
            Err(EditError::SessionRejected) => {
                let owner = self.owner.clone();
                cx.defer(move |cx| {
                    _ = owner.update(cx, |_, cx| cx.emit(WorkspaceEvent::SessionRejected));
                });
                self.deny_ownership(cx)
            }
            Err(error) if !matches!(error, EditError::PermissionDenied) => {
                Err(home::reason(&error).into())
            }
            _ => self.deny_ownership(cx),
        }
    }

    fn deny_ownership(&mut self, cx: &mut Context<Self>) -> Result<OwnershipPage, String> {
        self.page = Default::default();
        self.ownership = None;
        self.editor = None;
        self.sidebar_open = false;
        self.error = DENIED.into();
        self.generation += 1;
        self.loading = false;
        self.busy = false;
        cx.notify();
        Err(DENIED.into())
    }

    pub(super) fn accept_ownership(
        &mut self,
        response: Result<DirectoryPage, EditError>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.ownership_response(response, cx) {
            Ok(data) => {
                if self.ownership.is_none() {
                    self.ownership = Some(OwnerForm {
                        ownerless: false,
                        pickers: [
                            Picker::new(false, data.sources, w, cx),
                            Picker::new(true, data.recipients, w, cx),
                        ],
                        preview: None,
                        chosen: HashSet::new(),
                        message: String::new(),
                    });
                }
            }
            Err(error) => self.error = error,
        }
        cx.notify();
    }

    fn search_owners(&mut self, recipients: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.ownership else {
            return;
        };
        let index = recipients as usize;
        let picker = &mut form.pickers[index];
        let search = picker.search.read(cx).value().to_string();
        let services = self.services.clone();
        let query = self.query.clone();
        picker.error.clear();
        picker.request = Some(cx.spawn_in(w, async move |this, cx| {
            if !search.is_empty() {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
            let result = services
                .directory(DirectoryRequest {
                    query,
                    action: Some(Action::Ownership(OwnershipAction::Choices {
                        recipients,
                        search,
                    })),
                })
                .await;
            _ = this.update_in(cx, |d, w, cx| {
                let response = d.ownership_response(result, cx);
                let Some(form) = &mut d.ownership else { return };
                let picker = &mut form.pickers[index];
                picker.request = None;
                match response {
                    Ok(data) => {
                        picker.accounts = if recipients {
                            data.recipients
                        } else {
                            data.sources
                        };
                        picker.select.update(cx, |s, cx| {
                            s.set_items(
                                picker.accounts.iter().cloned().map(Account).collect(),
                                w,
                                cx,
                            )
                        });
                    }
                    Err(e) => picker.error = e,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn apply_ownership(
        &mut self,
        add: bool,
        after: Option<Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.loading {
            return;
        }
        let Some(form) = &mut self.ownership else {
            return;
        };
        let Some((current_owner_id, recipient_id)) = form.target(cx) else {
            return;
        };
        let action = if add {
            let Some(preview) = &form.preview else { return };
            let selection: Vec<_> = preview
                .boards
                .iter()
                .filter(|b| form.chosen.contains(&b.board_id))
                .map(|b| (b.board_id, b.revision))
                .collect();
            if selection.is_empty() {
                return;
            }
            form.message.clear();
            OwnershipAction::Add {
                current_owner_id,
                recipient_id,
                selection,
            }
        } else {
            form.reset();
            OwnershipAction::Preview {
                current_owner_id,
                recipient_id,
                after,
            }
        };
        self.busy = true;
        self.generation += 1;
        let generation = self.generation;
        let request = self.services.directory(DirectoryRequest {
            query: self.query.clone(),
            action: Some(Action::Ownership(action)),
        });
        cx.spawn_in(w,async move |this,cx|{
            let response=request.await;
            _=this.update_in(cx,|d,w,cx|{
                if d.generation!=generation{return}
                d.busy=false;
                let response=d.ownership_response(response,cx);
                let Some(form)=&mut d.ownership else{return};
                form.reset();
                match response{
                    Ok(data) if add=>{
                        form.message=if let Some((changed,skipped))=data.result{
                            format!("{changed} changed · {skipped} skipped. Preview again for remaining eligible boards.")
                        }else{"Preview again before retrying.".into()};
                        d.search_owners(false,w,cx);
                    }
                    Ok(data)=>{
                        form.chosen=data.boards.iter().map(|b|b.board_id).collect();
                        form.preview=Some(data);
                    }
                    Err(e)=>form.message=if add{format!("{e} Preview again before retrying.")}else{e},
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
