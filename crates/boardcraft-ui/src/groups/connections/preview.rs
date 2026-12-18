//! One retained linked-item preview; the picker owns its lifetime on every platform.
use super::*;
use boardcraft_mobile_edit_client::ConnectionPreview;
use gpui_kit::{
    FontWeight, Hsla, ListSizingBehavior, Pixels, SharedString, Size,
    base::Link,
    component::{
        Colorize, Icon, VirtualListScrollHandle,
        dialog::DialogTitle,
        scroll::{Scrollbar, ScrollbarMode},
        v_virtual_list,
    },
    px, size,
};

pub(super) struct LinkedItemPreview {
    binding: session::Session,
    owner: WeakEntity<ConnectionPicker>,
    link: ConnectionLink,
    board_name: String,
    dependency: bool,
    presentation: UiPresentation,
    data: Option<ConnectionPreview>,
    loading: bool,
    error: Option<&'static str>,
    scroll: VirtualListScrollHandle,
    layout: Option<PreviewLayout>,
    request: Option<Task<()>>,
}

#[derive(Clone, Copy)]
enum PreviewRow {
    Header,
    Error,
    Loading,
    Group,
    Field(usize),
    Bottom,
}

struct PreviewLayout {
    key: PreviewLayoutKey,
    rows: Vec<PreviewRow>,
    sizes: Rc<Vec<Size<Pixels>>>,
}

#[derive(Clone, Copy, PartialEq)]
struct PreviewLayoutKey {
    item: Option<uuid::Uuid>,
    columns: usize,
    cells: usize,
    loading: bool,
    error: Option<&'static str>,
    compact: bool,
    rem: Pixels,
    width: Pixels,
}

impl ConnectionPicker {
    pub(super) fn open_preview(
        &mut self,
        link: ConnectionLink,
        opener: FocusHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending() || !link.available || self.linked_preview.is_some() {
            return;
        }
        let board_name = self
            .column
            .connected_boards
            .iter()
            .find(|board| board.id == link.board_id)
            .map_or_else(|| "Unavailable board".into(), |board| board.name.clone());
        let owner = cx.weak_entity();
        let preview = cx.new(|cx| {
            let mut preview = LinkedItemPreview {
                binding: self.binding.clone(),
                owner,
                link,
                board_name,
                dependency: self.column.kind == ColumnKind::Dependency,
                presentation: self.presentation,
                data: None,
                loading: false,
                error: None,
                scroll: VirtualListScrollHandle::new(),
                layout: None,
                request: None,
            };
            preview.load(w, cx);
            preview
        });
        self.linked_preview = Some(preview.clone());
        self.open = false;
        self.reader = None;
        self.finder = None;
        self.generation += 1;
        let owner = cx.weak_entity();
        w.open_dialog(cx, move |dialog, w, _cx| {
            let close = owner.clone();
            let opener = opener.clone();
            let content = preview.clone();
            dialog
                .width((w.viewport_size().width - w.rem_size() * 1.5).min(w.rem_size() * 37.5))
                .centered()
                .p_0()
                .rounded_sm()
                .close_button(true)
                .overlay_closable(true)
                .keyboard(true)
                .content(move |body, _, _| body.min_h_0().child(content.clone()))
                .on_close(move |_, w, cx| {
                    let _ = close.update(cx, |picker, cx| {
                        picker.linked_preview = None;
                        // The picker is dismissed, but its ordered selection stays retained.
                        // Its former name button is no longer mounted, so return to the cell.
                        if picker.open {
                            opener.focus(w, cx);
                        } else {
                            picker.focus.focus(w, cx);
                        }
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }
}

impl LinkedItemPreview {
    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.error = None;
        let (binding, board, item) = (self.binding.clone(), self.link.board_id, self.link.item_id);
        self.request = Some(cx.spawn_in(w, async move |preview, cx| {
            let result = binding.connection_preview(board, item).await;
            let _ = preview.update_in(cx, |preview, w, cx| {
                preview.loading = false;
                match result {
                    Ok(data) => preview.data = Some(data),
                    Err(error) => {
                        preview.error = Some(match error {
                            EditError::Missing => "This linked item is no longer available.",
                            EditError::PermissionDenied => {
                                "You no longer have permission to view this linked item."
                            }
                            EditError::SessionRejected => {
                                "Your session has ended. Sign in again to view this linked item."
                            }
                            EditError::Transport => "The server could not be reached. Retry when the connection is restored.",
                            _ => {
                                "Could not load this linked item. Check your connection and retry."
                            }
                        });
                    }
                }
                w.refresh();
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn navigate(&mut self, event: ConnectionEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.close_dialog(cx);
        let _ = self.owner.update(cx, |picker, cx| {
            picker.linked_preview = None;
            picker.open = false;
            picker.reader = None;
            picker.finder = None;
            picker.generation += 1;
            cx.emit(event);
            cx.notify();
        });
    }
}

// Existing/default embedded Lucide icons only: no shell-specific asset dependency.
fn field_icon(kind: ColumnKind) -> IconName {
    match kind {
        ColumnKind::Files => IconName::File,
        ColumnKind::Date | ColumnKind::Timeline | ColumnKind::Week => IconName::Calendar,
        ColumnKind::Status | ColumnKind::Checkbox | ColumnKind::Vote => IconName::Check,
        ColumnKind::Number | ColumnKind::AutoNumber | ColumnKind::ItemId => IconName::Asterisk,
        ColumnKind::ProgressTracking => IconName::Activity,
        ColumnKind::People => IconName::User,
        ColumnKind::Dropdown | ColumnKind::Tags => IconName::ChevronDown,
        ColumnKind::ConnectBoards | ColumnKind::Dependency | ColumnKind::Link => {
            IconName::ExternalLink
        }
        ColumnKind::Rating => IconName::Star,
        ColumnKind::ColorPicker => IconName::Palette,
        ColumnKind::Country | ColumnKind::WorldClock => IconName::Globe,
        ColumnKind::Location => IconName::Map,
        _ => IconName::FileText,
    }
}

fn field_row(
    id: SharedString,
    title: String,
    icon: Option<ColumnKind>,
    value: AnyElement,
    compact: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (accent, on_accent) = match icon {
        None | Some(ColumnKind::Number) => (theme.warning, theme.warning_foreground),
        Some(ColumnKind::Date | ColumnKind::Timeline) => (theme.primary, theme.primary_foreground),
        Some(ColumnKind::Text | ColumnKind::ConnectBoards) => {
            (theme.danger, theme.danger_foreground)
        }
        _ => (theme.success, theme.success_foreground),
    };
    div()
        .id(id)
        .test_support()
        .flex()
        .items_stretch()
        .gap(rems(if compact { 0.5 } else { 0.75 }))
        .min_h(rems(2.5))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .w(rems(if compact { 7.5 } else { 9. }))
                .flex_shrink_0()
                .min_w_0()
                .text_size(rems(if compact { 0.875 } else { 1. }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size_5()
                        .flex_shrink_0()
                        .rounded_sm()
                        .bg(accent)
                        .text_color(on_accent)
                        .child(match icon {
                            Some(kind) => Icon::new(field_icon(kind)).size_4().into_any_element(),
                            None => div()
                                .size(rems(0.625))
                                .rounded_full()
                                .bg(on_accent)
                                .into_any_element(),
                        }),
                )
                .child(div().truncate().child(title)),
        )
        .child(value)
        .into_any_element()
}

fn value_box(id: SharedString, value: &str, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .aria_label(if value.is_empty() {
            "Empty".into()
        } else {
            value.to_owned()
        })
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .flex_1()
        .min_w_0()
        .min_h(rems(2.5))
        .py_2()
        .px(rems(0.625))
        .bg(cx.theme().muted)
        .text_sm()
        .text_center()
}

impl LinkedItemPreview {
    fn layout_key(&self, compact: bool, w: &Window) -> PreviewLayoutKey {
        PreviewLayoutKey {
            item: self.data.as_ref().map(|data| data.item_id),
            columns: self
                .data
                .as_ref()
                .map_or(0, |data| data.columns.columns.len()),
            cells: self
                .data
                .as_ref()
                .map_or(0, |data| data.columns.cells.len()),
            loading: self.loading,
            error: self.error,
            compact,
            rem: w.rem_size(),
            width: w.viewport_size().width,
        }
    }

    fn build_layout(&self, w: &Window, compact: bool) -> PreviewLayout {
        let rem = w.rem_size();
        let dialog = (w.viewport_size().width - rem * 1.5).min(rem * 37.5);
        let horizontal = rem * if compact { 2.5 } else { 8.125 };
        let inner = (dialog - horizontal).max(rem * 4.);
        let gap = rem * if compact { 0.5 } else { 0.75 };
        let label = rem * if compact { 7.5 } else { 9. };
        let value_width = (inner - label - gap - rem * 1.25).max(px(1.));
        let mut entries: Vec<(PreviewRow, Pixels)> = vec![(
            PreviewRow::Header,
            rem * 3.0 + (rem * 1.5).max(rem * 0.875),
        )];
        if let Some(error) = self.error {
            let (lines, line_height) = preview_wrapped_lines(
                w,
                error,
                rem,
                FontWeight::NORMAL,
                100,
                inner,
            );
            entries.push((
                PreviewRow::Error,
                line_height * lines as f32 + rem * 2.,
            ));
        }
        if self.loading {
            entries.push((PreviewRow::Loading, rem));
        }
        if let Some(data) = &self.data {
            let (group_lines, line_height) = preview_wrapped_lines(
                w,
                &data.group_name,
                rem * 0.875,
                FontWeight::NORMAL,
                100,
                (value_width - rem).max(px(1.)),
            );
            entries.push((
                PreviewRow::Group,
                (rem * 2.5).max(rem + line_height * group_lines as f32),
            ));
            for (index, column) in data.columns.columns.iter().enumerate() {
                let value = crate::item_value::display_value(
                    data,
                    column,
                    &self.binding.user_presentation(),
                    true,
                );
                let (lines, line_height) = preview_wrapped_lines(
                    w,
                    &value,
                    rem * 0.875,
                    FontWeight::NORMAL,
                    100,
                    value_width,
                );
                entries.push((
                    PreviewRow::Field(index),
                    (rem * 2.5).max(rem + line_height * lines as f32),
                ));
            }
        }
        entries.push((PreviewRow::Bottom, rem * 1.25));
        let rows = entries.iter().map(|(row, _)| *row).collect::<Vec<_>>();
        let sizes = entries
            .iter()
            .enumerate()
            .map(|(index, (row, height))| {
                let mut height = *height;
                let next_is_field = entries
                    .get(index + 1)
                    .is_some_and(|(next, _)| matches!(next, PreviewRow::Field(_)));
                if matches!(row, PreviewRow::Group | PreviewRow::Field(_)) && next_is_field {
                    height += gap;
                }
                size(px(0.), height)
            })
            .collect::<Vec<_>>();
        PreviewLayout {
            key: self.layout_key(compact, w),
            rows,
            sizes: Rc::new(sizes),
        }
    }

    fn render_header_row(
        &self,
        board: &str,
        _compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .mt(rems(0.875))
            .mb(rems(2.125))
            .text_sm()
            .child("in →")
            .child(
                Button::new("connection-preview-board")
                    .ghost()
                    .small()
                    .px_0()
                    .min_w_0()
                    .text_color(cx.theme().info)
                    .label(format!("{board} Board"))
                    .on_click(cx.listener(|preview, _, w, cx| {
                        preview.navigate(
                            ConnectionEvent::OpenBoard(preview.link.board_id),
                            w,
                            cx,
                        )
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("connection-preview-item")
                    .ghost()
                    .small()
                    .px_0()
                    .text_xs()
                    .label("Open item")
                    .disabled(!self.dependency || self.data.is_none())
                    .when(!self.dependency, |button| {
                        button.tooltip("Item details are not available yet.")
                    })
                    .on_click(cx.listener(|preview, _, w, cx| {
                        let Some(data) = &preview.data else { return };
                        if preview.dependency {
                            preview.navigate(
                                ConnectionEvent::OpenItem(OpenLinkedItem {
                                    board: preview.link.board_id,
                                    item: preview.link.item_id,
                                    title: data.item_name.clone(),
                                }),
                                w,
                                cx,
                            );
                        }
                    })),
            )
            .into_any_element()
    }

    fn render_error_row(&self, error: &'static str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("connection-preview-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(error)
                    .text_color(cx.theme().danger)
                    .child(error),
            )
            .child(
                Button::new("connection-preview-retry")
                    .label("Retry preview")
                    .on_click(cx.listener(|preview, _, w, cx| preview.load(w, cx))),
            )
            .into_any_element()
    }

    fn render_group_row(
        &self,
        data: &ConnectionPreview,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group_color = Hsla::parse_hex(&data.group_color).unwrap_or(cx.theme().foreground);
        let group = value_box(
            "connection-preview-group-value".into(),
            &data.group_name,
            cx,
        )
        .child(
            div()
                .size_2()
                .rounded_full()
                .flex_shrink_0()
                .bg(group_color),
        )
        .child(data.group_name.clone());
        field_row(
            "connection-preview-group".into(),
            "Group".into(),
            None,
            group.test_support().into_any_element(),
            compact,
            cx,
        )
    }

    fn render_field_row(
        &self,
        data: &ConnectionPreview,
        index: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(column) = data.columns.columns.get(index) else {
            return div().into_any_element();
        };
        let value = crate::item_value::display_value(
            data,
            column,
            &self.binding.user_presentation(),
            true,
        );
        let mut cell = value_box(
            key(format!("connection-preview-value-{}", column.id)),
            &value,
            cx,
        );
        let explicit_status = data.columns.cells.iter().any(|entry| {
            entry.column_id == column.id && matches!(&entry.value, CellValue::Status(Some(_)))
        });
        if let Some(status) = explicit_status
            .then(|| crate::item_value::status(data, column))
            .flatten()
            && let Ok(color) = Hsla::parse_hex(&status.color)
        {
            // This is the configured status palette, not a hard-coded UI color.
            cell = cell.bg(color).text_color(gpui_kit::white());
        }
        if value.to_ascii_lowercase().starts_with("https://")
            || value.to_ascii_lowercase().starts_with("http://")
        {
            cell = cell.child(
                Link::new(key(format!("connection-preview-url-{}", column.id)))
                    .href(value.clone())
                    .accessibility_label(value.clone())
                    .open_with(|url, _, _, cx| cx.open_url(url))
                    .text_color(cx.theme().info)
                    .cursor_pointer()
                    .border_1()
                    .border_color(cx.theme().border.opacity(0.))
                    .focus_visible(|style| style.border_color(cx.theme().ring))
                    .child(value),
            );
        } else {
            cell = cell.child(value);
        }
        field_row(
            key(format!("connection-preview-field-{}", column.id)),
            column.title.clone(),
            Some(column.kind),
            cell.test_support().into_any_element(),
            compact,
            cx,
        )
    }

    fn render_row(
        &self,
        row: PreviewRow,
        board: &str,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match row {
            PreviewRow::Header => self.render_header_row(board, compact, cx),
            PreviewRow::Error => self
                .error
                .map_or_else(|| div().into_any_element(), |error| self.render_error_row(error, cx)),
            PreviewRow::Loading => div()
                .id("connection-preview-loading")
                .test_support()
                .role(Role::Status)
                .aria_label("Loading item…")
                .child("Loading item…")
                .into_any_element(),
            PreviewRow::Group => self
                .data
                .as_ref()
                .map_or_else(|| div().into_any_element(), |data| self.render_group_row(data, compact, cx)),
            PreviewRow::Field(index) => self.data.as_ref().map_or_else(
                || div().into_any_element(),
                |data| self.render_field_row(data, index, compact, cx),
            ),
            PreviewRow::Bottom => div().into_any_element(),
        }
    }
}

impl Render for LinkedItemPreview {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = self.presentation.is_touch() || w.viewport_size().width <= w.rem_size() * 37.5;
        let key = self.layout_key(compact, w);
        if self.layout.as_ref().is_none_or(|layout| layout.key != key) {
            self.layout = Some(self.build_layout(w, compact));
        }
        let sizes = self
            .layout
            .as_ref()
            .expect("preview layout exists")
            .sizes
            .clone();
        let list = v_virtual_list(
            cx.entity(),
            "connection-preview-rows",
            sizes,
            move |preview, visible, _w, cx| {
                visible
                    .filter_map(|index| {
                        let row = preview.layout.as_ref()?.rows.get(index).copied()?;
                        let board = preview
                            .data
                            .as_ref()
                            .map_or(preview.board_name.as_str(), |data| data.board_name.as_str());
                        Some(preview.render_row(row, board, compact, cx))
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        let title = self.data.as_ref().map_or_else(
            || self.link.item_name.clone(),
            |data| data.item_name.clone(),
        );
        let rem = w.rem_size();
        let title_height = rem
            * if compact {
                2.25 + 1.70625
            } else {
                2.375 + 1.95
            };
        let body_height = self
            .layout
            .as_ref()
            .map_or(px(0.), |layout| layout.sizes.iter().map(|row| row.height).sum::<Pixels>());
        let max_height = (w.viewport_size().height - rem * 2.).min(rem * 45.) - px(2.);
        let height = (title_height + body_height).min(max_height);
        div()
            .id("connection-preview")
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .h(height)
            .child(
                DialogTitle::new()
                    .flex_shrink_0()
                    .pt(rems(if compact { 2.25 } else { 2.375 }))
                    .pl(rems(if compact { 1.25 } else { 3.75 }))
                    .pr(rems(if compact { 3. } else { 4. }))
                    .text_size(rems(if compact { 1.3125 } else { 1.5 }))
                    .line_height(rems(if compact { 1.70625 } else { 1.95 }))
                    .child(
                        div()
                            .id("connection-preview-title")
                            .test_support()
                            .aria_label(title.clone())
                            .child(title),
                    ),
            )
            .child(
                div()
                    .id("connection-preview-body")
                    .test_support()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .pl(rems(if compact { 1.25 } else { 3.75 }))
                    .pr(rems(if compact { 1.25 } else { 4.375 }))
                    .child(list)
                    .child(
                        div().absolute().inset_0().child(
                            Scrollbar::vertical(&self.scroll)
                                .id("connection-preview-scrollbar")
                                .mode(ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                    ),
            )
    }
}

fn preview_wrapped_lines(
    window: &Window,
    text: &str,
    font_size: Pixels,
    weight: FontWeight,
    clamp: usize,
    width: Pixels,
) -> (usize, Pixels) {
    if text.is_empty() {
        return (1, font_size);
    }
    let mut style = window.text_style().clone();
    style.font_size = font_size.into();
    style.font_weight = weight;
    let line_height = style.line_height_in_pixels(window.rem_size());
    let run = style.to_run(text.len());
    let lines = window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            font_size,
            &[run],
            Some(width),
            Some(clamp),
        )
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.wrap_boundaries.len() + 1)
                .sum::<usize>()
                .max(1)
        })
        .unwrap_or(1);
    (lines, line_height)
}


#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::super::super::columns::tests as column_fixture;
    use super::super::tests as picker_fixture;
    use super::*;
    use boardcraft_mobile_edit_client::{
        DateValue, DirectoryUser, DocValue, DropdownOption, DropdownValue, EmailValue,
        ItemAuditStamp, LinkValue, PeopleValue, PhoneValue, StatusChoice, StatusLabels, TagsValue,
        TeamName, TimelineValue, UserDateFormat, UserPresentation, UserTimeFormat,
    };
    use gpui_kit::{TestAppContext, test::TestWindowExt};

    fn snapshot() -> ConnectionPreview {
        let mut columns = column_fixture::snapshot(240);
        columns.can_manage = false;
        columns.cells = vec![
            TypedCell {
                column_id: columns.columns[0].id,
                item_id: Uuid::from_u128(801),
                revision: 1,
                value: CellValue::Status(None),
            },
            TypedCell {
                column_id: columns.columns[1].id,
                item_id: Uuid::from_u128(801),
                revision: 1,
                value: CellValue::Text(Some("Foundation\nDraft".into())),
            },
        ];
        let labels = StatusLabels {
            actor_id: columns.actor_id,
            column_id: columns.columns[0].id,
            can_edit: false,
            choices: vec![
                StatusChoice {
                    key: "empty".into(),
                    label: "Not started".into(),
                    color: "#c4c4c4".into(),
                    state: 0,
                },
                StatusChoice {
                    key: "done".into(),
                    label: "Done".into(),
                    color: "#00c875".into(),
                    state: 0,
                },
            ],
        };
        ConnectionPreview::new(
            picker_fixture::target(),
            Uuid::from_u128(801),
            "Review".into(),
            "Ink".into(),
            "work".into(),
            "Work".into(),
            "#0073ea".into(),
            columns,
            vec![labels],
            Vec::new(),
        )
    }

    fn formatted(data: &mut ConnectionPreview, value: CellValue) -> String {
        data.columns.columns[1].kind = value.kind();
        data.columns.cells[1].value = value;
        crate::item_value::display_value(
            data,
            &data.columns.columns[1],
            &UserPresentation::default(),
            true,
        )
    }

    #[test]
    fn connections_preview_formats_typed_fields_like_reference_not_grid_summary() {
        let mut data = snapshot();
        assert_eq!(
            crate::item_value::display_value(
                &data,
                &data.columns.columns[0],
                &UserPresentation::default(),
                true,
            ),
            "Not started"
        );
        assert_eq!(
            crate::item_value::status(&data, &data.columns.columns[0])
                .unwrap()
                .color,
            "#c4c4c4"
        );
        data.columns.cells[0].value = CellValue::Status(Some("done".into()));
        assert_eq!(
            crate::item_value::display_value(
                &data,
                &data.columns.columns[0],
                &UserPresentation::default(),
                true,
            ),
            "Done"
        );
        assert_eq!(
            crate::item_value::status(&data, &data.columns.columns[0])
                .unwrap()
                .color,
            "#00c875"
        );
        assert_eq!(formatted(&mut data, CellValue::Checkbox(Some(true))), "✓");
        assert_eq!(formatted(&mut data, CellValue::Checkbox(Some(false))), "—");
        assert_eq!(formatted(&mut data, CellValue::Checkbox(None)), "");
        assert_eq!(formatted(&mut data, CellValue::Files(0)), "");
        assert_eq!(formatted(&mut data, CellValue::Files(1)), "1 file");
        assert_eq!(formatted(&mut data, CellValue::Files(4)), "4 files");
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Tags(Some(TagsValue::new(vec!["Alpha".into(), "Beta".into()])))
            ),
            "#Alpha #Beta"
        );
        data.columns.columns[1].labels = vec![DropdownOption::new(
            "a".into(),
            "Alpha".into(),
            "#0073ea".into(),
            0,
            false,
        )];
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Dropdown(Some(DropdownValue::new(vec!["a".into(), "unknown".into()])))
            ),
            "Alpha, unknown"
        );
        data.people = vec![DirectoryUser {
            id: Uuid::from_u128(42),
            username: "Alex".into(),
            email: "alex@example.invalid".into(),
            role: "Viewer".into(),
            active: true,
            teams: Vec::new(),
        }];
        assert_eq!(
            formatted(
                &mut data,
                CellValue::People(Some(PeopleValue::new(vec![
                    Uuid::from_u128(42).to_string(),
                    "unresolved".into()
                ])))
            ),
            "Alex, unresolved"
        );
        data.team_names = vec![TeamName {
            id: Uuid::from_u128(43),
            name: "Delivery QA".into(),
        }];
        assert_eq!(
            formatted(
                &mut data,
                CellValue::People(Some(PeopleValue::new(vec![
                    format!("team:{}", Uuid::from_u128(43)),
                    format!("team:{}", Uuid::from_u128(44)),
                ])))
            ),
            "Delivery QA, Unavailable team"
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Date(Some(DateValue::new(
                    "2026-11-22".into(),
                    Some("13:35".into())
                )))
            ),
            "22 Nov, 2026"
        );
        assert_eq!(
            crate::item_value::display_value(
                &data,
                &data.columns.columns[1],
                &UserPresentation::new(
                    1,
                    UserDateFormat::MonthFirst,
                    UserTimeFormat::TwentyFourHour
                ),
                true,
            ),
            "Nov 22, 2026"
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Timeline(Some(TimelineValue::new(
                    "2026-11-22".into(),
                    "2026-11-30".into()
                )))
            ),
            "22 Nov, 2026 – 30 Nov, 2026"
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Email(Some(EmailValue::new(
                    "Review+Tag@Example.INVALID".into(),
                    Some("Display label".into())
                )))
            ),
            "Review+Tag@Example.INVALID"
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Phone(Some(PhoneValue::new(
                    "+61 (0)7 5550 0100 #*".into(),
                    Some("AU".into())
                )))
            ),
            "+61 (0)7 5550 0100 #*"
        );
        assert_eq!(
            formatted(&mut data, CellValue::Hour(Some("13:35".into()))),
            "13:35"
        );
        assert_eq!(
            formatted(&mut data, CellValue::Rating(Some("4".into()))),
            "4"
        );
        assert_eq!(
            formatted(&mut data, CellValue::ColorPicker(Some("#0073ea".into()))),
            ""
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Link(Some(LinkValue::new(
                    "https://example.invalid".into(),
                    Some("Display label".into())
                )))
            ),
            ""
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Doc(Some(DocValue::new(
                    "Brief".into(),
                    "<p>Not preview text</p>".into()
                )))
            ),
            "Brief"
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::Text(Some("https://example.invalid".into()))
            ),
            "https://example.invalid"
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::ConnectBoards(ConnectionCell::new(
                    1,
                    1,
                    vec![
                        picker_fixture::link(802, "Sketch"),
                        picker_fixture::link(801, "Ink")
                    ],
                    2,
                    false
                ))
            ),
            "Sketch, Ink"
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::LastUpdated(ItemAuditStamp {
                    actor_name: "2026-11-22T13:35:00Z".into(),
                    ..Default::default()
                })
            ),
            "2026-11-22T13:35:00Z"
        );
        assert_eq!(
            formatted(
                &mut data,
                CellValue::ConnectBoards(
                    ConnectionCell::new(1, 1, Vec::new(), 0, false)
                        .with_original_text(Some("  Ink; unmatched  ".into()))
                )
            ),
            "  Ink; unmatched  "
        );
    }

    #[gpui_kit::test]
    fn connections_preview_click_retry_escape_and_close_keep_identity_and_selection(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = column_fixture::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (picker, preview) = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.accept_columns(picker_fixture::snapshot(true), w, cx)
                });
                w.render_frame(cx);
                w.click(picker_fixture::trigger(), cx);
                let picker = table.read(cx).columns.connections[&picker_fixture::ids()].clone();
                picker_fixture::ready(&picker, cx);
                w.render_frame(cx);
                w.click(
                    "connection-preview-open-00000000-0000-0000-0000-000000000321",
                    cx,
                );
                assert!(!picker.read(cx).open);
                assert!(picker.read(cx).is_open());
                assert!(w.try_find("connection-picker").is_none());
                assert_eq!(w.find("connection-preview-title").label(), Some("Ink"));
                assert_eq!(w.find("connection-preview-item").disabled(), Some(true));
                assert!(w.find("connection-preview-loading").visible());
                let preview = picker.read(cx).linked_preview.clone().unwrap();
                (picker, preview)
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.find("connection-preview-error").visible());
            assert_eq!(w.find("connection-preview-title").label(), Some("Ink"));
            w.click("connection-preview-retry", cx);
            assert!(preview.read(cx).loading);
            assert!(w.find("connection-preview-loading").visible());
            assert!(w.try_find("connection-preview-error").is_none());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            preview.update(cx, |preview, cx| {
                preview.data = Some(snapshot());
                preview.error = None;
                cx.notify();
            });
            w.refresh();
            w.render_frame(cx);
            let group = w.find("connection-preview-group").bounds();
            let status = w
                .find("connection-preview-field-00000000-0000-0000-0000-0000000001f4")
                .bounds();
            let notes = w
                .find("connection-preview-field-00000000-0000-0000-0000-0000000001f5")
                .bounds();
            assert_eq!(status.top() - group.bottom(), w.rem_size() * 0.75);
            assert_eq!(notes.top() - status.bottom(), w.rem_size() * 0.75);
            assert_eq!(
                w.find("connection-preview-value-00000000-0000-0000-0000-0000000001f4")
                    .label(),
                Some("Not started")
            );
            assert_eq!(
                w.find("connection-preview-value-00000000-0000-0000-0000-0000000001f5")
                    .label(),
                Some("Foundation\nDraft")
            );
            w.click("connection-preview-item", cx);
            assert!(picker.read(cx).linked_preview.is_some());
            w.press("escape", cx);
            assert!(picker.read(cx).linked_preview.is_none());
            assert!(!picker.read(cx).is_open());
            assert_eq!(
                picker.read(cx).selected,
                vec![picker_fixture::link(801, "Ink")]
            );
            assert_eq!(w.find(picker_fixture::trigger()).focused(), Some(true));
            w.click(picker_fixture::trigger(), cx);
            picker_fixture::ready(&picker, cx);
            w.render_frame(cx);
            w.click(
                "connection-preview-open-00000000-0000-0000-0000-000000000321",
                cx,
            );
            w.click("close", cx);
            assert!(picker.read(cx).linked_preview.is_none());
            assert_eq!(w.find(picker_fixture::trigger()).focused(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connections_preview_scrollbar_reaches_last_field(cx: &mut TestAppContext) {
        let (window, table) = column_fixture::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let preview = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.accept_columns(picker_fixture::snapshot(true), w, cx)
                });
                w.render_frame(cx);
                w.click(picker_fixture::trigger(), cx);
                let picker = table.read(cx).columns.connections[&picker_fixture::ids()].clone();
                picker_fixture::ready(&picker, cx);
                w.render_frame(cx);
                w.click(
                    "connection-preview-open-00000000-0000-0000-0000-000000000321",
                    cx,
                );
                picker.read(cx).linked_preview.clone().unwrap()
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            let mut data = snapshot();
            for ix in 2..20 {
                let mut column = data.columns.columns[1].clone();
                column.id = Uuid::from_u128(500 + ix);
                column.position = ix as i64;
                column.title = format!("Field {ix}");
                data.columns.cells.push(TypedCell {
                    column_id: column.id,
                    item_id: data.item_id,
                    revision: 1,
                    value: CellValue::Text(Some(format!("Value {ix}"))),
                });
                data.columns.columns.push(column);
            }
            preview.update(cx, |preview, cx| {
                preview.data = Some(data);
                preview.error = None;
                cx.notify();
            });
            w.refresh();
            w.render_frame(cx);
            let last = "connection-preview-value-00000000-0000-0000-0000-000000000207";
            assert!(w.try_find(last).is_none());
            // Activate the stock track at the viewport's trailing edge, outside the field inset.
            for _ in 0..4 {
                let viewport = w.find("connection-preview-body").bounds();
                w.click_at(
                    "connection-preview-body",
                    gpui_kit::point(
                        viewport.size.width - w.rem_size() * 0.25,
                        viewport.size.height - w.rem_size() * 0.5,
                    ),
                    cx,
                );
            }
            assert!(preview.read(cx).scroll.offset().y < gpui_kit::Pixels::ZERO);
            assert!(
                w.find(last).visible(),
                "last {:?}, viewport {:?}, offset {:?}, max {:?}",
                w.find(last).bounds(),
                w.find("connection-preview-body").bounds(),
                preview.read(cx).scroll.offset(),
                preview.read(cx).scroll.max_offset()
            );
            assert_eq!(w.find(last).label(), Some("Value 19"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connections_preview_board_button_dismisses_before_emitting_destination(
        cx: &mut TestAppContext,
    ) {
        let (window, table) = column_fixture::visit(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let destination = std::rc::Rc::new(std::cell::Cell::new(None));
        let observed = destination.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&table, move |_, event: &OpenBoard, _| {
                observed.set(Some(event.0));
            })
        });
        let picker = cx
            .update_window(window, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.accept_columns(picker_fixture::snapshot(true), w, cx)
                });
                w.render_frame(cx);
                w.click(picker_fixture::trigger(), cx);
                let picker = table.read(cx).columns.connections[&picker_fixture::ids()].clone();
                picker_fixture::ready(&picker, cx);
                w.render_frame(cx);
                w.click(
                    "connection-preview-open-00000000-0000-0000-0000-000000000321",
                    cx,
                );
                w.click("connection-preview-board", cx);
                assert!(!picker.read(cx).is_open());
                picker
            })
            .unwrap();
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(destination.get(), Some(picker_fixture::target()));
            assert!(!picker.read(cx).is_open());
            assert!(!table.read(cx).columns.connections_open);
        });
    }

    #[gpui_kit::test]
    fn connections_preview_readonly_single_is_direct_unavailable_and_pending_are_disabled(
        cx: &mut TestAppContext,
    ) {
        let (window, table) =
            super::super::super::tests::visit_titles(cx, false, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(UiPresentation::Mobile, cx);
                table.accept_columns(picker_fixture::snapshot(true), w, cx);
            });
            w.render_frame(cx);
            w.click(picker_fixture::trigger(), cx);
            let picker = table.read(cx).columns.connections[&picker_fixture::ids()].clone();
            assert!(picker.read(cx).linked_preview.is_some());
            assert!(w.try_find("connection-picker").is_none());
            assert!(
                w.find("connection-preview-body").bounds().size.width <= w.viewport_size().width
            );
            w.press("escape", cx);
            picker.update(cx, |picker, cx| {
                picker.preview = ConnectionCell::new(
                    1,
                    1,
                    vec![ConnectionLink::new(
                        Uuid::from_u128(802),
                        picker_fixture::target(),
                        "Unavailable".into(),
                        false,
                    )],
                    1,
                    false,
                );
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(w.find(picker_fixture::trigger()).disabled(), Some(true));
            w.click(picker_fixture::trigger(), cx);
            assert!(picker.read(cx).linked_preview.is_none());
            // Multiple links keep the readonly picker, where available names still open.
            picker.update(cx, |picker, cx| {
                picker.preview = ConnectionCell::new(
                    1,
                    1,
                    vec![
                        picker_fixture::link(801, "Ink"),
                        ConnectionLink::new(
                            Uuid::from_u128(802),
                            picker_fixture::target(),
                            "Unavailable".into(),
                            false,
                        ),
                    ],
                    2,
                    false,
                );
                cx.notify();
            });
            w.render_frame(cx);
            w.click(picker_fixture::trigger(), cx);
            picker_fixture::ready(&picker, cx);
            picker.update(cx, |picker, cx| {
                picker.selected.push(ConnectionLink::new(
                    Uuid::from_u128(802),
                    picker_fixture::target(),
                    "Unavailable".into(),
                    false,
                ));
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(
                w.find("connection-preview-open-00000000-0000-0000-0000-000000000322")
                    .disabled(),
                Some(true)
            );
            w.click(
                "connection-preview-open-00000000-0000-0000-0000-000000000322",
                cx,
            );
            assert!(picker.read(cx).linked_preview.is_none());
            // Busy/failed drafts block navigation without treating readonly as disabled.
            picker.update(cx, |picker, cx| {
                picker.busy = true;
                cx.notify();
            });
            w.render_frame(cx);
            w.click(
                "connection-preview-open-00000000-0000-0000-0000-000000000321",
                cx,
            );
            assert!(picker.read(cx).linked_preview.is_none());
            picker.update(cx, |picker, cx| {
                picker.busy = false;
                picker.failed = true;
                cx.notify();
            });
            w.render_frame(cx);
            w.click(
                "connection-preview-open-00000000-0000-0000-0000-000000000321",
                cx,
            );
            assert!(picker.read(cx).linked_preview.is_none());
            picker.update(cx, |picker, cx| {
                picker.failed = false;
                cx.notify();
            });
            w.render_frame(cx);
            w.click(
                "connection-preview-open-00000000-0000-0000-0000-000000000321",
                cx,
            );
            assert!(picker.read(cx).linked_preview.is_some());
        })
        .unwrap();
    }
}
