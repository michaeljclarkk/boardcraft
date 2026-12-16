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
        self.reaction_people = None;
        self.reaction_hover = None;
        self.reaction_picker = (self.reaction_picker != Some(id)).then_some(id);
        self.reaction_category = None;
        let focus_search = self.desktop && self.reaction_picker.is_some();
        self.reaction_search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            if focus_search {
                input.focus(window, cx);
            }
        });
        cx.notify();
    }

    fn show_reaction_people(&mut self, choice: (Uuid, String), over: bool, cx: &mut Context<Self>) {
        if over {
            self.reaction_people_leave = None;
            self.reaction_hover = None;
            if self.reaction_people.as_ref() != Some(&choice) {
                self.reaction_people = Some(choice);
                cx.notify();
            }
        } else if self.reaction_people.as_ref() == Some(&choice) {
            self.reaction_people_leave = Some(cx.spawn(async move |owner, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(180))
                    .await;
                _ = owner.update(cx, |view, cx| {
                    if view.reaction_people.as_ref() == Some(&choice) {
                        view.reaction_people = None;
                        cx.notify();
                    }
                });
            }));
        }
    }

    pub(super) fn reaction_chips(
        &self,
        post: &ConversationPost,
        window: &mut Window,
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
            let choice = (id, kind.clone());
            let visible = self.reaction_people.as_ref() == Some(&choice);
            let owner = cx.weak_entity();
            let focus_choice = choice.clone();
            let blur_owner = owner.clone();
            let state = window.use_keyed_state(
                SharedString::from(format!("vote-focus-{id}-{kind}")),
                cx,
                |window, cx| {
                    let focus = cx.focus_handle().tab_stop(true);
                    let on_focus = window.on_focus_in(&focus, cx, move |window, cx| {
                        if window.last_input_was_keyboard() {
                            _ = owner.update(cx, |view, cx| {
                                view.show_reaction_people(focus_choice.clone(), true, cx)
                            });
                        }
                    });
                    let blur_choice = choice.clone();
                    let on_blur = window.on_focus_out(&focus, cx, move |_, window, cx| {
                        if window.last_input_was_keyboard() {
                            _ = blur_owner.update(cx, |view, cx| {
                                view.show_reaction_people(blur_choice.clone(), false, cx)
                            });
                        }
                    });
                    (focus, on_focus, on_blur)
                },
            );
            let focus = state.read(cx).0.clone();
            let mut chip = div()
                .relative()
                .id(SharedString::from(format!("reaction-anchor-{id}-{kind}")))
                .on_hover(cx.listener(move |view, over: &bool, window, cx| {
                    if !window.last_input_was_touch() && !window.last_input_was_keyboard() {
                        view.show_reaction_people(choice.clone(), *over, cx);
                    }
                }));
            if visible {
                chip = chip.child(
                    gpui_kit::deferred(
                        gpui_kit::anchored()
                            .anchor(gpui_kit::Anchor::BottomLeft)
                            .child(self.reaction_people_list(post, &kind, cx)),
                    )
                    .with_priority(15),
                );
            }
            row = row.child(
                chip.child(
                    Button::new(SharedString::from(format!("vote-{id}-{kind}")))
                        .track_focus(&focus)
                        .small()
                        .label(format!("{emoji} {}", r.count))
                        .disabled(can_react && self.writing)
                        .selected(selected)
                        .accessibility_label(format!(
                            "{} {} reactions",
                            r.count,
                            REACTIONS
                                .iter()
                                .find(|e| e.0 == kind)
                                .map_or(kind.as_str(), |e| e.1)
                        ))
                        .on_click(cx.listener(move |view, _, w, cx| {
                            if can_react {
                                view.change(
                                    id,
                                    PostAction::React,
                                    !selected,
                                    Some(kind.clone()),
                                    w,
                                    cx,
                                )
                            } else {
                                let choice = (id, kind.clone());
                                view.readers = None;
                                view.reaction_picker = None;
                                view.show_reaction_people(choice, true, cx);
                            }
                        })),
                ),
            );
        }
        row.into_any_element()
    }

    fn reaction_people_list(
        &self,
        post: &ConversationPost,
        kind: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(group) = post.reactions.iter().find(|group| group.kind == kind) else {
            return div().into_any_element();
        };
        let label = REACTIONS.iter().find(|e| e.0 == kind).map_or(kind, |e| e.1);
        let prefix = if post.historical { "Imported " } else { "" };
        let choice = (post.id, kind.to_owned());
        div()
            .id("reaction-people")
            .w(px(238.))
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .occlude()
            .on_hover(cx.listener(move |view, over: &bool, window, cx| {
                if !window.last_input_was_touch() {
                    view.show_reaction_people(choice.clone(), *over, cx);
                }
            }))
            .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                view.reaction_people = None;
                cx.notify();
            }))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(cx.theme().popover)
            .rounded_lg()
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!("{prefix}{label} reactions"))
                    .child(
                        Button::new("close-reaction-people")
                            .ghost()
                            .small()
                            .label("×")
                            .tooltip("Close")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.reaction_people = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("reaction-people-scroll")
                    .max_h(px(205.))
                    .overflow_y_scroll()
                    .children(group.people.iter().map(|name| {
                        div()
                            .p_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                gpui_kit::base::Avatar::new()
                                    .size(px(24.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(cx.theme().muted)
                                    .text_xs()
                                    .fallback(
                                        gpui_kit::base::AvatarFallback::new()
                                            .size_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(crate::home::initials(name)),
                                    ),
                            )
                            .child(name.clone())
                    })),
            )
            .into_any_element()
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
                        cx.notify();
                    })),
            );
        }
        let mut choices = Vec::new();
        for &(kind, label, emoji, category) in REACTIONS {
            if self.reaction_category.is_some_and(|c| c != category)
                || !(query.is_empty() || format!("{label} {kind}").to_lowercase().contains(&query))
            {
                continue;
            }
            let selected = post.reactions.iter().any(|r| r.kind == kind && r.selected);
            choices.push((kind, label, emoji, selected));
        }
        // Laying out every emoji button and tooltip at once blocks Android
        // input. Keep the entire filtered catalog scrollable in row order.
        let columns = if self.desktop { 14 } else { 7 };
        let rows = choices.len().div_ceil(columns);
        let owner = cx.weak_entity();
        let writing = self.writing;
        let grid = gpui_kit::uniform_list(
            SharedString::from(format!(
                "reaction-grid-{id}-{:?}-{query}",
                self.reaction_category
            )),
            rows,
            move |range, _, _| {
                range
                    .map(|index| {
                        let start = index * columns;
                        div()
                            .flex()
                            .items_center()
                            .h(px(32.))
                            .children(
                                choices[start..(start + columns).min(choices.len())]
                                    .iter()
                                    .map(|&(kind, label, emoji, selected)| {
                                        let owner = owner.clone();
                                        Button::new(SharedString::from(format!("choose-{kind}")))
                                            .ghost()
                                            .small()
                                            .w(gpui_kit::relative(1. / columns as f32))
                                            .px_0()
                                            .label(emoji)
                                            .tooltip(label)
                                            .selected(selected)
                                            .disabled(writing)
                                            .on_click(move |_, w, cx| {
                                                _ = owner.update(cx, |view, cx| {
                                                    view.change(
                                                        id,
                                                        PostAction::React,
                                                        !selected,
                                                        Some(kind.into()),
                                                        w,
                                                        cx,
                                                    )
                                                });
                                            })
                                    }),
                            )
                            .into_any_element()
                    })
                    .collect()
            },
        )
        .w_full()
        .h(px((rows * 32).min(182) as f32))
        .flex_shrink_0();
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
            .when(rows > 0, |panel| panel.child(grid))
            .when(rows == 0, |panel| panel.child("No matching reactions"))
            .into_any_element()
    }
}
