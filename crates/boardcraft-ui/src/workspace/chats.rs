//! Shared workspace chat directory and chronological conversation.
use super::*;
use boardcraft_mobile_edit_client::{WorkspaceChatDetail, WorkspaceChatMessage, WorkspaceChatPage};
use gpui_kit::{
    EntityInputHandler, ScrollHandle,
    component::input::{Textarea, TextareaState},
};
use std::{collections::HashMap, time::Duration};

use futures::{
    FutureExt,
    future::{LocalBoxFuture, Shared},
};
type DraftSave = Shared<LocalBoxFuture<'static, Result<(), Option<String>>>>;

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedDraft {
    text: String,
    pending: Option<(Uuid, String)>,
}

struct Draft {
    actor: Option<String>,
    loading: bool,
    recovery: bool,
    storage_error: bool,
    key: Option<String>,
    saved: Option<String>,
    previous: Option<DraftSave>,
    save_revision: u64,
    input: Entity<TextareaState>,
    pending: Option<(Uuid, String)>,
    writing: Option<Uuid>,
    error: Option<&'static str>,
    _changes: Subscription,
}

pub(super) struct Chats {
    pub(super) search: Entity<InputState>,
    _search: Subscription,
    page: Option<WorkspaceChatPage>,
    pub(super) id: Option<Uuid>,
    detail: Option<WorkspaceChatDetail>,
    drafts: HashMap<Uuid, Draft>,
    read: Option<Task<()>>,
    read_revision: u64,
    refresh: Option<Task<()>>,
    error: Option<&'static str>,
    confirm: Option<Uuid>,
    scroll: ScrollHandle,
}
impl Chats {
    pub(super) fn directory(&self) -> bool {
        self.id.is_none()
    }
    pub(super) fn new(w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Search workspace chats")
                .validate(|s, _| s.encode_utf16().count() <= 160)
        });
        let sub = cx.subscribe_in(&search, w, |v, input, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::Change)
                && matches!(v.page, Page::Chats)
                && v.chats.directory()
            {
                let text = input.read(cx).value();
                if let Some(id) = v.workspace_chat_link_id(text.trim()) {
                    v.open_workspace_chats(Some(id), w, cx);
                    input.update(cx, |input, cx| input.set_value("", w, cx));
                    return;
                }
                v.chats.page = None;
                v.read_directory(false, true, w, cx);
            }
        });
        Self {
            search,
            _search: sub,
            page: None,
            id: None,
            detail: None,
            drafts: HashMap::new(),
            read: None,
            read_revision: 0,
            refresh: None,
            error: None,
            confirm: None,
            scroll: ScrollHandle::new(),
        }
    }
}

fn timestamp(session: &Session, raw: &str) -> Option<String> {
    use gpui_kit::component::calendar::Date;
    let instant = crate::inbox::instant_millis(raw)?;
    let minutes = instant.div_euclid(60_000);
    let local = minutes + i64::from(session.utc_offset_minutes_at(instant).unwrap_or(0));
    let Date::Single(Some(day)) = Date::Single(raw.get(..10)?.parse().ok()) else {
        return None;
    };
    let day = match local.div_euclid(1440) - minutes.div_euclid(1440) {
        1 => day.tomorrow().ok()?,
        -1 => day.yesterday().ok()?,
        _ => day,
    };
    let time = format!(
        "{:02}:{:02}",
        local.rem_euclid(1440) / 60,
        local.rem_euclid(60)
    );
    crate::item_value::local_timestamp_caption(
        &day.to_string(),
        &time,
        &session.user_presentation(),
        true,
    )
}

fn merge(
    messages: &mut Vec<WorkspaceChatMessage>,
    incoming: impl IntoIterator<Item = WorkspaceChatMessage>,
) {
    let mut rows: HashMap<_, _> = messages.drain(..).map(|m| (m.id, m)).collect();
    for m in incoming {
        // A read may finish after a successful delete.
        if !rows.get(&m.id).is_some_and(|old| old.deleted_at.is_some()) {
            rows.insert(m.id, m);
        }
    }
    messages.extend(rows.into_values());
    messages.sort_by_key(|m| m.sequence);
}

impl Workspace {
    /// The browser, Android VIEW intents and pasted chat links share one route.
    pub fn workspace_chat_web_path(path: &str) -> Option<Uuid> {
        let value = path.strip_prefix("/web/chats/workspaces/")?;
        let id = Uuid::parse_str(value).ok()?;
        (!id.is_nil() && id.to_string().eq_ignore_ascii_case(value)).then_some(id)
    }

    /// A link never changes the server or the authenticated account.
    pub fn workspace_chat_link_id(&self, link: &str) -> Option<Uuid> {
        if let Some(path) = link.strip_prefix("boardcraft://chats/workspaces/") {
            return Self::workspace_chat_web_path(&format!("/web/chats/workspaces/{path}"));
        }
        let start = link.find("/web/chats/workspaces/")?;
        let id = Self::workspace_chat_web_path(&link[start..])?;
        self.session
            .workspace_chat_link(id)
            .eq_ignore_ascii_case(link)
            .then_some(id)
    }

    pub fn open_workspace_chats(
        &mut self,
        id: Option<Uuid>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.page, Page::Board) && self.is_busy(cx) {
            return;
        }
        self.begin_auxiliary(Page::Chats, w, cx);
        self.finish_auxiliary(cx);
        cx.emit(WorkspaceEvent::ChatsOpened(id));
        let state = &mut self.chats;
        state.id = id;
        state.detail = None;
        state.read = None;
        state.read_revision = state.read_revision.wrapping_add(1);
        state.refresh = None;
        state.confirm = None;
        state.scroll = ScrollHandle::new();
        if let Some(id) = id {
            let restore = !state.drafts.contains_key(&id);
            state.drafts.entry(id).or_insert_with(|| {
                let input = cx.new(|cx| {
                    let mut s = TextareaState::new(w, cx).auto_grow(2, 6);
                    s.set_placeholder("Message this workspace", w, cx);
                    s
                });
                let changes = cx.subscribe(&input, move |v, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        drop(
                            v.chats
                                .drafts
                                .get_mut(&id)
                                .unwrap()
                                .persist(&v.session, id, cx),
                        );
                        cx.notify();
                    }
                });
                Draft {
                    actor: None,
                    input,
                    pending: None,
                    writing: None,
                    error: None,
                    _changes: changes,
                    loading: true,
                    recovery: false,
                    storage_error: false,
                    key: None,
                    saved: None,
                    previous: None,
                    save_revision: 0,
                }
            });
            if restore {
                self.restore_chat_draft(id, w, cx);
            }
            self.read_chat(false, w, cx);
        } else {
            self.read_directory(false, false, w, cx);
        }
    }

    fn restore_chat_draft(&self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        let session = self.session.clone();
        cx.spawn_in(w, async move |owner, cx| {
            let stored = async {
                let profile = services.personal_profile().await.map_err(|_| ())?;
                let actor = Uuid::parse_str(&profile.id).map_err(|_| ())?;
                let key = format!("workspace-chat:{actor}:{id}");
                let value = session.read_label_draft(key.clone()).await?;
                Ok::<_, ()>((profile.id, key, value))
            }
            .await;
            _ = owner.update_in(cx, |v, w, cx| {
                let state = &mut v.chats;
                let draft = state.drafts.get_mut(&id).unwrap();
                draft.loading = false;
                match stored {
                    Ok((actor, key, value)) => {
                        draft.actor = Some(actor);
                        draft.key = Some(key);
                        draft.saved = value.clone();
                        if let Some(value) = value {
                            match serde_json::from_str::<SavedDraft>(&value) {
                                Ok(saved) if saved.text.encode_utf16().count() <= 10000 => {
                                    draft
                                        .input
                                        .update(cx, |s, cx| s.set_value(saved.text, w, cx));
                                    draft.pending = saved.pending;
                                    if draft.pending.as_ref().is_some_and(|(key, text)| {
                                        key.is_nil()
                                            || text.trim().is_empty()
                                            || text.encode_utf16().count() > 10000
                                    }) {
                                        draft.recovery = true;
                                        draft.pending = None;
                                    }
                                    if let Some((key, _)) = &draft.pending
                                        && state.detail.as_ref().is_some_and(|d| {
                                            d.channel.workspace_id == id
                                                && d.messages.iter().any(|m| {
                                                    m.id == *key
                                                        && draft.actor.as_ref()
                                                            == Some(&m.author_id)
                                                })
                                        })
                                    {
                                        draft.accept(w, cx);
                                        drop(draft.persist(&v.session, id, cx));
                                    }
                                }
                                _ => draft.recovery = true,
                            }
                        }
                    }
                    Err(()) => {
                        draft.storage_error = true;
                        draft.recovery = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn dismiss_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if w.has_active_dialog(cx) {
            w.close_dialog(cx);
        } else if self.chats.confirm.is_some() {
            self.chats.confirm = None;
            cx.notify();
        } else if self.chats.id.is_some() {
            self.open_workspace_chats(None, w, cx);
        } else {
            return false;
        }
        true
    }

    fn read_directory(
        &mut self,
        more: bool,
        debounce: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let services = self.services.clone();
        let query = self.chats.search.read(cx).value().to_string();
        let wanted = self
            .chats
            .page
            .as_ref()
            .map_or(30, |p| p.channels.len().max(30))
            + if more { 30 } else { 0 };
        let revision = self.chats.read_revision.wrapping_add(1);
        self.chats.read_revision = revision;
        self.chats.error = None;
        self.chats.read = Some(cx.spawn_in(w, async move |view, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
            let mut channels = Vec::new();
            let mut skip = 0;
            let result = loop {
                match services
                    .workspace_chats(
                        skip,
                        (wanted - channels.len()).min(100) as i32,
                        query.clone(),
                    )
                    .await
                {
                    Err(err) => break Err(err),
                    Ok(mut page) => {
                        channels.append(&mut page.channels);
                        if !page.has_more || channels.len() >= wanted {
                            page.channels = channels;
                            break Ok(page);
                        }
                        let Some(next) = page.next_skip.filter(|n| *n > skip) else {
                            break Err(EditError::Transport);
                        };
                        skip = next;
                    }
                }
            };
            _ = view.update(cx, |v, cx| {
                if v.chats.read_revision != revision {
                    return;
                }
                v.chats.read = None;
                match result {
                    Ok(page) => v.chats.page = Some(page),
                    Err(err) => v.chats.error = Some(home::reason(&err)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn read_chat(&mut self, older: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.chats.id else { return };
        if self.chats.read.is_some() {
            return;
        }
        let generation = self.generation;
        let revision = self.chats.read_revision.wrapping_add(1);
        self.chats.read_revision = revision;
        let previous = self.chats.detail.as_ref();
        let oldest = previous
            .and_then(|d| d.messages.first())
            .map(|m| m.sequence);
        let mut before = if older {
            previous.and_then(|d| d.next_before_sequence)
        } else {
            None
        };
        let services = self.services.clone();
        self.chats.error = None;
        self.chats.refresh = None;
        self.chats.read = Some(cx.spawn_in(w, async move |view, cx| {
            let mut rows = Vec::new();
            let result = loop {
                match services.workspace_chat(id, before, 50).await {
                    Err(e) => break Err(e),
                    Ok(mut d) => {
                        if d.channel.workspace_id != id
                            || d.messages.iter().any(|m| m.workspace_id != id)
                        {
                            break Err(EditError::Transport);
                        }
                        let next = d.next_before_sequence;
                        let done = older
                            || !d.has_more
                            || d.messages.is_empty()
                            || !next.zip(oldest).is_some_and(|(a, b)| a > b);
                        rows.append(&mut d.messages);
                        if done {
                            break Ok(d);
                        }
                        if before.is_some() && next >= before {
                            break Err(EditError::Transport);
                        }
                        before = next;
                    }
                }
            };
            _ = view.update_in(cx, |v, w, cx| {
                let s = &mut v.chats;
                if s.read_revision != revision {
                    return;
                }
                s.read = None;
                if v.generation != generation || !matches!(v.page, Page::Chats) {
                    return;
                }
                match result {
                    Ok(mut d) => {
                        if let Some(old) = s.detail.take() {
                            d.messages = old.messages;
                        }
                        merge(&mut d.messages, rows);
                        let can_send = d.channel.can_send;
                        let draft = s.drafts.get_mut(&id).unwrap();
                        if let Some((client, _)) = &draft.pending
                            && d.messages.iter().any(|m| {
                                m.id == *client && draft.actor.as_ref() == Some(&m.author_id)
                            })
                        {
                            draft.accept(w, cx);
                            drop(draft.persist(&v.session, id, cx));
                        }
                        let scroll = s.scroll.clone();
                        let height = scroll.max_offset().y;
                        let offset = scroll.offset();
                        if older || height + offset.y < px(80.) {
                            w.on_next_frame(move |w, _| {
                                w.refresh();
                                let y = if older {
                                    offset.y + height - scroll.max_offset().y
                                } else {
                                    -scroll.max_offset().y
                                };
                                scroll.set_offset(gpui_kit::point(px(0.), y));
                            });
                        }
                        s.detail = Some(d);
                        let draft = s.drafts.get_mut(&id).unwrap();
                        draft.input.update(cx, |input, cx| {
                            input.set_placeholder(
                                if can_send {
                                    "Message this workspace"
                                } else {
                                    "This conversation is read-only"
                                },
                                w,
                                cx,
                            )
                        });
                    }
                    Err(
                        EditError::Missing
                        | EditError::PermissionDenied
                        | EditError::SessionRejected,
                    ) => {
                        s.detail = None;
                        s.error = Some("This workspace chat is unavailable.");
                    }
                    Err(e) => s.error = Some(home::reason(&e)),
                }
                if s.id == Some(id) {
                    s.refresh = Some(cx.spawn_in(w, async move |view, cx| {
                        cx.background_executor().timer(Duration::from_secs(3)).await;
                        _ = view.update_in(cx, |v, w, cx| {
                            if v.generation == generation
                                && matches!(v.page, Page::Chats)
                                && v.chats.id == Some(id)
                            {
                                v.read_chat(false, w, cx);
                            }
                        });
                    }));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn write_chat(&mut self, delete: Option<Uuid>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = &self.chats.detail else {
            return;
        };
        let id = detail.channel.workspace_id;
        let draft = self.chats.drafts.get_mut(&id).unwrap();
        if draft.writing.is_some() {
            return;
        }
        let (key, future) = if let Some(key) = delete {
            if !detail.messages.iter().any(|m| m.id == key && m.can_delete) {
                return;
            }
            self.chats.confirm = None;
            (key, self.services.delete_workspace_chat_message(id, key))
        } else {
            if !detail.channel.can_send || draft.loading || draft.recovery {
                return;
            }
            let text = draft.input.read(cx).value().to_string();
            if draft.pending.is_none()
                && (text.trim().is_empty() || text.encode_utf16().count() > 10000)
            {
                return;
            }
            let (key, body) = draft
                .pending
                .get_or_insert_with(|| (Uuid::new_v4(), text))
                .clone();
            (
                key,
                self.services.send_workspace_chat_message(id, key, body),
            )
        };
        draft.error = None;
        draft.writing = Some(key);
        let pending_save = if delete.is_none() {
            draft.persist(&self.session, id, cx)
        } else {
            None
        };
        cx.spawn_in(w, async move |view, cx| {
            if delete.is_none() && !match pending_save {Some(save)=>save.await.is_ok(),None=>false} {
                _=view.update(cx,|v,cx|{
                    let draft=v.chats.drafts.get_mut(&id).unwrap();
                    draft.writing=None;
                    draft.error=Some("The draft could not be retained. Keep this page open and free storage before sending.");
                    cx.notify();
                });
                return;
            }
            let result = future.await;
            _ = view.update_in(cx, |v, w, cx| {
                let s = &mut v.chats;
                let draft = s.drafts.get_mut(&id).unwrap();
                draft.writing = None;
                match result {
                    Ok(message) if message.workspace_id == id && message.id == key &&
                        (delete.is_some() || draft.actor.as_ref()==Some(&message.author_id)) => {
                        if delete.is_none() {
                            draft.accept(w, cx);
                            drop(draft.persist(&v.session, id, cx));
                        }
                        if s.id == Some(id)
                            && let Some(detail) = &mut s.detail
                        {
                            merge(&mut detail.messages, [message]);
                            if delete.is_none() {
                                let scroll = s.scroll.clone();
                                w.on_next_frame(move |w, _| {
                                    w.refresh();
                                    scroll
                                        .set_offset(gpui_kit::point(px(0.), -scroll.max_offset().y))
                                });
                            }
                        }
                    }
                    Err(e) if delete.is_some() || draft.pending.is_some() => {
                        if delete.is_none() && matches!(e,EditError::InvalidDraft | EditError::Conflict | EditError::Missing | EditError::PermissionDenied) {
                            draft.pending=None;
                            drop(draft.persist(&v.session,id,cx));
                        }
                        draft.error = Some(home::reason(&e))
                    }
                    Ok(_) => {
                        draft.error =
                            Some("This reply belongs to another workspace. Reload the chat.")
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl Draft {
    // Compare and swap in edit order, so an older write cannot replace a
    // pending send or the text typed while that send is in flight.
    fn persist(
        &mut self,
        session: &Session,
        id: Uuid,
        cx: &mut Context<Workspace>,
    ) -> Option<DraftSave> {
        if self.loading || self.recovery {
            return None;
        }
        let key = self.key.clone()?;
        let text = self.input.read(cx).value().to_string();
        if text.encode_utf16().count() > 10000 {
            return None;
        }
        let wanted = if text.is_empty() && self.pending.is_none() {
            None
        } else {
            Some(
                serde_json::to_string(&SavedDraft {
                    text,
                    pending: self.pending.clone(),
                })
                .ok()?,
            )
        };
        if wanted == self.saved {
            return self.previous.clone();
        }
        let expected = std::mem::replace(&mut self.saved, wanted.clone());
        self.save_revision += 1;
        let revision = self.save_revision;
        let previous = self.previous.take();
        let session = session.clone();
        let save = async move {
            if let Some(prior) = previous {
                prior.await?;
            }
            if session
                .update_label_draft(key, expected.clone(), wanted)
                .await
                == Ok(true)
            {
                Ok(())
            } else {
                Err(expected)
            }
        }
        .boxed_local()
        .shared();
        self.previous = Some(save.clone());
        let active = save.clone();
        cx.spawn(async move |owner, cx| {
            if let Err(original) = active.await {
                _ = owner.update(cx, |v, cx| {
                    let draft = v.chats.drafts.get_mut(&id).unwrap();
                    if draft.save_revision == revision {
                        draft.saved = original;
                        draft.previous = None;
                        draft.storage_error = true;
                    }
                    cx.notify();
                });
            } else {
                _ = owner.update(cx, |v, cx| {
                    let draft = v.chats.drafts.get_mut(&id).unwrap();
                    if draft.save_revision == revision && draft.storage_error {
                        draft.storage_error = false;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        Some(save)
    }
    fn accept(&mut self, w: &mut Window, cx: &mut Context<Workspace>) {
        if let Some((_, body)) = self.pending.take()
            && self.input.read(cx).value().to_string() == body
        {
            self.input.update(cx, |s, cx| s.set_value("", w, cx));
        }
        self.error = None;
    }
}

impl Workspace {
    pub(super) fn render_chats(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.chats;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let loading = s.read.is_some();
        let touch = self.presentation.is_touch();
        let mut panel = div()
            .id("workspace-chats")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when(touch, |p| p.p_3().gap_3());
        let title = |text: String| {
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_lg()
                .when(!touch, |t| t.text_size(px(22.)))
                .truncate()
                .child(text)
        };
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .justify_between()
            .border_b_1()
            .border_color(border)
            .when(touch, |h| h.pb_2())
            .when(!touch, |h| {
                h.flex_shrink_0().gap_3().px(px(24.)).py(px(20.))
            });
        let mut list = div()
            .id("chat-log")
            .track_scroll(&s.scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .when(!touch, |l| l.px(px(24.)).py(px(16.)));
        if let Some(error) = s.error {
            panel = panel.child(
                div().flex().items_center().gap_2().child(error).child(
                    Button::new("chat-retry")
                        .label(if s.directory() {
                            "Retry loading chats"
                        } else {
                            "Retry loading chat"
                        })
                        .disabled(loading)
                        .on_click(cx.listener(|v, _, w, cx| {
                            if v.chats.directory() {
                                v.read_directory(false, false, w, cx)
                            } else {
                                v.read_chat(false, w, cx)
                            }
                        })),
                ),
            );
        }
        let Some(id) = s.id else {
            let search = Input::new(&s.search).aria_label("Search workspace chats");
            let refresh = Button::new("chat-refresh")
                .label("Refresh")
                .disabled(loading)
                .on_click(cx.listener(|v, _, w, cx| v.read_directory(false, false, w, cx)));
            panel = if touch {
                panel
                    .child(
                        header
                            .child(
                                div()
                                    .text_size(px(30.))
                                    .font_weight(FontWeight::BOLD)
                                    .child("Chats"),
                            )
                            .child(refresh),
                    )
                    .child(search)
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .font_weight(FontWeight::BOLD)
                            .child("Workspace chats"),
                    )
            } else {
                list = list
                    .child(
                        div()
                            .mt(px(24.))
                            .mb_3()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Workspace group chats"),
                    )
                    .child(div().w_full().max_w(px(560.)).mb_3().child(search));
                panel.child(header.child(title("Chats".into())).child(refresh.ghost()))
            };
            if let Some(page) = &s.page {
                if page.channels.is_empty() {
                    list = list.child(if s.search.read(cx).value().trim().is_empty() {
                        if touch {
                            "No workspace chats yet."
                        } else {
                            "No active workspaces."
                        }
                    } else {
                        if touch {
                            "No chats found."
                        } else {
                            "No matching workspaces."
                        }
                    });
                }
                for (index, channel) in page.channels.iter().enumerate() {
                    let id = channel.workspace_id;
                    let caption = channel
                        .latest_message_text
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            if touch {
                                "Workspace chat"
                            } else {
                                "Start a conversation"
                            }
                            .to_owned()
                        });
                    list = list.child(
                        div()
                            .id(("chat-channel", index))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_3()
                            .when(!touch, |r| {
                                r.max_w(px(720.)).py(px(16.)).gap(px(14.)).rounded_md()
                            })
                            .border_b_1()
                            .border_color(border)
                            .hover(|d| d.bg(cx.theme().secondary))
                            .child(
                                div()
                                    .when(!touch, |icon| {
                                        icon.flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .justify_center()
                                            .size(px(40.))
                                            .rounded(px(10.))
                                            .bg(cx.theme().secondary)
                                            .text_color(muted)
                                    })
                                    .child("#"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(channel.name.clone()),
                                    )
                                    .child(
                                        div().truncate().text_sm().text_color(muted).child(caption),
                                    ),
                            )
                            .child("›")
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.open_workspace_chats(Some(id), w, cx)
                            })),
                    );
                }
                if page.has_more {
                    list = list.child(
                        Button::new("chat-more")
                            .label(if loading {
                                "Loading…"
                            } else {
                                if touch {
                                    "Load more chats"
                                } else {
                                    "Load more workspaces"
                                }
                            })
                            .disabled(loading)
                            .on_click(
                                cx.listener(|v, _, w, cx| v.read_directory(true, false, w, cx)),
                            ),
                    );
                }
            } else if loading {
                list = list.child("Loading chats…");
            }
            return panel.child(list);
        };
        let name = s
            .detail
            .as_ref()
            .map_or_else(|| "Workspace chat".into(), |d| d.channel.name.clone());
        header = header
            .child(
                Button::new("chat-back")
                    .ghost()
                    .label("‹")
                    .accessibility_label("Back to Chats")
                    .on_click(cx.listener(|v, _, w, cx| v.open_workspace_chats(None, w, cx))),
            )
            .child(
                div().flex_1().min_w_0().child(title(name)).child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("Shared workspace conversation"),
                ),
            )
            .child(
                Button::new("chat-share")
                    .ghost()
                    .label("Copy link")
                    .accessibility_label("Copy workspace chat link")
                    .disabled(s.detail.is_none())
                    .on_click(cx.listener(move |v, _, w, cx| {
                        if let Some(detail) = &v.chats.detail {
                            crate::item::ShareLink::workspace_chat(
                                v.session.clone(),
                                id,
                                detail.channel.name.clone(),
                                w,
                                cx,
                            );
                        }
                    })),
            );
        panel = panel.child(header);
        let Some(d) = &s.detail else {
            return panel.when(loading, |p| p.child("Loading conversation…"));
        };
        let draft = &s.drafts[&id];
        if d.has_more {
            list = list.child(
                Button::new("chat-older")
                    .label("Load older messages")
                    .disabled(loading)
                    .on_click(cx.listener(|v, _, w, cx| v.read_chat(true, w, cx))),
            );
        }
        if d.messages.is_empty() {
            list = list.child("No messages yet. Start the conversation.");
        }
        for m in &d.messages {
            let key = m.id;
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(m.author_name.clone()),
                )
                .child(div().text_xs().text_color(muted).child(
                    timestamp(&self.session, &m.created_at).unwrap_or_else(|| m.created_at.clone()),
                ));
            if m.can_delete {
                row = row.child(
                    Button::new(("chat-delete", m.sequence as usize))
                        .ghost()
                        .small()
                        .label(if draft.writing == Some(key) {
                            "Deleting…"
                        } else {
                            "Delete"
                        })
                        .accessibility_label(format!("Delete message from {}", m.author_name))
                        .disabled(draft.writing.is_some())
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.chats.confirm = Some(key);
                            cx.notify();
                        })),
                );
            }
            list = list.child(
                div()
                    .py_3()
                    .when(touch, |r| r.border_b_1().border_color(border))
                    .when(!touch, |r| {
                        r.max_w(px(900.))
                            .mx_auto()
                            .mb_4()
                            .px_4()
                            .rounded_lg()
                            .bg(cx.theme().secondary)
                    })
                    .child(row)
                    .child(if m.deleted_at.is_some() {
                        "Message deleted".to_owned()
                    } else {
                        m.text.clone()
                    })
                    .when(s.confirm == Some(key), |r| {
                        r.child("Delete this shared message?").child(
                            div()
                                .flex()
                                .gap_2()
                                .child(Button::new("chat-confirm").label("Delete").on_click(
                                    cx.listener(move |v, _, w, cx| v.write_chat(Some(key), w, cx)),
                                ))
                                .child(Button::new("chat-cancel").label("Cancel").on_click(
                                    cx.listener(|v, _, _, cx| {
                                        v.chats.confirm = None;
                                        cx.notify();
                                    }),
                                )),
                        )
                    }),
            );
        }
        panel = panel.child(list).children(draft.error);
        let read_only = !d.channel.can_send;
        if draft.loading {
            return panel.child("Restoring draft…");
        }
        if draft.storage_error {
            panel = panel.child("This draft could not be saved on this device.");
            if draft.key.is_none() {
                return panel.child(Button::new("retry-chat-storage").label("Retry").on_click(
                    cx.listener(move |v, _, w, cx| {
                        let draft = v.chats.drafts.get_mut(&id).unwrap();
                        draft.storage_error = false;
                        draft.loading = true;
                        draft.recovery = false;
                        v.restore_chat_draft(id, w, cx);
                        cx.notify();
                    }),
                ));
            }
        }
        if draft.recovery {
            return panel.child("The previous send could not be recovered. Check the conversation before starting a new send.")
            .child(Button::new("chat-checked").label("I checked the conversation").on_click(cx.listener(move|v,_,_,cx|{
                let draft=v.chats.drafts.get_mut(&id).unwrap();
                draft.recovery=false;
                drop(draft.persist(&v.session,id,cx));
                cx.notify();
            })));
        }
        let value = draft.input.read(cx).value();
        let long = value.encode_utf16().count() > 10000;
        let pending = draft.pending.is_some();
        let sending = pending && draft.writing.is_some();
        let composer = div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .when(!touch, |c| c.max_w(px(900.)).mx_auto())
            .child(
                div()
                    .capture_key_down(cx.listener(|v, e: &gpui_kit::KeyDownEvent, w, cx| {
                        if e.keystroke.key == "enter"
                            && !e.keystroke.modifiers.shift
                            && let Some(id) = v.chats.id
                            && !v.chats.drafts[&id]
                                .input
                                .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
                        {
                            w.prevent_default();
                            cx.stop_propagation();
                            v.write_chat(None, w, cx);
                        }
                    }))
                    .child(
                        Textarea::new(&draft.input)
                            .aria_label("Message workspace")
                            .disabled(read_only)
                            .w_full(),
                    ),
            )
            .when(long, |p| {
                p.child("Messages are limited to 10,000 characters.")
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .when(pending && !sending, |p| {
                        p.child("Previous send not yet confirmed.")
                    })
                    .child(
                        Button::new("chat-send")
                            .primary()
                            .label(if sending {
                                "Sending…"
                            } else if pending {
                                "Retry same send"
                            } else {
                                "Send message"
                            })
                            .disabled(
                                read_only
                                    || draft.writing.is_some()
                                    || !pending && (long || value.trim().is_empty()),
                            )
                            .on_click(cx.listener(|v, _, w, cx| v.write_chat(None, w, cx))),
                    ),
            );
        panel.child(
            div()
                .flex_shrink_0()
                .when(!touch, |footer| {
                    footer
                        .border_t_1()
                        .border_color(border)
                        .px(px(24.))
                        .pt_3()
                        .pb_4()
                })
                .child(composer),
        )
    }
}
