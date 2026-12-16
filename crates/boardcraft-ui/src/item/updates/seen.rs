use super::*;
use boardcraft_mobile_edit_client::{PostSeenPage, PostSeenRequest};

#[derive(Default)]
pub(super) struct Receipt {
    page: Option<PostSeenPage>,
    started: Option<i64>,
    pending: bool,
    recorded: bool,
    failed: bool,
    request: Option<Task<()>>,
}

impl Updates {
    fn load_readers(
        &mut self,
        id: Uuid,
        more: bool,
        mark: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.seen.entry(id).or_default();
        if state.pending {
            return;
        }
        let offset = if more {
            state.page.as_ref().map_or(0, |p| p.readers.len() as i32)
        } else {
            0
        };
        state.pending = true;
        state.failed = false;
        let future = self.session.post_seen(PostSeenRequest {
            board_id: self.board,
            item_id: self.item,
            post_id: id,
            offset,
            mark,
        });
        state.request = Some(cx.spawn_in(w, async move |owner, cx| {
            let result = future.await;
            _ = owner.update(cx, |view, cx| {
                let Some(state) = view.seen.get_mut(&id) else {
                    return;
                };
                state.pending = false;
                match result {
                    Ok(mut page) => {
                        if more && let Some(old) = state.page.take() {
                            let mut rows = old.readers;
                            rows.append(&mut page.readers);
                            page.readers = rows;
                        }
                        state.page = Some(page);
                        state.recorded |= mark;
                    }
                    Err(_) => state.failed = true,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    // Recheck the clipped footer on the delayed frame. A timer alone cannot
    // prove that a card is still on screen after scrolling or switching tabs.
    fn observe_reader(&mut self, id: Uuid, visible: bool, w: &mut Window, cx: &mut Context<Self>) {
        let state = self.seen.entry(id).or_default();
        if !visible {
            state.started = None;
            return;
        }
        if state.recorded || state.pending || state.failed {
            return;
        }
        let now = crate::inbox::now_millis();
        if let Some(started) = state.started {
            if now - started >= 700 {
                self.load_readers(id, false, true, w, cx);
            }
            return;
        }
        state.started = Some(now);
        cx.spawn_in(w, async move |owner, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(710))
                .await;
            _ = owner.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn seen_trigger(&self, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let state = self.seen.get(&id);
        let started = state.and_then(|s| s.started);
        let label = state.and_then(|r| r.page.as_ref()).map_or_else(
            || "Seen by".to_owned(),
            |page| format!("Seen by {}", page.count),
        );
        div()
            .relative()
            .child(
                Button::new(SharedString::from(format!("seen-{id}")))
                    .ghost()
                    .small()
                    .label(label)
                    .tooltip("People who saw this update")
                    .on_click(cx.listener(move |view, _, w, cx| {
                        view.reaction_picker = None;
                        view.reaction_people = None;
                        view.readers = (view.readers != Some(id)).then_some(id);
                        if view.readers.is_some() {
                            view.load_readers(id, false, false, w, cx)
                        }
                        cx.notify();
                    })),
            )
            .when(
                !state.is_some_and(|s| s.recorded || s.pending || s.failed),
                |el| {
                    el.child(
                        canvas(
                            move |bounds, w, _| {
                                let clip = bounds.intersect(&w.content_mask().bounds);
                                let visible = w.is_window_active()
                                    && clip.size.width > px(0.)
                                    && clip.size.height > px(0.);
                                if (!visible && started.is_none())
                                    || (visible
                                        && started.is_some_and(|at| {
                                            crate::inbox::now_millis() - at < 700
                                        }))
                                {
                                    return;
                                }
                                w.on_next_frame(move |w, cx| {
                                    _ = owner.update(cx, |view, cx| {
                                        view.observe_reader(
                                            id,
                                            visible && w.is_window_active(),
                                            w,
                                            cx,
                                        )
                                    });
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                },
            )
            .into_any_element()
    }

    pub(super) fn reader_list(&self, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let state = self.seen.get(&id);
        let mut list = div()
            .id("post-readers")
            .flex()
            .flex_col()
            .max_h(px(205.))
            .overflow_y_scroll()
            .p_2()
            .gap_1()
            .text_sm();
        if let Some(page) = state.and_then(|s| s.page.as_ref()) {
            if page.count == 0 {
                list = list.child("No Boardcraft readers yet.")
            }
            for reader in &page.readers {
                list = list.child(
                    div()
                        .flex()
                        .justify_between()
                        .child(reader.display_name.clone())
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(crate::inbox::relative_time(
                                    Some(&reader.seen_at),
                                    crate::inbox::now_millis() / 1000,
                                )),
                        ),
                );
            }
        }
        if let Some(s) = state {
            if s.pending {
                list = list.child("Loading…")
            } else if s.failed {
                list = list.child("Could not load readers.").child(
                    Button::new("retry-seen")
                        .label("Retry")
                        .on_click(cx.listener(move |view, _, w, cx| {
                            view.load_readers(id, false, false, w, cx)
                        })),
                );
            } else if s.page.as_ref().is_some_and(|page| page.has_more) {
                list = list.child(
                    Button::new("more-readers")
                        .label("Load more readers")
                        .on_click(cx.listener(move |view, _, w, cx| {
                            view.load_readers(id, true, false, w, cx)
                        })),
                );
            }
        }
        list.into_any_element()
    }
}
