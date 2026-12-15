use super::*;
use boardcraft_mobile_edit_client::REACTIONS;

impl Updates {
    pub(super) fn hover_reactions(&mut self, id: Uuid, over: bool, cx: &mut Context<Self>) {
        if over && self.reaction_picker.is_none() {
            self.reaction_leave = None;
            self.reaction_hover = Some(id);
            cx.notify();
        } else if !over && self.reaction_hover == Some(id) {
            self.reaction_leave = Some(cx.spawn(async move |owner, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                _ = owner.update(cx, |view, cx| {
                    if view.reaction_hover == Some(id) {
                        view.reaction_hover = None;
                        cx.notify();
                    }
                });
            }));
        }
    }
    pub(super) fn quick_reactions(
        &self,
        post: &ConversationPost,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = post.id;
        let mut row = div()
            .id("quick-reactions")
            .absolute()
            .bottom_full()
            .left_0()
            .flex()
            .items_center()
            .w(px(284.))
            .p_1()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .bg(cx.theme().background)
            .occlude()
            .on_hover(cx.listener(move |view, over, _, cx| view.hover_reactions(id, *over, cx)));
        for &(kind, label, emoji, _) in REACTIONS.iter().take(6) {
            let active = post.reactions.iter().any(|r| r.kind == kind && r.selected);
            row = row.child(
                Button::new(SharedString::from(format!("quick-{kind}")))
                    .ghost()
                    .w(px(39.))
                    .label(emoji)
                    .tooltip(label)
                    .selected(active)
                    .on_click(cx.listener(move |view, _, w, cx| {
                        view.change(id, PostAction::React, !active, Some(kind.into()), w, cx)
                    })),
            );
        }
        gpui_kit::deferred(
            row.child(
                Button::new("more-reaction-options")
                    .ghost()
                    .w(px(38.))
                    .icon(gpui_kit::assets::IconName::Ellipsis)
                    .tooltip("More reactions")
                    .on_click(cx.listener(move |view, _, w, cx| view.toggle_reactions(id, w, cx))),
            ),
        )
        .with_priority(15)
        .into_any_element()
    }

    pub(super) fn toggle_reactions(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.readers = None;
        self.reaction_hover = None;
        self.reaction_picker = (self.reaction_picker != Some(id)).then_some(id);
        self.reaction_category = None;
        self.reaction_limit = 60;
        self.reaction_search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            if self.reaction_picker.is_some() {
                input.focus(window, cx);
            }
        });
        cx.notify();
    }

    pub(super) fn reaction_chips(
        &self,
        post: &ConversationPost,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = post.id;
        let can_react = !post.historical && self.can_write();
        let mut groups = post.reactions.iter().collect::<Vec<_>>();
        groups.sort_by_key(|r| {
            REACTIONS
                .iter()
                .position(|e| e.0 == r.kind)
                .unwrap_or(usize::MAX)
        });
        let mut row = div().flex().flex_wrap().gap_1();
        for r in groups {
            let kind = r.kind.clone();
            let emoji = REACTIONS
                .iter()
                .find(|e| e.0 == kind)
                .map_or(kind.as_str(), |e| e.2);
            let selected = r.selected;
            row = row.child(
                Button::new(SharedString::from(format!("vote-{id}-{kind}")))
                    .small()
                    .label(format!("{emoji} {}", r.count))
                    .selected(selected)
                    .tooltip(r.people.join(", "))
                    .on_click(cx.listener(move |view, _, w, cx| {
                        if can_react {
                            view.change(id, PostAction::React, !selected, Some(kind.clone()), w, cx)
                        }
                    })),
            );
        }
        row.into_any_element()
    }

    pub(super) fn reaction_choices(
        &self,
        post: &ConversationPost,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = post.id;
        let query = self.reaction_search.read(cx).value().trim().to_lowercase();
        let mut categories = vec!["All categories"];
        for &(_, _, _, category) in REACTIONS {
            if !categories.contains(&category) {
                categories.push(category);
            }
        }
        let mut filters = div().flex().flex_wrap().gap_1();
        for (index, name) in categories.into_iter().enumerate() {
            let category = (index != 0).then_some(name);
            filters = filters.child(
                Button::new(("reaction-category", index))
                    .ghost()
                    .small()
                    .label(name)
                    .selected(category == self.reaction_category)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.reaction_category = category;
                        view.reaction_limit = 60;
                        cx.notify();
                    })),
            );
        }
        let mut grid = div()
            .id("reaction-grid")
            .max_h(px(182.))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap_1();
        let mut count = 0;
        for &(kind, label, emoji, category) in REACTIONS {
            if self.reaction_category.is_some_and(|c| c != category)
                || !(query.is_empty()
                    || kind.contains(&query)
                    || label.to_lowercase().contains(&query))
            {
                continue;
            }
            count += 1;
            if count > self.reaction_limit {
                grid = grid.child(
                    Button::new("more-reactions")
                        .small()
                        .label("More reactions")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.reaction_limit += 60;
                            cx.notify()
                        })),
                );
                break;
            }
            let selected = post.reactions.iter().any(|r| r.kind == kind && r.selected);
            grid = grid.child(
                Button::new(SharedString::from(format!("choose-{kind}")))
                    .ghost()
                    .small()
                    .label(emoji)
                    .tooltip(label)
                    .selected(selected)
                    .on_click(cx.listener(move |view, _, w, cx| {
                        view.change(id, PostAction::React, !selected, Some(kind.into()), w, cx)
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(Input::new(&self.reaction_search).flex_1())
                    .child(
                        Button::new("close-reactions")
                            .ghost()
                            .label("×")
                            .tooltip("Close")
                            .on_click(
                                cx.listener(move |view, _, w, cx| view.toggle_reactions(id, w, cx)),
                            ),
                    ),
            )
            .child(filters)
            .child(grid.when(count == 0, |grid| grid.child("No matching reactions")))
            .into_any_element()
    }
}
