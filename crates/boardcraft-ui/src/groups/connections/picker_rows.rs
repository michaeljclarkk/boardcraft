use super::*;
use gpui_kit::{ListSizingBehavior, Pixels, Size, component::v_virtual_list, px, size};
use std::ops::Range;

const PREFETCH_ROWS: usize = 6;

#[derive(Clone, Copy)]
enum Row {
    LinkedHeading,
    Link(usize),
    LinkGhost(usize),
    LoadingLinks,
    NoLinks,
    AllItems,
    Group(usize),
    Candidate(usize),
    Searching,
    Ghost(usize),
    SearchError,
    Retry,
    LoadMore,
    NoMatches,
    NoTarget,
    Gap(f32),
}

impl Row {
    fn height(self, touch: bool) -> f32 {
        match self {
            Self::LinkedHeading | Self::AllItems => 2.125,
            Self::Group(_) => 2.25,
            Self::Link(_) | Self::LinkGhost(_) => link_height(touch) + 0.25,
            Self::Candidate(_) | Self::Ghost(_) => candidate_height(touch) + 0.125,
            Self::Retry | Self::LoadMore | Self::NoTarget => 2.75,
            Self::Gap(height) => height,
            _ => 1.625,
        }
    }
}

fn candidate_height(touch: bool) -> f32 {
    if touch { 2.75 } else { 2.25 }
}

fn link_height(touch: bool) -> f32 {
    if touch { 2.75 } else { 2. }
}

pub(super) struct PickerRows {
    rows: Vec<Row>,
    sizes: Rc<Vec<Size<Pixels>>>,
    height: Pixels,
    rem: Pixels,
    touch: bool,
    candidate_end: usize,
}

impl PickerRows {
    fn new(picker: &ConnectionPicker, rem: Pixels) -> Self {
        let mut rows = Vec::new();
        let query = picker.query.to_lowercase();
        let known_links = picker.preview.total_count.min(100) as usize;
        let unresolved_links = picker.loading && picker.loaded.is_none() && query.is_empty();
        if picker.connected_only
            || (query.is_empty()
                && (!picker.selected.is_empty() || (unresolved_links && known_links > 0)))
        {
            rows.push(Row::LinkedHeading);
            rows.extend(
                picker
                    .selected
                    .iter()
                    .enumerate()
                    .filter_map(|(index, link)| {
                        link.item_name
                            .to_lowercase()
                            .contains(&query)
                            .then_some(Row::Link(index))
                    }),
            );
            if rows.len() == 1 && picker.loaded.is_some() && !picker.loading {
                rows.push(Row::NoLinks);
            }
            if unresolved_links {
                rows.extend((picker.selected.len()..known_links).map(Row::LinkGhost));
            }
            rows.push(Row::Gap(1.375));
        }
        if picker.loading {
            rows.push(Row::LoadingLinks);
        }
        let mut candidate_end = rows.len();
        if !picker.connected_only {
            rows.push(Row::AllItems);
            let mut group_indices = HashMap::new();
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for (index, choice) in picker.choices.iter().enumerate() {
                let group = *group_indices
                    .entry(choice.group_id.as_str())
                    .or_insert_with(|| {
                        groups.push(Vec::new());
                        groups.len() - 1
                    });
                groups[group].push(index);
            }
            for group in groups {
                rows.push(Row::Group(group[0]));
                rows.extend(group.into_iter().map(Row::Candidate));
                candidate_end = rows.len();
                rows.push(Row::Gap(1.));
            }
            match picker.page {
                CandidatePage::Idle if picker.target.is_none() => rows.push(Row::NoTarget),
                CandidatePage::Loading => {
                    rows.push(Row::Searching);
                    rows.extend((0..3).map(Row::Ghost));
                }
                CandidatePage::Failed => rows.extend([Row::SearchError, Row::Retry]),
                CandidatePage::More => rows.push(Row::LoadMore),
                CandidatePage::Complete if picker.choices.is_empty() => rows.push(Row::NoMatches),
                _ => {}
            }
        }
        let touch = picker.presentation.is_touch();
        let sizes: Vec<_> = rows
            .iter()
            .map(|row| size(px(0.), rem * row.height(touch)))
            .collect();
        Self {
            height: sizes
                .iter()
                .map(|row| row.height)
                .sum::<Pixels>()
                .max(rem * 9.375),
            rows,
            sizes: Rc::new(sizes),
            rem,
            touch,
            candidate_end,
        }
    }
}

impl ConnectionPicker {
    pub(super) fn result_list(&mut self, w: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rem = w.rem_size();
        if self
            .rows
            .as_ref()
            .is_none_or(|rows| rows.rem != rem || rows.touch != self.presentation.is_touch())
        {
            self.rows = Some(PickerRows::new(self, rem));
        }
        let rows = self.rows.as_ref().expect("picker result geometry");
        let list = v_virtual_list(
            cx.entity(),
            "connection-result-list",
            rows.sizes.clone(),
            |picker, visible, w, cx| {
                let Some(rows) = picker
                    .rows
                    .as_ref()
                    .filter(|rows| visible.end <= rows.rows.len())
                else {
                    return Vec::new();
                };
                picker.prefetch(&visible, rows.candidate_end, w, cx);
                rows.rows[visible]
                    .iter()
                    .map(|row| picker.render_row(*row, w, cx))
                    .collect()
            },
        );
        div()
            .id("connection-results")
            .test_support()
            .track_focus(&self.results_focus)
            .relative()
            .w_full()
            .h(rows.height)
            .min_h_0()
            .flex_shrink_1()
            .child(
                list.track_scroll(&self.scroll)
                    .with_sizing_behavior(ListSizingBehavior::Auto)
                    .size_full(),
            )
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(&self.scroll)
                        .id("connection-results-scrollbar")
                        .mode(ScrollbarMode::Always)
                        .viewport_from_layout(),
                ),
            )
    }

    fn prefetch(
        &self,
        visible: &Range<usize>,
        candidate_end: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != CandidatePage::More || visible.end + PREFETCH_ROWS < candidate_end {
            return;
        }
        let generation = self.generation;
        let offset = self.next_offset;
        let owner = cx.weak_entity();
        w.defer(cx, move |w, cx| {
            let _ = owner.update(cx, |picker, cx| {
                if picker.generation == generation
                    && picker.next_offset == offset
                    && picker.page == CandidatePage::More
                {
                    picker.request_page(false, w, cx);
                }
            });
        });
    }

    fn render_row(&self, row: Row, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match row {
            Row::LinkedHeading | Row::AllItems => div()
                .w_full()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(if matches!(row, Row::LinkedHeading) {
                    "Connected items"
                } else {
                    "All items"
                })
                .into_any_element(),
            Row::Link(index) => self.link_row(&self.selected[index], w, cx),
            Row::LinkGhost(index) => div()
                .w_full()
                .pt(rems(0.125))
                .child(ghost_row(
                    ("connection-unresolved-link", index),
                    link_height(self.presentation.is_touch()),
                    cx,
                ))
                .into_any_element(),
            Row::Group(index) => {
                let choice = &self.choices[index];
                div()
                    .id(key(format!("connection-group-{}", choice.group_id)))
                    .test_support()
                    .w_full()
                    .text_size(rems(1.))
                    .text_color(group_color(choice, cx))
                    .truncate()
                    .child(choice.group_name.clone())
                    .into_any_element()
            }
            Row::Candidate(index) => self.candidate_row(&self.choices[index], cx),
            Row::Ghost(index) => ghost_row(
                ("connection-unresolved-row", index),
                candidate_height(self.presentation.is_touch()),
                cx,
            )
            .into_any_element(),
            Row::Retry => Button::new("connection-retry-search")
                .label("Retry search")
                .on_click(cx.listener(|picker, _, w, cx| picker.request_page(false, w, cx)))
                .into_any_element(),
            Row::LoadMore => Button::new("connection-more")
                .label("Load more items")
                .on_click(cx.listener(|picker, _, w, cx| picker.request_page(false, w, cx)))
                .into_any_element(),
            Row::SearchError => div()
                .id("connection-search-error")
                .test_support()
                .role(Role::Alert)
                .text_color(cx.theme().danger)
                .child("Could not search items.")
                .into_any_element(),
            Row::Gap(_) => div().into_any_element(),
            _ => {
                let (id, message) = match row {
                    Row::LoadingLinks => ("connection-loading-links", "Loading linked items…"),
                    Row::NoLinks => (
                        "connection-no-links",
                        "No connected items match your search.",
                    ),
                    Row::Searching => ("connection-searching", "Searching items…"),
                    Row::NoMatches => ("connection-no-matches", "No matching items."),
                    Row::NoTarget => (
                        "connection-no-target",
                        "Choose a board in Boards settings to connect items.",
                    ),
                    _ => unreachable!("each empty or loading state has a label"),
                };
                div()
                    .id(id)
                    .test_support()
                    .role(Role::Status)
                    .child(message)
                    .into_any_element()
            }
        }
    }

    fn link_row(
        &self,
        link: &ConnectionLink,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = link.item_id;
        let opener = w
            .use_keyed_state(
                key(format!("connection-preview-opener-{id}")),
                cx,
                |_, cx| cx.focus_handle().tab_stop(true),
            )
            .read(cx)
            .clone();
        let link = link.clone();
        let name = link.item_name.clone();
        let touch = self.presentation.is_touch();
        div()
            .w_full()
            .pt(rems(0.125))
            .child(
                div()
                    .id(key(format!("connection-linked-{id}")))
                    .test_support()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(rems(0.375))
                    .pl(rems(0.9375))
                    .pr(rems(0.375))
                    .h(rems(link_height(touch)))
                    .bg(cx.theme().muted)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(rems(0.3125))
                            .bg(cx.theme().info),
                    )
                    .child(
                        Button::new(key(format!("connection-preview-open-{id}")))
                            .ghost()
                            .small()
                            .track_focus(&opener)
                            .flex_1()
                            .min_w_0()
                            .justify_start()
                            .px_0()
                            .accessibility_label(format!("Preview {}", name))
                            .disabled(!link.available || self.pending())
                            .when(touch, |button| button.min_h(rems(2.75)))
                            .child(div().w_full().truncate().child(name.clone()))
                            .on_click(cx.listener(move |picker, _, w, cx| {
                                picker.open_preview(link.clone(), opener.clone(), w, cx);
                            })),
                    )
                    .when(self.editable, |row| {
                        row.child(
                            Button::new(key(format!("connection-remove-{id}")))
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .accessibility_label(format!("Remove connection to {}", name))
                                .disabled(self.selection_disabled())
                                .on_click(cx.listener(move |picker, _, w, cx| {
                                    if picker.selection_disabled() {
                                        return;
                                    }
                                    let next = picker
                                        .selected
                                        .iter()
                                        .filter(|link| link.item_id != id)
                                        .cloned()
                                        .collect();
                                    picker.save(next, false, w, cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn candidate_row(&self, choice: &ConnectionItemChoice, cx: &mut Context<Self>) -> AnyElement {
        let checked = self.selected.iter().any(|link| link.item_id == choice.id);
        let disabled = self.selection_disabled() || (!checked && self.selected.len() >= 100);
        let color = group_color(choice, cx);
        let choice = choice.clone();
        let row_height = rems(candidate_height(self.presentation.is_touch()));
        div()
            .id(key(format!("connection-result-{}", choice.id)))
            .test_support()
            .relative()
            .w_full()
            .h(row_height)
            .child(
                Checkbox::new(key(format!("connection-choice-{}", choice.id)))
                    .accessibility_label(choice.name.clone())
                    .checked(checked)
                    .disabled(disabled)
                    .relative()
                    .w_full()
                    .min_w_0()
                    .h(row_height)
                    .items_center()
                    .gap_2()
                    .pl(rems(0.8125))
                    .pr_0()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(rems(0.1875))
                    .when(checked, |row| row.bg(cx.theme().info.opacity(0.12)))
                    .when(!disabled && !checked, |row| {
                        row.hover(|style| style.bg(cx.theme().muted))
                    })
                    .child(
                        div()
                            .h(row_height - rems(0.125))
                            .flex()
                            .items_center()
                            .min_w_0()
                            .px_3()
                            .text_size(rems(0.8125))
                            .font_medium()
                            .child(div().truncate().child(choice.name.clone())),
                    )
                    .on_click(
                        cx.listener(move |picker, _, w, cx| picker.toggle(choice.clone(), w, cx)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(rems(0.1875))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(rems(0.375))
                            .bg(color),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(rems(2.3125))
                            .top(rems(0.0625))
                            .bottom(rems(0.0625))
                            .border_l_1()
                            .border_color(cx.theme().border),
                    ),
            )
            .into_any_element()
    }
}

fn group_color(choice: &ConnectionItemChoice, cx: &App) -> gpui_kit::Hsla {
    choice
        .group_color
        .strip_prefix('#')
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .map(|color| gpui_kit::rgb(color).into())
        .unwrap_or(cx.theme().foreground)
}

fn ghost_row(id: (&'static str, usize), height: f32, cx: &App) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .w_full()
        .h(rems(height))
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .rounded_sm()
        .bg(cx.theme().muted)
        .child(div().size(rems(0.875)).rounded_sm().bg(cx.theme().border))
        .child(
            div()
                .w_1_2()
                .h(rems(0.625))
                .rounded_sm()
                .bg(cx.theme().border),
        )
}
