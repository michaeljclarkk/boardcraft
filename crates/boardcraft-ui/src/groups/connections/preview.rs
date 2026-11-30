//! One retained linked-item preview; the picker owns its lifetime on every platform.
use super::*;
use boardcraft_mobile_edit_client::{ConnectionPreview, StatusChoice, UserDateFormat};
use gpui_kit::{
    Hsla,
    base::Link,
    component::{
        Colorize, Icon,
        dialog::DialogTitle,
        scroll::{Scrollbar, ScrollbarMode},
    },
};

pub(super) struct LinkedItemPreview {
    binding: session::Session,
    owner: WeakEntity<ConnectionPicker>,
    link: ConnectionLink,
    board_name: String,
    presentation: UiPresentation,
    data: Option<ConnectionPreview>,
    loading: bool,
    error: Option<&'static str>,
    scroll: ScrollHandle,
    request: Option<Task<()>>,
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
                presentation: self.presentation,
                data: None,
                loading: false,
                error: None,
                scroll: ScrollHandle::new(),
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

    fn open_board(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let board = self.link.board_id;
        w.close_dialog(cx);
        let _ = self.owner.update(cx, |picker, cx| {
            picker.linked_preview = None;
            picker.open = false;
            picker.reader = None;
            picker.finder = None;
            picker.generation += 1;
            cx.emit(ConnectionEvent::OpenBoard(board));
            cx.notify();
        });
    }
}

fn status<'a>(data: &'a ConnectionPreview, column: &BoardColumn) -> Option<&'a StatusChoice> {
    let cell = data
        .columns
        .cells
        .iter()
        .find(|cell| cell.item_id == data.item_id && cell.column_id == column.id);
    let key = match cell.map(|cell| &cell.value) {
        Some(CellValue::Status(Some(value))) => value.as_str(),
        _ => "empty",
    };
    data.status_labels
        .iter()
        .find(|labels| labels.column_id == column.id)
        .and_then(|labels| labels.choices.iter().find(|choice| choice.key == key))
}

/// Reference previewValue semantics, applied to the current typed Rust contract.
/// This deliberately formats display-only values, never creating scalar editors.
fn preview_value(data: &ConnectionPreview, column: &BoardColumn, format: UserDateFormat) -> String {
    let cell = data
        .columns
        .cells
        .iter()
        .find(|cell| cell.item_id == data.item_id && cell.column_id == column.id);
    if column.kind == ColumnKind::Status {
        return status(data, column).map_or_else(String::new, |choice| choice.label.clone());
    }
    let Some(cell) = cell else {
        return String::new();
    };
    match &cell.value {
        CellValue::Files(0) => String::new(),
        CellValue::Files(1) => "1 file".into(),
        CellValue::Files(count) => format!("{count} files"),
        CellValue::Text(value)
        | CellValue::LongText(value)
        | CellValue::Status(value)
        | CellValue::Number(value)
        | CellValue::Rating(value)
        | CellValue::Hour(value)
        | CellValue::Week(value)
        | CellValue::WorldClock(value) => value.clone().unwrap_or_default(),
        CellValue::Checkbox(value) => match value {
            Some(true) => "✓".into(),
            Some(false) => "—".into(),
            None => String::new(),
        },
        CellValue::Date(value) => value.as_ref().map_or_else(String::new, |value| {
            super::super::text_cell::date_caption(&value.date, true, format)
        }),
        CellValue::Timeline(value) => value.as_ref().map_or_else(String::new, |value| {
            [value.start(), value.end()]
                .into_iter()
                .filter(|date| !date.is_empty())
                .map(|date| super::super::text_cell::date_caption(date, true, format))
                .collect::<Vec<_>>()
                .join(" – ")
        }),
        // previewValue deliberately does not fall back to specialised scalar fields.
        CellValue::Link(_) | CellValue::ColorPicker(_) => String::new(),
        CellValue::Email(value) => value.as_ref().map_or("", |value| value.address()).into(),
        CellValue::Phone(value) => value.as_ref().map_or("", |value| value.number()).into(),
        CellValue::Country(_) | CellValue::Location(_) => String::new(),
        CellValue::Doc(value) => value.as_ref().map_or("", |value| value.title()).into(),
        CellValue::Vote(value) => value
            .as_ref()
            .map_or_else(String::new, |value| value.voters().len().to_string()),
        CellValue::ItemId(value)
        | CellValue::CreationLog(value)
        | CellValue::LastUpdated(value)
        | CellValue::AutoNumber(value)
        | CellValue::Button(value) => value.clone(),
        CellValue::People(value) => value.as_ref().map_or_else(String::new, |value| {
            value
                .people()
                .iter()
                .map(|id| {
                    data.people
                        .iter()
                        .find(|person| person.id.to_string() == *id)
                        .map_or_else(|| id.clone(), |person| person.username.clone())
                })
                .collect::<Vec<_>>()
                .join(", ")
        }),
        CellValue::Dropdown(value) => value.as_ref().map_or_else(String::new, |value| {
            value
                .label_ids()
                .iter()
                .map(|id| {
                    column
                        .labels
                        .iter()
                        .find(|label| label.id == *id)
                        .map_or_else(|| id.clone(), |label| label.name.clone())
                })
                .collect::<Vec<_>>()
                .join(", ")
        }),
        CellValue::Tags(value) => value.as_ref().map_or_else(String::new, |value| {
            value
                .tags()
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" ")
        }),
        CellValue::ConnectBoards(value) => {
            if value.links.is_empty() {
                value.original_text.clone().unwrap_or_default()
            } else {
                value
                    .links
                    .iter()
                    .map(|link| link.item_name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    }
}

// Existing/default embedded Lucide icons only: no shell-specific asset dependency.
fn field_icon(kind: ColumnKind) -> IconName {
    match kind {
        ColumnKind::Files => IconName::File,
        ColumnKind::Date | ColumnKind::Timeline | ColumnKind::Week => IconName::Calendar,
        ColumnKind::Status | ColumnKind::Checkbox | ColumnKind::Vote => IconName::Check,
        ColumnKind::Number | ColumnKind::AutoNumber | ColumnKind::ItemId => IconName::Asterisk,
        ColumnKind::People => IconName::User,
        ColumnKind::Dropdown | ColumnKind::Tags => IconName::ChevronDown,
        ColumnKind::ConnectBoards | ColumnKind::Link => IconName::ExternalLink,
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
    let accent = match icon {
        None | Some(ColumnKind::Number) => cx.theme().warning,
        Some(ColumnKind::Date | ColumnKind::Timeline) => cx.theme().primary,
        Some(ColumnKind::Text | ColumnKind::ConnectBoards) => cx.theme().danger,
        _ => cx.theme().success,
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
                        .text_color(cx.theme().primary_foreground)
                        .child(match icon {
                            Some(kind) => Icon::new(field_icon(kind)).size_4().into_any_element(),
                            None => div()
                                .size(rems(0.625))
                                .rounded_full()
                                .bg(cx.theme().primary_foreground)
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

impl Render for LinkedItemPreview {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact =
            self.presentation.is_touch() || w.viewport_size().width <= w.rem_size() * 37.5;
        let board = self
            .data
            .as_ref()
            .map_or(self.board_name.as_str(), |data| data.board_name.as_str());
        let mut body = div()
            .flex()
            .flex_col()
            .min_w_0()
            .pl(rems(if compact { 1.25 } else { 3.75 }))
            .pr(rems(if compact { 1.25 } else { 4.375 }))
            .pb_5()
            .child(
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
                            .on_click(cx.listener(|preview, _, w, cx| preview.open_board(w, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("connection-preview-item")
                            .ghost()
                            .small()
                            .px_0()
                            .text_xs()
                            .label("Open item")
                            .disabled(true)
                            .tooltip("Item details are not available yet."),
                    ),
            );
        if let Some(error) = self.error {
            body = body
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
                );
        }
        if self.loading {
            body = body.child(
                div()
                    .id("connection-preview-loading")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Loading item…")
                    .child("Loading item…"),
            );
        }
        if let Some(data) = &self.data {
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
            let mut fields = div().flex().flex_col().gap_3().child(field_row(
                "connection-preview-group".into(),
                "Group".into(),
                None,
                group.test_support().into_any_element(),
                compact,
                cx,
            ));
            for column in &data.columns.columns {
                let value =
                    preview_value(data, column, self.binding.user_presentation().date_format);
                let mut cell = value_box(
                    key(format!("connection-preview-value-{}", column.id)),
                    &value,
                    cx,
                );
                let explicit_status = data.columns.cells.iter().any(|entry| {
                    entry.column_id == column.id
                        && matches!(&entry.value, CellValue::Status(Some(_)))
                });
                if let Some(status) = explicit_status.then(|| status(data, column)).flatten()
                    && let Ok(color) = Hsla::parse_hex(&status.color)
                {
                    // This is the configured status palette, not a hard-coded UI color.
                    cell = cell.bg(color).text_color(cx.theme().primary_foreground);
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
                fields = fields.child(field_row(
                    key(format!("connection-preview-field-{}", column.id)),
                    column.title.clone(),
                    Some(column.kind),
                    cell.test_support().into_any_element(),
                    compact,
                    cx,
                ));
            }
            body = body.child(fields);
        }
        let title = self.data.as_ref().map_or_else(
            || self.link.item_name.clone(),
            |data| data.item_name.clone(),
        );
        div()
            .id("connection-preview")
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            // The two physical pixels are the stock Dialog's two border hairlines.
            .max_h(
                (w.viewport_size().height - w.rem_size() * 2.).min(w.rem_size() * 45.)
                    - gpui_kit::px(2.),
            )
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
                    .id("connection-preview-viewport")
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("connection-preview-body")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(body),
                    )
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

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::super::super::columns::tests as column_fixture;
    use super::super::tests as picker_fixture;
    use super::*;
    use boardcraft_mobile_edit_client::{
        DateValue, DirectoryUser, DocValue, DropdownOption, DropdownValue, EmailValue, LinkValue,
        PeopleValue, PhoneValue, StatusLabels, TagsValue, TimelineValue,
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
                },
                StatusChoice {
                    key: "done".into(),
                    label: "Done".into(),
                    color: "#00c875".into(),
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
        preview_value(data, &data.columns.columns[1], UserDateFormat::DayFirst)
    }

    #[test]
    fn connections_preview_formats_typed_fields_like_reference_not_grid_summary() {
        let mut data = snapshot();
        assert_eq!(
            preview_value(&data, &data.columns.columns[0], UserDateFormat::DayFirst),
            "Not started"
        );
        assert_eq!(
            status(&data, &data.columns.columns[0]).unwrap().color,
            "#c4c4c4"
        );
        data.columns.cells[0].value = CellValue::Status(Some("done".into()));
        assert_eq!(
            preview_value(&data, &data.columns.columns[0], UserDateFormat::DayFirst),
            "Done"
        );
        assert_eq!(
            status(&data, &data.columns.columns[0]).unwrap().color,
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
            preview_value(&data, &data.columns.columns[1], UserDateFormat::MonthFirst),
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
                CellValue::LastUpdated("2026-11-22T13:35:00Z".into())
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
            assert!(!w.find(last).visible());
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
