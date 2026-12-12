//! The one item conversation surface, with explicit desktop and phone presentation.
use super::{Session, UPDATES_EMPTY_BODY, UPDATES_EMPTY_TITLE};
use boardcraft_mobile_edit_client::{
    ChangePost, ConversationPage, ConversationPost, EditError, POST_BODY_LIMIT, POST_PAGE_SIZE,
    PostAction, SavePost,
};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Task, TestSupportExt, Window,
    base::Disableable,
    component::{
        ActiveTheme, Icon, WindowExt,
        button::{Button, ButtonVariants},
        input::{InputEvent, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        spinner::Spinner,
        text::TextView,
    },
    div,
    prelude::FluentBuilder,
    px,
};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
struct Draft {
    id: Uuid,
    parent_id: Option<Uuid>,
    body: String,
    editing: bool,
    revision: i64,
}

#[derive(Default)]
struct DraftJournal {
    loaded: bool,
    stored: Option<String>,
    wanted: Option<String>,
    writing: bool,
    failed: bool,
}

pub(super) struct Updates {
    session: Session,
    board: Uuid,
    item: Uuid,
    actor: Option<Uuid>,
    desktop: bool,
    page: Option<ConversationPage>,
    loading: bool,
    writing: bool,
    error: Option<String>,
    request: Option<Task<()>>,
    write: Option<Task<()>>,
    thread: Option<Uuid>,
    editor: String,
    expanded: bool,
    input: Entity<TextareaState>,
    drafts: BTreeMap<String, Draft>,
    journal: Rc<RefCell<DraftJournal>>,
    input_subscription: Subscription,
    scroll: ScrollHandle,
    conflict: bool,
    focus: FocusHandle,
}

impl Updates {
    pub(super) fn new(
        session: Session,
        board: Uuid,
        item: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder("Write an update and mention others with @")
        });
        let input_subscription = cx.subscribe_in(&input, window, |view, input, event, _, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let text = input.read(cx).value().to_string();
            if let Some(draft) = view.drafts.get_mut(&view.editor) {
                draft.body = text;
            }
            view.persist(cx);
            cx.notify();
        });
        let mut drafts = BTreeMap::new();
        drafts.insert(
            "new".into(),
            Draft {
                id: Uuid::new_v4(),
                parent_id: None,
                body: String::new(),
                editing: false,
                revision: 0,
            },
        );
        let view = Self {
            session,
            board,
            item,
            actor: None,
            desktop: false,
            page: None,
            loading: false,
            writing: false,
            error: None,
            request: None,
            write: None,
            thread: None,
            editor: "new".into(),
            expanded: false,
            input,
            drafts,
            journal: Rc::new(RefCell::new(DraftJournal::default())),
            input_subscription,
            scroll: ScrollHandle::new(),
            conflict: false,
            focus: cx.focus_handle().tab_stop(true),
        };
        view
    }

    pub(super) fn set_actor(&mut self, actor: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if actor.is_nil() || self.actor == Some(actor) {
            return;
        }
        if self.actor.is_some() {
            self.drafts.clear();
            self.drafts.insert(
                "new".into(),
                Draft {
                    id: Uuid::new_v4(),
                    parent_id: None,
                    body: String::new(),
                    editing: false,
                    revision: 0,
                },
            );
            self.editor = "new".into();
            self.expanded = false;
            self.thread = None;
            self.page = None;
            self.input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.actor = Some(actor);
        self.journal = Rc::new(RefCell::new(DraftJournal::default()));
        let session = self.session.clone();
        let key = self.journal_key().expect("accepted actor");
        cx.spawn_in(window, async move |owner, cx| {
            let loaded = session.read_cell_draft(key).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                if view.actor != Some(actor) {
                    return;
                }
                view.journal.borrow_mut().loaded = true;
                match loaded {
                    Ok(saved) => {
                        if let Some(saved) = &saved {
                            if let Ok(drafts) =
                                serde_json::from_str::<BTreeMap<String, Draft>>(saved)
                            {
                                for (key, draft) in drafts {
                                    if view
                                        .drafts
                                        .get(&key)
                                        .is_none_or(|current| current.body.is_empty())
                                    {
                                        view.drafts.insert(key, draft);
                                    }
                                }
                            }
                        }
                        view.journal.borrow_mut().stored = saved;
                        let text = view
                            .drafts
                            .get(&view.editor)
                            .map(|draft| draft.body.clone())
                            .unwrap_or_default();
                        view.input
                            .update(cx, |input, cx| input.set_value(text, window, cx));
                        view.persist(cx);
                    }
                    Err(()) => view.journal.borrow_mut().failed = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.writing {
            return true;
        }
        if self.expanded {
            self.cancel_editor(window, cx);
            return true;
        }
        if self.thread.take().is_some() {
            self.scroll.set_offset(Default::default());
            self.focus.focus(window, cx);
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn use_desktop(&mut self, cx: &mut Context<Self>) {
        self.desktop = true;
        cx.notify();
    }

    pub(super) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.is_none() && !self.loading {
            self.load(0, window, cx);
        }
    }

    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load(0, window, cx);
    }

    pub(super) fn count(&self) -> Option<u32> {
        self.page.as_ref().map(|page| page.total_count)
    }

    fn journal_key(&self) -> Option<String> {
        self.actor
            .map(|actor| format!("conversation:{actor}:{}:{}", self.board, self.item))
    }

    fn journal_wanted(&self) -> Option<String> {
        let drafts: BTreeMap<_, _> = self
            .drafts
            .iter()
            .filter(|(_, draft)| !draft.body.is_empty())
            .collect();
        (!drafts.is_empty())
            .then(|| serde_json::to_string(&drafts).ok())
            .flatten()
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        let wanted = self.journal_wanted();
        {
            let mut journal = self.journal.borrow_mut();
            journal.wanted = wanted;
            if !journal.loaded
                || journal.writing
                || journal.failed
                || journal.wanted == journal.stored
            {
                return;
            }
            journal.writing = true;
        }
        let Some(key) = self.journal_key() else {
            return;
        };
        let (session, journal) = (self.session.clone(), self.journal.clone());
        // The serialized latest draft belongs to this screen's journal. This loop
        // finishes pending text even when the screen closes during an older CAS.
        cx.spawn(async move |owner, cx| {
            loop {
                let (expected, wanted) = {
                    let mut journal = journal.borrow_mut();
                    if journal.wanted == journal.stored {
                        journal.writing = false;
                        break;
                    }
                    (journal.stored.clone(), journal.wanted.clone())
                };
                let result = session
                    .update_cell_draft(key.clone(), expected, wanted.clone())
                    .await;
                let mut journal = journal.borrow_mut();
                if result == Ok(true) {
                    journal.stored = wanted;
                } else {
                    journal.failed = true;
                    journal.writing = false;
                    break;
                }
            }
            let _ = owner.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn can_write(&self) -> bool {
        self.page.as_ref().is_some_and(|page| page.can_write)
    }

    fn load(&mut self, offset: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.writing {
            return;
        }
        self.loading = true;
        self.error = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.request = Some(cx.spawn_in(window, async move |owner, cx| {
            let result =
                crate::session::read_conversation(&session, board, item, offset, &executor).await;
            let _ = owner.update_in(cx, |view, _, cx| {
                view.loading = false;
                view.request = None;
                match result {
                    Ok(mut page) => {
                        if offset > 0 {
                            if let Some(previous) = &view.page {
                                let mut posts = previous.posts.clone();
                                for post in page.posts {
                                    if let Some(old) =
                                        posts.iter_mut().find(|old| old.id == post.id)
                                    {
                                        *old = post;
                                    } else {
                                        posts.push(post);
                                    }
                                }
                                page.posts = posts;
                            }
                        }
                        view.page = Some(page);
                    }
                    Err(error) => {
                        view.error = Some(format!(
                            "Could not load updates. {}",
                            crate::home::reason(&error)
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_editor(
        &mut self,
        post: Option<ConversationPost>,
        parent: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_write() || self.writing {
            return;
        }
        let editing = post.is_some();
        let id = post.as_ref().map_or_else(Uuid::new_v4, |post| post.id);
        let parent_id = post.as_ref().map_or(parent, |post| post.parent_id);
        let key = if editing {
            format!("edit-{id}")
        } else if let Some(parent) = parent_id {
            format!("reply-{parent}")
        } else {
            "new".into()
        };
        let revision = self.page.as_ref().map_or(0, |page| page.item_revision);
        self.drafts.entry(key.clone()).or_insert_with(|| Draft {
            id,
            parent_id,
            body: post.map(|post| post.body).unwrap_or_default(),
            editing,
            revision,
        });
        self.editor = key;
        self.expanded = true;
        self.conflict = false;
        self.error = None;
        let body = self.drafts[&self.editor].body.clone();
        self.input.update(cx, |input, cx| {
            input.set_value(body, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing {
            return;
        }
        self.expanded = false;
        self.conflict = false;
        self.editor = "new".into();
        self.drafts
            .entry(self.editor.clone())
            .or_insert_with(|| Draft {
                id: Uuid::new_v4(),
                parent_id: None,
                body: String::new(),
                editing: false,
                revision: 0,
            });
        let text = self.drafts[&self.editor].body.clone();
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_write() || self.writing || self.conflict {
            return;
        }
        let Some(draft) = self.drafts.get(&self.editor).cloned() else {
            return;
        };
        if draft.body.trim().is_empty() || draft.body.encode_utf16().count() > POST_BODY_LIMIT {
            self.error = Some("Write an update up to 100,000 characters.".into());
            cx.notify();
            return;
        }
        let input = SavePost {
            id: draft.id,
            parent_id: draft.parent_id,
            body: draft.body.clone(),
            item_revision: if draft.editing {
                draft.revision
            } else {
                self.page.as_ref().unwrap().item_revision
            },
        };
        self.writing = true;
        self.error = None;
        let (session, board, item, key) = (
            self.session.clone(),
            self.board,
            self.item,
            self.editor.clone(),
        );
        let executor = cx.background_executor().clone();
        self.write = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = crate::session::save_post(&session, board, item, input, &executor).await;
            let _ = owner.update_in(cx, |view, window, cx| {
                view.writing = false;
                view.write = None;
                match result {
                    Ok(page) => {
                        view.page = Some(page);
                        if view.drafts.get(&key).is_some_and(|current| {
                            current.body == draft.body && current.id == draft.id
                        }) {
                            view.drafts.remove(&key);
                        }
                        view.cancel_editor(window, cx);
                        view.persist(cx);
                    }
                    Err(error) => {
                        view.conflict = error == EditError::Conflict && draft.editing;
                        view.error = Some(if error == EditError::Conflict {
                            "This item changed. Your draft is retained; refresh updates and retry."
                                .into()
                        } else {
                            format!(
                                "Could not save. Your draft is retained. {}",
                                crate::home::reason(&error)
                            )
                        });
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn change(
        &mut self,
        post: ConversationPost,
        action: PostAction,
        value: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_write() || self.writing {
            return;
        }
        let input = ChangePost {
            id: post.id,
            item_revision: self.page.as_ref().unwrap().item_revision,
            action,
            value,
            reaction: (action == PostAction::React).then(|| "like".into()),
        };
        self.writing = true;
        self.error = None;
        let (session, board, item) = (self.session.clone(), self.board, self.item);
        let executor = cx.background_executor().clone();
        self.write = Some(cx.spawn_in(window, async move |owner, cx| {
            let result = crate::session::change_post(&session, board, item, input, &executor).await;
            let _ = owner.update_in(cx, |view, _, cx| {
                view.writing = false;
                view.write = None;
                match result {
                    Ok(page) => {
                        if action == PostAction::Delete && view.thread == Some(post.id) {
                            view.thread = None;
                        }
                        view.page = Some(page);
                    }
                    Err(error) => {
                        view.error = Some(format!(
                            "Could not change this update. {}",
                            crate::home::reason(&error)
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn confirm_delete(
        &mut self,
        post: ConversationPost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let owner = owner.clone();
            let post = post.clone();
            alert
                .title(if post.parent_id.is_some() {
                    "Delete this reply?"
                } else {
                    "Delete this update and its replies and attachments?"
                })
                .confirm()
                .ok_text("Delete")
                .on_ok(move |_, window, cx| {
                    let _ = owner.update(cx, |view, cx| {
                        view.change(post.clone(), PostAction::Delete, true, window, cx)
                    });
                    true
                })
        });
    }

    fn composer(&self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = self.writing || !self.can_write();
        let draft = self.drafts.get(&self.editor);
        let label = if draft.is_some_and(|draft| draft.editing) {
            "Save"
        } else if draft.is_some_and(|draft| draft.parent_id.is_some()) {
            "Reply"
        } else {
            "Update"
        };
        div()
            .id("updates-composer")
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .p_3()
            .border_1()
            .border_color(cx.theme().border)
            .rounded_lg()
            .child(
                Textarea::new(&self.input)
                    .accessibility_id("updates-input")
                    .aria_label(if label == "Reply" {
                        "Write a reply"
                    } else {
                        "Write an update"
                    })
                    .w_full()
                    .appearance(false)
                    .disabled(disabled),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1())
                    .child(
                        Button::new("updates-cancel")
                            .ghost()
                            .label("Cancel")
                            .disabled(self.writing)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.cancel_editor(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("updates-submit")
                            .primary()
                            .label(label)
                            .loading(self.writing)
                            .disabled(
                                disabled
                                    || self.conflict
                                    || draft.is_none_or(|draft| draft.body.trim().is_empty()),
                            )
                            .on_click(cx.listener(|view, _, window, cx| view.submit(window, cx))),
                    ),
            )
            .into_any_element()
    }

    fn post_card(&self, post: &ConversationPost, cx: &mut Context<Self>) -> AnyElement {
        let id = post.id;
        let is_reply = post.parent_id.is_some();
        let disabled = !self.can_write() || self.writing;
        let liked = post
            .reactions
            .iter()
            .find(|reaction| reaction.kind == "like");
        let selected = liked.is_some_and(|reaction| reaction.selected);
        let count = liked.map_or(0, |reaction| reaction.count);
        let initials = post
            .author_name
            .split_whitespace()
            .take(2)
            .filter_map(|part| part.chars().next())
            .collect::<String>()
            .to_uppercase();
        let time =
            crate::inbox::relative_time(Some(&post.created_at), crate::inbox::now_millis() / 1000);
        let pin = post.pinned;
        let edit_post = post.clone();
        let delete_post = post.clone();
        let pin_post = post.clone();
        let owner = cx.weak_entity();
        let options = Button::new(SharedString::from(format!("update-options-{id}")))
            .ghost()
            .icon(gpui_kit::assets::IconName::Ellipsis)
            .accessibility_label("Update options")
            .disabled(disabled)
            .dropdown_menu(move |menu, _, _| {
                let edit_owner = owner.clone();
                let pin_owner = owner.clone();
                let delete_owner = owner.clone();
                let edit_post = edit_post.clone();
                let delete_post = delete_post.clone();
                let pin_post = pin_post.clone();
                menu.item(PopupMenuItem::new("Edit").on_click(move |_, window, cx| {
                    let _ = edit_owner.update(cx, |view, cx| {
                        view.open_editor(Some(edit_post.clone()), None, window, cx)
                    });
                }))
                .when(!is_reply, |menu| {
                    menu.item(
                        PopupMenuItem::new(if pin { "Unpin" } else { "Pin to top" }).on_click(
                            move |_, window, cx| {
                                let _ = pin_owner.update(cx, |view, cx| {
                                    view.change(pin_post.clone(), PostAction::Pin, !pin, window, cx)
                                });
                            },
                        ),
                    )
                })
                .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                    let _ = delete_owner.update(cx, |view, cx| {
                        view.confirm_delete(delete_post.clone(), window, cx)
                    });
                }))
            });
        let like_post = post.clone();
        let reply_post = post.clone();
        let body = div()
            .id(SharedString::from(format!("update-{id}")))
            .test_support()
            .aria_label(format!("Update by {}", post.author_name))
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_2()
            .p_4()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(if self.desktop { px(8.) } else { px(22.) })
            .when(is_reply && self.desktop, |card| {
                card.ml_6().bg(cx.theme().muted)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(if self.desktop { px(30.) } else { px(48.) })
                            .rounded_full()
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_sm()
                            .child(initials),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .truncate()
                                    .child(post.author_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{time}{}{}",
                                        if post.edited { " · Edited" } else { "" },
                                        if post.pinned { " · Pinned" } else { "" }
                                    )),
                            ),
                    )
                    .when(post.can_edit, |header| header.child(options)),
            )
            .child(
                if self.desktop
                    && self.expanded
                    && self
                        .drafts
                        .get(&self.editor)
                        .is_some_and(|draft| draft.editing && draft.id == id)
                {
                    self.composer(cx)
                } else {
                    div()
                        .id(SharedString::from(format!("update-body-{id}")))
                        .test_support()
                        .aria_label(post.body.clone())
                        .min_w_0()
                        .child(
                            TextView::markdown(
                                SharedString::from(format!("update-markdown-{id}")),
                                post.body.clone(),
                            )
                            .selectable(true),
                        )
                        .into_any_element()
                },
            )
            .when(count > 0, |card| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(gpui_kit::assets::IconName::ThumbsUp).size(px(16.)))
                        .child(count.to_string()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_2()
                    .child(
                        Button::new(SharedString::from(format!("update-like-{id}")))
                            .ghost()
                            .label(if selected { "Liked" } else { "Like" })
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.change(
                                    like_post.clone(),
                                    PostAction::React,
                                    !selected,
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("update-reply-{id}")))
                            .ghost()
                            .label("Reply")
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let root = reply_post.parent_id.unwrap_or(reply_post.id);
                                if !view.desktop {
                                    view.thread = Some(root);
                                    view.scroll.set_offset(Default::default());
                                }
                                view.open_editor(None, Some(root), window, cx);
                            })),
                    ),
            );
        body.into_any_element()
    }
}

impl Render for Updates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = &self.input_subscription;
        let mut feed = div().flex().flex_col().gap_4().min_w_0().w_full();
        if self.loading && self.page.is_none() {
            feed = feed.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_4()
                    .child(Spinner::new())
                    .child("Loading updates…"),
            );
        }
        if let Some(error) = &self.error {
            feed = feed.child(
                div()
                    .id("updates-error")
                    .test_support()
                    .aria_label(error.clone())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_color(cx.theme().danger).child(error.clone()))
                    .child(
                        Button::new("updates-retry")
                            .label("Refresh updates")
                            .disabled(self.loading || self.writing)
                            .on_click(cx.listener(|view, _, window, cx| view.load(0, window, cx))),
                    ),
            );
        }
        if self.conflict && self.page.is_some() {
            let latest = self.drafts.get(&self.editor).and_then(|draft| {
                self.page
                    .as_ref()?
                    .posts
                    .iter()
                    .find(|post| post.id == draft.id)
            });
            if let Some(latest) = latest {
                feed = feed.child(div().p_3().border_1().border_color(cx.theme().border)
                    .child("This update changed. Review the latest saved value; your draft is unchanged.")
                    .child(TextView::markdown("updates-conflict-latest", latest.body.clone()))
                    .child(Button::new("updates-replace").label("Replace latest update with my draft")
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(draft) = view.drafts.get_mut(&view.editor) {
                                draft.revision = view.page.as_ref().unwrap().item_revision;
                                view.conflict = false; view.persist(cx); cx.notify();
                            }
                        }))));
            }
        }
        if let Some(draft) = self.drafts.get(&self.editor).filter(|draft| draft.editing) {
            if self
                .page
                .as_ref()
                .is_some_and(|page| !page.posts.iter().any(|post| post.id == draft.id))
            {
                feed = feed.child(div().id("updates-missing-draft").test_support()
                    .aria_label("This update is no longer in the refreshed results. Your draft is retained; copy its text or cancel editing.")
                    .text_sm().text_color(cx.theme().muted_foreground)
                    .child("This update is no longer in the refreshed results. Your draft is retained; copy its text or cancel editing."));
            }
        }
        if self.desktop && self.can_write() {
            feed = feed.child(if self.expanded && self.editor == "new" {
                self.composer(cx)
            } else {
                Button::new("updates-write")
                    .outline()
                    .label("Write an update and mention others with @")
                    .w_full()
                    .h(px(76.))
                    .on_click(
                        cx.listener(|view, _, window, cx| view.open_editor(None, None, window, cx)),
                    )
                    .into_any_element()
            });
        }
        if self.page.as_ref().is_some_and(|page| page.posts.is_empty()) {
            feed = feed.child(
                div()
                    .id("mobile-item-updates-empty")
                    .test_support()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .py_10()
                    .when(self.desktop, |empty| {
                        empty.child(
                            div()
                                .flex()
                                .gap_3()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    Icon::new(gpui_kit::assets::IconName::MessageSquare)
                                        .size(px(28.)),
                                )
                                .child(Icon::new(gpui_kit::assets::IconName::File).size(px(28.))),
                        )
                    })
                    .child(
                        div()
                            .id("mobile-item-updates-title")
                            .test_support()
                            .aria_label(if self.desktop {
                                "No updates yet"
                            } else {
                                UPDATES_EMPTY_TITLE
                            })
                            .font_weight(FontWeight::BOLD)
                            .text_lg()
                            .text_center()
                            .child(if self.desktop {
                                "No updates yet"
                            } else {
                                UPDATES_EMPTY_TITLE
                            }),
                    )
                    .when(!self.desktop, |empty| {
                        empty.child(
                            div()
                                .id("mobile-item-updates-body")
                                .test_support()
                                .aria_label(UPDATES_EMPTY_BODY)
                                .text_sm()
                                .text_center()
                                .text_color(cx.theme().muted_foreground)
                                .child(UPDATES_EMPTY_BODY),
                        )
                    }),
            );
        }
        if let Some(page) = &self.page {
            for post in page.posts.iter().filter(|post| {
                post.parent_id.is_none()
                    && self
                        .thread
                        .is_none_or(|root| self.desktop || post.id == root)
            }) {
                let mut thread = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .min_w_0()
                    .w_full()
                    .child(self.post_card(post, cx));
                if self.desktop || self.thread.is_some() {
                    for reply in page
                        .posts
                        .iter()
                        .filter(|reply| reply.parent_id == Some(post.id))
                    {
                        thread = thread.child(self.post_card(reply, cx));
                    }
                }
                if self.desktop
                    && self.expanded
                    && self
                        .drafts
                        .get(&self.editor)
                        .is_some_and(|draft| !draft.editing && draft.parent_id == Some(post.id))
                {
                    thread = thread.child(self.composer(cx));
                }
                feed = feed.child(thread);
            }
            if page.has_more && self.thread.is_none() {
                let offset = page.offset + POST_PAGE_SIZE;
                feed = feed.child(
                    Button::new("updates-more")
                        .label("Load more updates")
                        .loading(self.loading)
                        .disabled(self.loading || self.writing)
                        .on_click(
                            cx.listener(move |view, _, window, cx| view.load(offset, window, cx)),
                        ),
                );
            }
        }
        let mut surface = div()
            .id("item-updates")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_2();
        surface = surface.on_key_down(cx.listener(
            |view, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && view.dismiss(window, cx) {
                    cx.stop_propagation();
                }
            },
        ));
        if !self.desktop && self.thread.is_some() {
            surface = surface.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("updates-thread-back")
                            .ghost()
                            .label("←")
                            .accessibility_label("Back to updates")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.thread = None;
                                view.cancel_editor(window, cx);
                            })),
                    )
                    .child(div().font_weight(FontWeight::BOLD).child("Replies")),
            );
        }
        surface = surface.child(
            div()
                .id("updates-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(feed),
        );
        if !self.desktop && self.can_write() {
            if self.expanded {
                surface = surface.child(self.composer(cx));
            } else {
                surface = surface.child(
                    Button::new("updates-write")
                        .outline()
                        .label("Write an update")
                        .w_full()
                        .disabled(self.writing)
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.open_editor(None, view.thread, window, cx)
                        })),
                );
            }
        }
        if self.journal.borrow().failed {
            surface = surface.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child("Your draft is retained here, but could not be saved on this device."),
            );
        }
        surface
    }
}
