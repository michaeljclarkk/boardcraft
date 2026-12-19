use super::*;
use crate::groups::date_caption;
use boardcraft_client::MyWorkColumn;
use gpui_kit::{
    AnyElement, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement,
    ListSizingBehavior, ParentElement, Pixels, Render, Role, ScrollDelta, ScrollEvent,
    ScrollSource, Size, StatefulInteractiveElement, Styled, TestSupportExt, TouchPhase,
    assets::IconName,
    base::FocusTrapElement,
    component::{
        Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::Input,
        spinner::Spinner,
        v_virtual_list,
    },
    div,
    prelude::FluentBuilder,
    rgb, size, white,
};
use std::collections::HashMap;

impl Render for MyWork {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mobile = self.presentation.is_touch();
        let palette =
            if mobile { self.palette } else { None }.unwrap_or_else(|| Palette::from_theme(cx));
        let body = if mobile {
            self.mobile(window, palette, cx).into_any_element()
        } else {
            self.desktop(window, palette, cx).into_any_element()
        };
        div()
            .id("my-work")
            .test_support()
            .relative()
            .flex_1()
            .size_full()
            .min_h_0()
            .min_w_0()
            .bg(palette.background)
            .text_color(palette.foreground)
            .child(body)
            .children(self.overlay_open().then(|| self.sheet(window, palette, cx)))
    }
}

impl MyWork {
    fn header(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let mobile = self.presentation.is_touch();
        let share = Button::new("my-work-share")
            .accessibility_label(if mobile {
                "Copy personal My Work link"
            } else {
                "Share My Work"
            })
            .on_click(cx.listener(|_, _, _, cx| cx.emit(MyWorkEvent::Share)));
        let title = div()
            .when(mobile, |title| title.flex_1())
            .min_w_0()
            .text_size(px(if mobile { 25. } else { 24. }))
            .font_weight(FontWeight::BOLD)
            .child("My Work");
        let header = div().flex().items_center().gap_3().child(title);
        if mobile {
            header
                .flex_shrink_0()
                .h(px(64.))
                .pl_4()
                .pr_2()
                .pt_1()
                .gap_1()
                .child(
                    Button::new("my-work-details")
                        .ghost()
                        .size(px(48.))
                        .child(
                            div()
                                .text_size(px(22.))
                                .text_color(palette.foreground)
                                .child(if self.details { "≡" } else { "▤" }),
                        )
                        .accessibility_label(if self.details {
                            "Show titles only"
                        } else {
                            "Show item cards"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.details = !this.details;
                            cx.notify();
                        })),
                )
                .child(
                    share.ghost().size(px(48.)).child(
                        div()
                            .text_size(px(22.))
                            .text_color(palette.foreground)
                            .child("↗"),
                    ),
                )
        } else {
            header.mb_6().child(share.outline().label("Share")).child(
                Button::new("my-work-refresh")
                    .ghost()
                    .label("Refresh")
                    .disabled(self.reading.is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
        }
    }

    fn desktop(
        &self,
        window: &mut Window,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view_width = window.viewport_size().width;
        let width = f32::from(view_width);
        let padding = (width * 0.03).clamp(16., 48.);
        let content_width = (width - 2. * padding).min(1050.);
        let narrow = view_width <= px(680.);
        let mut rows: Vec<DesktopRow> = Vec::new();
        let mut heights: Vec<f32> = Vec::new();
        rows.push(DesktopRow::Gap);
        heights.push(24.);
        rows.push(DesktopRow::Header);
        heights.push(63.);
        if let Some(height) = self.desktop_feedback_height(content_width, window) {
            rows.push(DesktopRow::Feedback);
            heights.push(height);
        }
        if self.reading.is_some() {
            rows.push(DesktopRow::Loading);
            heights.push(39.);
        }
        let empty = self.reading.is_none()
            && self.read_error.is_none()
            && self
                .data
                .as_ref()
                .is_some_and(|data| data.buckets.iter().all(|bucket| bucket.total_count == 0));
        if empty {
            rows.push(DesktopRow::Empty);
            heights.push(26.);
        }
        if let Some(data) = &self.data {
            for (bucket_index, bucket) in data.buckets.iter().enumerate() {
                if bucket.total_count == 0 {
                    continue;
                }
                rows.push(DesktopRow::Heading(bucket_index));
                heights.push(45.);
                for (item_index, item) in bucket.items.iter().enumerate() {
                    rows.push(DesktopRow::Item {
                        bucket: bucket_index,
                        item: item_index,
                    });
                    heights.push(f32::from(self.desktop_row_height(item, narrow)));
                }
                if bucket.next_offset.is_some() {
                    rows.push(DesktopRow::LoadMore(bucket_index));
                    heights.push(40.);
                }
                rows.push(DesktopRow::Gap);
                heights.push(24.);
            }
        }
        rows.push(DesktopRow::Gap);
        heights.push(24.);
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(rows);
        let list = v_virtual_list(
            cx.entity(),
            "my-work-desktop-list",
            sizes,
            move |this, visible, _window, cx| {
                visible
                    .filter_map(|index| {
                        let row = rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content = match row {
                            DesktopRow::Gap => div().w_full().h(height).into_any_element(),
                            DesktopRow::Header => div()
                                .w_full()
                                .max_w(px(1050.))
                                .h(height)
                                .child(this.header(palette, cx))
                                .into_any_element(),
                            DesktopRow::Feedback => div()
                                .w_full()
                                .max_w(px(1050.))
                                .h(height)
                                .children(this.feedback(palette, cx))
                                .into_any_element(),
                            DesktopRow::Loading => div()
                                .w_full()
                                .max_w(px(1050.))
                                .h(height)
                                .child(
                                    div()
                                        .mb_4()
                                        .text_sm()
                                        .text_color(palette.secondary)
                                        .child("Loading My Work…"),
                                )
                                .into_any_element(),
                            DesktopRow::Empty => div()
                                .w_full()
                                .max_w(px(1050.))
                                .h(height)
                                .child("No work matches your My Work settings.")
                                .into_any_element(),
                            DesktopRow::Heading(bucket_index) => {
                                let bucket = this.data.as_ref()?.buckets.get(*bucket_index)?;
                                div()
                                    .w_full()
                                    .max_w(px(1050.))
                                    .h(height)
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap_2()
                                            .py_2()
                                            .text_size(px(18.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(bucket.kind.label())
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(palette.secondary)
                                                    .child(bucket.total_count.to_string()),
                                            ),
                                    )
                                    .into_any_element()
                            }
                            DesktopRow::Item { bucket, item } => {
                                let bucket = this.data.as_ref()?.buckets.get(*bucket)?;
                                let item = bucket.items.get(*item)?;
                                div()
                                    .w_full()
                                    .max_w(px(1050.))
                                    .h(height)
                                    .child(this.row(item, narrow, palette, cx))
                                    .into_any_element()
                            }
                            DesktopRow::LoadMore(bucket_index) => {
                                let bucket = this.data.as_ref()?.buckets.get(*bucket_index)?;
                                let offset = bucket.next_offset.unwrap_or(0);
                                div()
                                    .w_full()
                                    .max_w(px(1050.))
                                    .h(height)
                                    .child(this.load_more(bucket.kind, offset, cx).mt_2())
                                    .into_any_element()
                            }
                        };
                        Some(content)
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full()
        .px(px(padding));
        div()
            .id("my-work-desktop-scroll")
            .size_full()
            .min_h_0()
            .child(list)
    }

    fn mobile(&self, window: &mut Window, palette: Palette, cx: &mut Context<Self>) -> Div {
        let current_kind = self.selected.and_then(|kind| {
            self.data
                .as_ref()?
                .buckets
                .iter()
                .find(|bucket| bucket.kind == kind)
                .map(|bucket| bucket.kind)
        });
        let view_width = window.viewport_size().width;
        let width_bits = f32::from(view_width).to_bits();
        let title_width = (f32::from(view_width) - 61.).max(40.);
        let cache = window.use_keyed_state("my-work-mobile-title-lines", cx, |_, _| {
            HashMap::<(Uuid, u64, u32), usize>::new()
        });
        let mut rows: Vec<MobileRow> = Vec::new();
        let mut heights: Vec<f32> = Vec::new();
        let mut missing: Vec<((Uuid, u64, u32), usize)> = Vec::new();
        if let Some(kind) = current_kind
            && let Some(bucket) = self
                .data
                .as_ref()
                .and_then(|data| data.buckets.iter().find(|bucket| bucket.kind == kind))
        {
            rows.push(MobileRow::Gap);
            heights.push(4.);
            if bucket.items.is_empty() && self.reading.is_none() && self.read_error.is_none() {
                rows.push(MobileRow::Empty);
                heights.push(f32::from(
                    self.mobile_empty_height(kind, view_width, window),
                ));
            }
            {
                let cached = cache.read(cx);
                for (index, item) in bucket.items.iter().enumerate() {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    std::hash::Hash::hash(&item.name, &mut hasher);
                    let key = (item.id, std::hash::Hasher::finish(&hasher), width_bits);
                    let lines = match cached.get(&key) {
                        Some(lines) => *lines,
                        None => {
                            let lines = shaped_lines(
                                window,
                                &item.name,
                                16.,
                                FontWeight::NORMAL,
                                title_width,
                                Some(2),
                            );
                            missing.push((key, lines));
                            lines
                        }
                    };
                    rows.push(MobileRow::Item(index));
                    heights.push(f32::from(self.mobile_row_height(item, lines)));
                }
            }
            if bucket.next_offset.is_some() {
                rows.push(MobileRow::LoadMore);
                heights.push(40.);
            }
            rows.push(MobileRow::Gap);
            heights.push(12.);
        }
        if !missing.is_empty() {
            cache.update(cx, |map, _| {
                map.retain(|key, _| key.2 == width_bits);
                for (key, lines) in missing {
                    map.entry(key).or_insert(lines);
                }
            });
        }
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            heights
                .iter()
                .map(|height| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let rows = Rc::new(rows);
        let list = v_virtual_list(
            cx.entity(),
            "my-work-mobile-list",
            sizes,
            move |this, visible, _window, cx| {
                let Some(kind) = this.selected else {
                    return Vec::new();
                };
                visible
                    .filter_map(|index| {
                        let row = rows.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        Some(match row {
                            MobileRow::Gap => div().w_full().h(height).into_any_element(),
                            MobileRow::Empty => div()
                                .w_full()
                                .h(height)
                                .child(this.mobile_empty(kind, palette, cx))
                                .into_any_element(),
                            MobileRow::Item(item_index) => {
                                let bucket = this
                                    .data
                                    .as_ref()?
                                    .buckets
                                    .iter()
                                    .find(|bucket| bucket.kind == kind)?;
                                let item = bucket.items.get(*item_index)?;
                                div()
                                    .w_full()
                                    .h(height)
                                    .child(this.row(item, false, palette, cx))
                                    .into_any_element()
                            }
                            MobileRow::LoadMore => {
                                let bucket = this
                                    .data
                                    .as_ref()?
                                    .buckets
                                    .iter()
                                    .find(|bucket| bucket.kind == kind)?;
                                let offset = bucket.next_offset.unwrap_or(0);
                                div()
                                    .w_full()
                                    .h(height)
                                    .pl(px(16.))
                                    .pt(px(8.))
                                    .child(this.load_more(kind, offset, cx))
                                    .into_any_element()
                            }
                        })
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        let list = div()
            .id("my-work-mobile-scroll")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .relative()
            .on_scroll(cx.listener(|this, event, _, cx| this.pull_refresh(event, cx)))
            .child(list);
        div()
            .flex()
            .flex_col()
            .size_full()
            .pb(px(88.))
            .child(self.header(palette, cx))
            .child(self.filters(palette, cx))
            .children(
                self.data
                    .as_ref()
                    .filter(|data| !data.buckets.is_empty())
                    .map(|data| self.bucket_tiles(data, palette, cx)),
            )
            .children(self.feedback(palette, cx))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .children(self.data.as_ref().filter(|data| data.can_create).map(|_| {
                        div().absolute().bottom_3().right_4().child(
                            Button::new("my-work-add")
                                .primary()
                                .size(px(52.))
                                .rounded_xl()
                                .child(div().text_size(px(30.)).text_color(white()).child("+"))
                                .accessibility_label("Create item")
                                .disabled(self.write.is_some())
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.open_create(window, cx)),
                                ),
                        )
                    })),
            )
            .children(
                self.created
                    .as_ref()
                    .map(|item| self.confirmation(item, palette, cx)),
            )
    }

    fn desktop_row_height(&self, item: &MyWorkItem, narrow: bool) -> Pixels {
        let name: f32 = 36.;
        let columns = if narrow {
            if item.status.is_some() || item.due.is_some() {
                18.
            } else {
                0.
            }
        } else {
            18.
        };
        let content = if narrow {
            name + 4. + columns
        } else {
            name.max(columns)
        };
        px(content + 16. + 1.)
    }

    fn desktop_feedback_height(&self, content_width: f32, window: &Window) -> Option<f32> {
        if self.presentation.is_touch() {
            return None;
        }
        let error = self
            .action_error
            .as_ref()
            .or(self.read_error.as_ref().map(|(_, message)| message));
        let status = error.map(String::as_str).or_else(|| {
            matches!(self.reading, Some(Read::More(_, _))).then_some("Loading more items…")
        })?;
        let retry = error.is_some() && self.reading.is_none() && self.write.is_none();
        let mut text_width = content_width - 8.;
        if retry {
            let retry_width =
                f32::from(shape_width(window, "Retry", 14., FontWeight::NORMAL)) + 20.;
            text_width -= retry_width + 8.;
        }
        let lines = shaped_lines(
            window,
            status,
            14.,
            FontWeight::NORMAL,
            text_width.max(40.),
            None,
        );
        let content = if retry {
            32f32.max(lines as f32 * 23.)
        } else {
            lines as f32 * 23.
        };
        Some(content + 12.)
    }

    fn mobile_row_height(&self, item: &MyWorkItem, title_lines: usize) -> Pixels {
        let title = 46f32.max(16. + title_lines as f32 * 20.);
        let details = if self.details {
            let status: f32 = if item.status.is_some() || item.status_column.is_some() {
                19. + if item.status_column.is_some() {
                    44.
                } else {
                    31.
                }
            } else {
                0.
            };
            let date: f32 = if item.due.is_some() || item.date_column.is_some() {
                19. + if item.date_column.is_some() { 44. } else { 31. }
            } else {
                0.
            };
            let location = !item.board_name.is_empty() || !item.group_name.is_empty();
            12. + if location { 19. + 8. } else { 0. } + status.max(date)
        } else {
            0.
        };
        px(48f32.max(title + details) + 2. + 8.)
    }

    fn mobile_empty_height(
        &self,
        kind: MyWorkBucketKind,
        view_width: Pixels,
        window: &Window,
    ) -> Pixels {
        let filters = self.data.as_ref().is_some_and(|data| {
            let preferences = &data.preferences;
            preferences.hide_done
                || !preferences.board_ids.is_empty()
                || !preferences.person_ids.is_empty()
        });
        let title = format!("No items · {}", kind.label());
        let message = if filters {
            "Try changing your filters to see more items."
        } else {
            "There are no items in this date group. Try another group or choose who to follow."
        };
        let width = f32::from(view_width) - 48.;
        let title_lines = shaped_lines(window, &title, 18., FontWeight::BOLD, width, None);
        let message_lines = shaped_lines(window, message, 14., FontWeight::NORMAL, width, None);
        px(title_lines as f32 * 29. + message_lines as f32 * 23. + 32. + 16. + 48.)
    }

    fn filters(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.data.as_ref().map(|data| &data.preferences);
        let boards = prefs.map_or(0, |prefs| prefs.board_ids.len());
        let people = prefs.map_or(0, |prefs| prefs.person_ids.len());
        let hidden = prefs.is_some_and(|prefs| prefs.hide_done);
        let disabled = prefs.is_none() || self.write.is_some();
        let foreground = if disabled {
            palette.secondary
        } else {
            palette.foreground
        };
        let button = |id: &'static str, label: String, selected| {
            Button::new(id)
                .outline()
                .rounded_full()
                .h(px(42.))
                .px_4()
                .flex_none()
                .accessibility_label(label.clone())
                .child(div().text_sm().text_color(foreground).child(label))
                .selected(selected)
                .bg(if selected {
                    palette.selected
                } else {
                    palette.surface
                })
                .border_color(if selected {
                    palette.link
                } else {
                    palette.outline
                })
                .disabled(disabled)
        };
        div()
            .id("my-work-filters")
            .overflow_x_scroll()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .child(
                        button("my-work-hide-done", "Hide done".into(), hidden).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.pending_hide_done = None;
                                this.toggle_hide_done(window, cx);
                            }),
                        ),
                    )
                    .child(
                        button("my-work-boards", chip("Boards", boards), boards > 0)
                            .child(
                                div()
                                    .text_color(palette.foreground)
                                    .child(IconName::ChevronDown),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_picker(PickerKind::Boards, window, cx)
                            })),
                    )
                    .child(
                        button("my-work-following", chip("Following", people), people > 0)
                            .child(
                                div()
                                    .text_color(palette.foreground)
                                    .child(IconName::ChevronDown),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_picker(PickerKind::Following, window, cx)
                            })),
                    ),
            )
    }

    fn bucket_tiles(
        &self,
        data: &MyWorkData,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("my-work-buckets")
            .test_support()
            .track_scroll(&self.bucket_scroll)
            .flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .px_4()
            .pt(px(6.))
            .pb(px(10.))
            .overflow_x_scroll()
            .flex_shrink_0()
            .children(data.buckets.iter().map(|bucket| {
                let kind = bucket.kind;
                let selected = self.selected == Some(kind);
                Button::new(bucket_id("my-work-bucket", kind))
                    .outline()
                    .selected(selected)
                    .rounded(px(12.))
                    .border_color(if selected {
                        palette.link
                    } else {
                        palette.outline
                    })
                    .bg(if selected {
                        palette.selected
                    } else {
                        palette.surface
                    })
                    .flex_none()
                    .w(px(94.))
                    .h(px(94.))
                    .px_1()
                    .disabled(self.write.is_some())
                    .accessibility_label(format!("{}, {}", kind.label(), bucket.total_count))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap_1()
                            .w_full()
                            .px_2()
                            .child(
                                div()
                                    .text_size(px(25.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(palette.foreground)
                                    .child(bucket.total_count.to_string()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .line_clamp(2)
                                    .text_color(palette.secondary)
                                    .child(kind.label()),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select_bucket(kind, cx)))
            }))
    }

    fn feedback(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mobile = self.presentation.is_touch();
        let error = self
            .action_error
            .as_ref()
            .or(self.read_error.as_ref().map(|(_, message)| message));
        let status = error.map(String::as_str).or_else(|| {
            matches!(self.reading, Some(Read::More(_, _))).then_some("Loading more items…")
        });
        let spinner =
            mobile && self.reading.is_some() && (self.loaded_pages == 0 || self.pull_refreshing);
        if status.is_none() && !spinner {
            return None;
        }
        Some(
            div()
                .id("my-work-feedback")
                .test_support()
                .role(Role::Status)
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .when(mobile, |this| this.px_4().py_1())
                .when(!mobile, |this| this.mb_3())
                .children(spinner.then(|| Spinner::new().small().color(palette.accent)))
                .children(status.map(|message| {
                    div()
                        .flex_1()
                        .text_sm()
                        .text_color(palette.secondary)
                        .child(message.to_owned())
                }))
                .children(
                    (error.is_some() && self.reading.is_none() && self.write.is_none()).then(
                        || {
                            painted_label(
                                Button::new("my-work-retry").outline(),
                                "Retry",
                                palette.foreground,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    if this.pending_hide_done.is_some() {
                                        this.toggle_hide_done(window, cx);
                                    } else if let Some((read, _)) = this.read_error {
                                        this.load(read, cx);
                                    }
                                },
                            ))
                        },
                    ),
                )
                .into_any_element(),
        )
    }

    fn mobile_empty(
        &self,
        kind: MyWorkBucketKind,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let filters = self.data.as_ref().is_some_and(|data| {
            let preferences = &data.preferences;
            preferences.hide_done
                || !preferences.board_ids.is_empty()
                || !preferences.person_ids.is_empty()
        });
        div().flex().flex_col().items_center().gap_2().px_6().py_6().text_center()
            .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!("No items · {}", kind.label())))
            .child(div().text_sm().text_color(palette.secondary).child(if filters {
                "Try changing your filters to see more items."
            } else {
                "There are no items in this date group. Try another group or choose who to follow."
            }))
            .child(Button::new("my-work-empty-following").ghost().label("Choose people to follow")
                .text_color(palette.link).disabled(self.write.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.open_picker(PickerKind::Following, window, cx))))
    }

    fn load_more(&self, kind: MyWorkBucketKind, offset: usize, cx: &mut Context<Self>) -> Button {
        Button::new(bucket_id("my-work-load-more", kind))
            .outline()
            .label(if self.presentation.is_touch() {
                "Load more items".into()
            } else {
                format!("Load more {}", kind.label().to_lowercase())
            })
            .disabled(self.reading.is_some() || self.write.is_some())
            .on_click(cx.listener(move |this, _, _, cx| this.load(Read::More(kind, offset), cx)))
    }

    fn row(
        &self,
        item: &MyWorkItem,
        narrow: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let board_id = item.board_id;
        let item_id = item.id;
        let mobile = self.presentation.is_touch();
        let open = move |_: &mut Self,
                         _: &gpui_kit::ClickEvent,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            cx.emit(MyWorkEvent::OpenItem { board_id, item_id });
        };
        let location = [&item.board_name, &item.group_name]
            .into_iter()
            .filter(|name| !name.is_empty())
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        let status = item.status.as_ref().map(|status| status.name.as_str());
        let due = item.due.as_deref().map(|date| {
            if mobile {
                mobile_date(date, self.date_format)
            } else {
                date_caption(date, true, self.date_format)
            }
        });
        let title = div()
            .min_w_0()
            .text_left()
            .when(mobile, |title| title.line_clamp(2))
            .when(!mobile, |title| title.truncate())
            .child(item.name.clone());
        let id = ElementId::from(gpui_kit::SharedString::from(format!(
            "my-work-item-{item_id}"
        )));
        if mobile {
            let title = Button::new(id)
                .ghost()
                .w_full()
                .min_h(px(46.))
                .h_auto()
                .justify_start()
                .px_3()
                .py_2()
                .text_base()
                .text_color(palette.foreground)
                .child(
                    title
                        .w_full()
                        .whitespace_normal()
                        .text_color(palette.foreground),
                )
                .on_click(cx.listener(open));
            let stripe = div().w(px(3.)).flex_shrink_0().bg(palette.accent);
            let details = self.details.then(|| {
                let status_color = item.status.as_ref().and_then(|status| color(&status.color));
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .pb_3()
                    .children((!location.is_empty()).then(|| {
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(palette.secondary)
                            .child(location)
                    }))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .children((status.is_some() || item.status_column.is_some()).then(
                                || {
                                    self.detail(
                                        item,
                                        item.status_column.as_ref(),
                                        "Status",
                                        status.unwrap_or("No status"),
                                        status_color,
                                        palette,
                                        cx,
                                    )
                                },
                            ))
                            .children((due.is_some() || item.date_column.is_some()).then(|| {
                                self.detail(
                                    item,
                                    item.date_column.as_ref(),
                                    "Date",
                                    due.as_deref().unwrap_or("No date"),
                                    None,
                                    palette,
                                    cx,
                                )
                            })),
                    )
            });
            div()
                .flex()
                .items_stretch()
                .mx_4()
                .my_1()
                .min_h(px(48.))
                .rounded_lg()
                .border_1()
                .border_color(palette.outline)
                .overflow_hidden()
                .child(stripe)
                .child(div().flex_1().min_w_0().child(title).children(details))
                .into_any_element()
        } else {
            let name = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(title.font_weight(FontWeight::MEDIUM))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .text_color(palette.secondary)
                        .child(location),
                );
            let columns = div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap_4()
                .text_sm()
                .text_left()
                .when(!narrow, |this| this.w(gpui_kit::relative(0.34)))
                .children((status.is_some() || !narrow).then(|| {
                    div()
                        .min_w_0()
                        .truncate()
                        .when(!narrow, |this| this.flex_1())
                        .child(status.unwrap_or("").to_owned())
                }))
                .children((due.is_some() || !narrow).then(|| {
                    div()
                        .min_w_0()
                        .truncate()
                        .when(!narrow, |this| this.flex_1())
                        .child(due.unwrap_or_default())
                }));
            Button::new(id)
                .ghost()
                .rounded_none()
                .w_full()
                .h_auto()
                .min_h(px(50.))
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(palette.outline)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .gap_4()
                        .items_center()
                        .when(narrow, |this| this.flex_col().items_start().gap_1())
                        .child(name)
                        .child(columns),
                )
                .on_click(cx.listener(open))
                .into_any_element()
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    fn detail(
        &self,
        item: &MyWorkItem,
        column: Option<&MyWorkColumn>,
        caption: &str,
        value: &str,
        color: Option<Hsla>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let caption = column
            .filter(|column| !column.name.is_empty())
            .map_or(caption, |column| &column.name);
        let value = value.to_owned();
        let board_id = item.board_id;
        let item_id = item.id;
        let mut field =
            div().flex().items_center().gap_2().children(
                color.map(|color| div().size_2().rounded_full().flex_shrink_0().bg(color)),
            );
        if let Some(column) = column {
            let column_id = column.id.clone();
            field = field.child(
                Button::new(gpui_kit::SharedString::from(format!(
                    "my-work-{item_id}-{column_id}"
                )))
                .outline()
                .bg(palette.surface)
                .flex_1()
                .h(px(44.))
                .child(div().text_color(palette.foreground).child(value))
                .accessibility_label(format!("Edit {}", caption.to_lowercase()))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(MyWorkEvent::OpenColumn {
                        board_id,
                        item_id,
                        column_id: column_id.clone(),
                    })
                })),
            );
        } else {
            field = field.child(div().py_1().text_sm().child(value));
        }
        div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .text_color(palette.secondary)
                    .child(caption.to_owned()),
            )
            .child(field)
    }

    fn confirmation(
        &self,
        item: &CreatedMyWorkItem,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let board_id = item.board_id;
        let item_id = item.id;
        div()
            .flex()
            .items_center()
            .gap_2()
            .mx_3()
            .mt_1()
            .mb_2()
            .pl_3()
            .pr_1()
            .py_1()
            .bg(palette.surface)
            .border_1()
            .border_color(palette.outline)
            .rounded_lg()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(format!("Item created: {}", item.name)),
            )
            .child(
                painted_label(
                    Button::new("my-work-created-open").ghost(),
                    "View item",
                    palette.link,
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(MyWorkEvent::OpenItem { board_id, item_id })
                })),
            )
            .child(
                Button::new("my-work-created-dismiss")
                    .ghost()
                    .size(px(48.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .text_color(palette.foreground)
                            .child("×"),
                    )
                    .accessibility_label("Dismiss creation confirmation")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.created = None;
                        cx.notify();
                    })),
            )
    }

    fn pull_refresh(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        if event.source != ScrollSource::Touch || self.overlay_open() || self.write.is_some() {
            return;
        }
        match event.touch_phase {
            TouchPhase::Started => {
                self.pull_distance = (self.scroll.offset().y >= px(0.)).then_some(0.);
            }
            TouchPhase::Moved => {
                if let Some(distance) = &mut self.pull_distance
                    && let ScrollDelta::Pixels(delta) = event.delta
                {
                    *distance += f32::from(delta.y);
                    if *distance < -10. {
                        self.pull_distance = None;
                    }
                }
            }
            TouchPhase::Ended => {
                if self
                    .pull_distance
                    .take()
                    .is_some_and(|distance| distance >= 64.)
                {
                    self.pull_refreshing = true;
                    self.refresh(cx);
                }
            }
            TouchPhase::Cancelled => self.pull_distance = None,
        }
    }

    fn sheet(&self, window: &Window, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let height = window.viewport_size().height;
        let panel = div()
            .id("my-work-sheet-panel")
            .occlude()
            .role(Role::Dialog)
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(palette.background)
            .border_1()
            .border_color(palette.outline)
            .rounded_t_xl()
            .p_4()
            .pb(px(24.))
            .gap_2()
            .child(
                div()
                    .w(px(34.))
                    .h_1()
                    .rounded_full()
                    .bg(palette.outline)
                    .self_center()
                    .flex_shrink_0(),
            );
        let panel = if let Some(picker) = &self.picker {
            panel
                .h(height * 0.75)
                .child(self.choice_sheet(picker, palette, cx))
        } else if let Some(draft) = &self.draft {
            panel
                .max_h(height.min(px(420.)))
                .child(self.create_sheet(draft, palette, cx))
        } else {
            panel
        };
        div()
            .id("my-work-sheet")
            .test_support()
            .occlude()
            .absolute()
            .inset_0()
            .capture_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.dismiss_overlay(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(
                div()
                    .id("my-work-sheet-scrim")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dismiss_overlay(window, cx);
                    })),
            )
            .child(panel.focus_trap("my-work-sheet-focus", &self.sheet_focus))
    }

    fn sheet_header(
        &self,
        title: &str,
        action: Option<Button>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let writing = self.write.is_some();
        let foreground = if writing {
            palette.secondary
        } else {
            palette.foreground
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .min_h(px(42.))
            .flex_shrink_0()
            .child(
                div().w(px(70.)).child(
                    painted_label(
                        Button::new("my-work-sheet-cancel").ghost(),
                        "Cancel",
                        foreground,
                    )
                    .disabled(writing)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dismiss_overlay(window, cx);
                    })),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .text_size(px(19.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(palette.foreground)
                    .child(title.to_owned()),
            )
            .child(div().w(px(70.)).flex().justify_end().children(action))
    }

    fn create_sheet(
        &self,
        draft: &CreateDraft,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let writing = self.write.is_some();
        let can_create = draft.board.is_some()
            && draft.group.is_some()
            && !self.item_name.read(cx).value().trim().is_empty()
            && !writing;
        let save = painted_label(
            Button::new("my-work-create-save").primary(),
            if writing { "Creating…" } else { "Create" },
            if can_create {
                white()
            } else {
                palette.secondary
            },
        )
        .disabled(!can_create)
        .on_click(cx.listener(|this, _, window, cx| this.create_item(window, cx)));
        let board_label = draft.board.as_ref().map_or_else(
            || "Choose a board  ›".into(),
            |board| format!("Board: {}  ›", board.name),
        );
        let group_label = draft.group.as_ref().map_or_else(
            || "Choose a group  ›".into(),
            |group| format!("Group: {}  ›", group.name),
        );
        let group_disabled = writing || draft.board.is_none();
        div()
            .id("my-work-create")
            .test_support()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .min_h_0()
            .child(self.sheet_header("New item", Some(save), palette, cx))
            .child(
                Input::new(&self.item_name)
                    .id("my-work-item-name")
                    .aria_label("Item name")
                    .w_full()
                    .large()
                    .disabled(writing),
            )
            .child(
                painted_label(
                    Button::new("my-work-create-board").outline(),
                    board_label,
                    if writing {
                        palette.secondary
                    } else {
                        palette.foreground
                    },
                )
                .bg(palette.surface)
                .w_full()
                .h(px(46.))
                .disabled(writing)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_picker(PickerKind::CreateBoard, window, cx)
                })),
            )
            .child(
                painted_label(
                    Button::new("my-work-create-group").outline(),
                    group_label,
                    if group_disabled {
                        palette.secondary
                    } else {
                        palette.foreground
                    },
                )
                .bg(palette.surface)
                .w_full()
                .h(px(46.))
                .disabled(group_disabled)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_picker(PickerKind::CreateGroup, window, cx)
                })),
            )
            .children(draft.error.as_ref().map(|error| {
                div()
                    .id("my-work-create-error")
                    .test_support()
                    .role(Role::Status)
                    .text_sm()
                    .text_color(palette.secondary)
                    .child(error.clone())
            }))
    }

    fn choice_sheet(
        &self,
        picker: &Picker,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let writing = self.write.is_some();
        let search = self.search.read(cx).value();
        let search = search.trim().to_lowercase();
        let mut matches = picker.choices.iter().filter(|choice| {
            choice.name.to_lowercase().contains(&search)
                || choice.detail.to_lowercase().contains(&search)
        });
        let rows = matches.by_ref().take(picker.limit).collect::<Vec<_>>();
        let more = matches.next().is_some();
        let (title, search_name, empty) = picker.kind.copy();
        let apply = picker.kind.is_filter().then(|| {
            let disabled = writing || picker.loading || picker.load_error.is_some();
            painted_label(
                Button::new("my-work-apply").primary(),
                "Apply",
                if disabled { palette.secondary } else { white() },
            )
            .disabled(disabled)
            .on_click(cx.listener(|this, _, window, cx| this.apply_filters(window, cx)))
        });
        let message = picker
            .save_error
            .as_deref()
            .or(picker.load_error.as_deref())
            .or(picker.loading.then_some("Loading…"))
            .or(rows.is_empty().then_some(if search.is_empty() {
                empty
            } else {
                "No matching results."
            }));
        div()
            .id("my-work-choices")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .child(self.sheet_header(title, apply, palette, cx))
            .child(
                Input::new(&self.search)
                    .id("my-work-choice-search")
                    .aria_label(search_name)
                    .large()
                    .disabled(writing)
                    .w_full(),
            )
            .child(
                div()
                    .id("my-work-choice-list")
                    .track_scroll(&self.choices_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(
                        rows.into_iter()
                            .map(|choice| self.choice_row(picker, choice, palette, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .children(message.map(|message| {
                        div()
                            .id("my-work-choice-status")
                            .test_support()
                            .role(Role::Status)
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_sm()
                            .text_color(palette.secondary)
                            .child(message.to_owned())
                    }))
                    .children(picker.load_error.as_ref().map(|_| {
                        painted_label(
                            Button::new("my-work-choice-retry").outline(),
                            "Retry",
                            palette.foreground,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.load_choices(cx)))
                    }))
                    .children(more.then(|| {
                        painted_label(
                            Button::new("my-work-choice-more").outline(),
                            "Load more",
                            if writing {
                                palette.secondary
                            } else {
                                palette.foreground
                            },
                        )
                        .disabled(writing)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(picker) = &mut this.picker {
                                picker.limit += 50;
                                cx.notify();
                            }
                        }))
                    })),
            )
    }

    fn choice_row(
        &self,
        picker: &Picker,
        choice: &Choice,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Button {
        let selected = picker.selected.contains(&choice.id);
        let choice = choice.clone();
        Button::new(gpui_kit::SharedString::from(format!(
            "my-work-choice-{}",
            choice.id
        )))
        .ghost()
        .selected(selected)
        .w_full()
        .min_h(px(50.))
        .h_auto()
        .px_2()
        .py_1()
        .accessibility_label(choice.name.clone())
        .disabled(self.write.is_some())
        .child(
            div()
                .flex()
                .items_center()
                .w_full()
                .text_left()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .truncate()
                                .text_base()
                                .text_color(palette.foreground)
                                .child(choice.name.clone()),
                        )
                        .children((!choice.detail.is_empty()).then(|| {
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(palette.secondary)
                                .child(choice.detail.clone())
                        })),
                )
                .children(selected.then(|| {
                    div()
                        .w_8()
                        .text_center()
                        .text_lg()
                        .text_color(palette.foreground)
                        .child("✓")
                })),
        )
        .on_click(cx.listener(move |this, _, window, cx| this.choose(choice.clone(), window, cx)))
    }
}

fn painted_label(
    button: Button,
    label: impl Into<gpui_kit::SharedString>,
    foreground: Hsla,
) -> Button {
    let label = label.into();
    button.accessibility_label(label.clone()).child(
        div()
            .min_w_0()
            .truncate()
            .text_color(foreground)
            .child(label),
    )
}

fn chip(label: &str, count: usize) -> String {
    if count == 0 {
        label.to_owned()
    } else {
        format!("{label} ({count})")
    }
}

fn bucket_id(prefix: &'static str, kind: MyWorkBucketKind) -> (&'static str, usize) {
    (prefix, kind as usize)
}

fn color(value: &str) -> Option<Hsla> {
    let hex = value.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    u32::from_str_radix(hex, 16)
        .ok()
        .map(|value| rgb(value).into())
}

fn mobile_date(date: &str, format: UserDateFormat) -> String {
    let months = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let Some((year, suffix)) = date.split_once('-') else {
        return date.into();
    };
    let Some((month, day)) = suffix.split_once('-') else {
        return date.into();
    };
    let month = month
        .parse::<usize>()
        .ok()
        .and_then(|month| month.checked_sub(1))
        .and_then(|month| months.get(month));
    let (Some(month), Ok(day)) = (month, day.parse::<u8>()) else {
        return date.into();
    };
    match format {
        UserDateFormat::DayFirst => format!("{day} {month}, {year}"),
        UserDateFormat::MonthFirst => format!("{month} {day}, {year}"),
    }
}

enum DesktopRow {
    Gap,
    Header,
    Feedback,
    Loading,
    Empty,
    Heading(usize),
    Item { bucket: usize, item: usize },
    LoadMore(usize),
}

enum MobileRow {
    Gap,
    Empty,
    Item(usize),
    LoadMore,
}

fn shaped_lines(
    window: &Window,
    text: &str,
    font_size: f32,
    weight: FontWeight,
    width: f32,
    clamp: Option<usize>,
) -> usize {
    if text.is_empty() {
        return 1;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_text(
            gpui_kit::SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            Some(px(width.max(1.))),
            clamp,
        )
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.wrap_boundaries.len() + 1)
                .sum::<usize>()
                .max(1)
        })
        .unwrap_or(1)
}

fn shape_width(window: &Window, text: &str, font_size: f32, weight: FontWeight) -> Pixels {
    if text.is_empty() {
        return px(0.);
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_line(
            gpui_kit::SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            None,
        )
        .width
}
